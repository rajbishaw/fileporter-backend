//! Path resolution that behaves the same on every OS.
//!
//! - [`canonicalize`]: like `std::fs::canonicalize`, but on Windows returns
//!   ordinary `C:\…` / `\\server\share\…` paths instead of the verbatim
//!   `\\?\C:\…` form whenever that is safe (`dunce`), and falls back to a
//!   normalised absolute path on drives where the OS can't canonicalise
//!   (some RAM disks, virtual drives and network/cloud mounts).
//! - [`is_within`] / [`strip_root`]: "is this path inside that folder",
//!   ignoring a `\\?\` prefix and letter case on Windows.
//! - [`simplify_verbatim_str`]: the `\\?\` stripping on plain strings, on
//!   every OS (database migration of paths stored by older versions).

use std::borrow::Cow;
use std::io;
use std::path::{Component, Path, PathBuf};

const VERBATIM: &str = r"\\?\";
const VERBATIM_UNC: &str = r"\\?\UNC\";
/// Longest path (UTF-16 units) still usable without the verbatim prefix.
const MAX_PATH: usize = 260;

/// Canonical form of an existing path: symlinks and `..` resolved, no
/// verbatim prefix on Windows when the plain form means the same thing.
///
/// If the OS can't canonicalise a path that does exist (no symlinks on the
/// way, no `..`), returns it absolute and normalised instead, so folders on
/// such drives can still be used. Other errors (missing, no permission) are
/// returned as they are.
pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    canonicalize_with(path.as_ref(), |p| dunce::canonicalize(p))
}

fn canonicalize_with(
    path: &Path,
    canon: impl Fn(&Path) -> io::Result<PathBuf>,
) -> io::Result<PathBuf> {
    match canon(path) {
        Ok(c) => Ok(simplified(&c)),
        Err(e) => match absolute_existing(path) {
            Some(p) => {
                tracing::debug!(error = %e, "canonicalize failed; using the absolute path");
                Ok(p)
            }
            None => Err(e),
        },
    }
}

/// `path` made absolute and normalised (`.` dropped), if it exists, has no
/// `..` and no symlink (or junction) anywhere on the way: then the plain
/// absolute path names the same place the canonical one would.
fn absolute_existing(path: &Path) -> Option<PathBuf> {
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let abs = std::path::absolute(path).ok()?;
    let mut cur = PathBuf::new();
    for c in abs.components() {
        cur.push(c.as_os_str());
        if matches!(c, Component::Normal(_)) {
            let meta = std::fs::symlink_metadata(&cur).ok()?;
            if meta.file_type().is_symlink() {
                return None;
            }
        }
    }
    // The whole path must exist (the loop above checked every component,
    // but a bare root like `R:\` has none).
    std::fs::metadata(&cur).ok()?;
    Some(simplified(&cur))
}

/// Best-effort canonical form of a path that may not exist yet (a folder to
/// exclude, a destination): the nearest existing ancestor canonicalised,
/// plus the rest. Never fails; falls back to the absolute path.
pub fn resolve_lenient(path: &Path) -> PathBuf {
    if let Ok(c) = canonicalize(path) {
        return c;
    }
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut rest = Vec::new();
    let mut cur = abs.as_path();
    while let Some(parent) = cur.parent() {
        match cur.file_name() {
            Some(name) => rest.push(name.to_os_string()),
            // `..` or similar at the end: don't guess.
            None => break,
        }
        if let Ok(mut c) = canonicalize(parent) {
            for name in rest.iter().rev() {
                c.push(name);
            }
            return c;
        }
        cur = parent;
    }
    simplified(&abs)
}

/// `path` without a verbatim `\\?\` prefix where that's safe (Windows only;
/// unchanged elsewhere).
pub fn simplified(path: &Path) -> PathBuf {
    if cfg!(windows) {
        if let Some(s) = path.to_str() {
            return PathBuf::from(simplify_verbatim_str(s).as_ref());
        }
    }
    path.to_path_buf()
}

/// Strip the Windows verbatim prefix from a path string when the plain form
/// means exactly the same path: `\\?\C:\x` → `C:\x`, `\\?\UNC\srv\share\x`
/// → `\\srv\share\x`. Kept when the result would be too long for the plain
/// form, or a component is something the plain form treats specially
/// (reserved names like `CON`, trailing dots/spaces, `..`). Works on any OS.
pub fn simplify_verbatim_str(s: &str) -> Cow<'_, str> {
    if !fits_plain(s) {
        return Cow::Borrowed(s);
    }
    if let Some(rest) = strip_prefix_ci(s, VERBATIM_UNC) {
        let mut parts = rest.split('\\');
        let (Some(server), Some(share)) = (parts.next(), parts.next()) else {
            return Cow::Borrowed(s);
        };
        if server.is_empty() || share.is_empty() || !names_ok(parts) {
            return Cow::Borrowed(s);
        }
        return Cow::Owned(format!(r"\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix(VERBATIM) {
        let b = rest.as_bytes();
        let disk = b.len() >= 2
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && (b.len() == 2 || b[2] == b'\\');
        if disk && names_ok(rest.get(3..).unwrap_or("").split('\\')) {
            return Cow::Borrowed(rest);
        }
    }
    Cow::Borrowed(s)
}

/// The prefix removed whatever the rest looks like: only for comparing.
fn strip_verbatim_for_compare(s: &str) -> Cow<'_, str> {
    if let Some(rest) = strip_prefix_ci(s, VERBATIM_UNC) {
        Cow::Owned(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(VERBATIM) {
        Cow::Borrowed(rest)
    } else {
        Cow::Borrowed(s)
    }
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

fn fits_plain(s: &str) -> bool {
    s.encode_utf16().count() <= MAX_PATH
}

const RESERVED: [&str; 22] = [
    "AUX", "NUL", "PRN", "CON", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Every non-empty component is a name the plain form reads literally.
fn names_ok<'a>(parts: impl Iterator<Item = &'a str>) -> bool {
    parts.filter(|p| !p.is_empty()).all(|name| {
        let bad_char = name.bytes().any(|c| {
            matches!(
                c,
                0..=31 | b'<' | b'>' | b':' | b'"' | b'/' | b'\\' | b'|' | b'?' | b'*'
            )
        });
        let stem = name.split('.').next().unwrap_or(name);
        let stem = stem.trim_end_matches([' ', '.']);
        let reserved = RESERVED.iter().any(|r| stem.eq_ignore_ascii_case(r));
        !bad_char && !reserved && !name.ends_with(['.', ' ']) && name.encode_utf16().count() <= 255
    })
}

/// Is `path` `root` or inside it? Paths should already be canonical (or
/// built from a canonical root). On Windows a `\\?\` prefix, `/` vs `\`
/// and letter case don't matter.
pub fn is_within(path: &Path, root: &Path) -> bool {
    strip_root(path, root).is_some()
}

/// `path` relative to `root` (empty for `root` itself), with the same
/// leniency as [`is_within`]. `None` if it's not inside.
pub fn strip_root(path: &Path, root: &Path) -> Option<PathBuf> {
    if cfg!(windows) {
        if let (Some(p), Some(r)) = (path.to_str(), root.to_str()) {
            return strip_root_windows(p, r).map(PathBuf::from);
        }
    }
    path.strip_prefix(root).ok().map(Path::to_path_buf)
}

/// [`strip_root`] with Windows rules, on strings (testable on any OS).
pub fn strip_root_windows(path: &str, root: &str) -> Option<String> {
    let p = windows_parts(path);
    let r = windows_parts(root);
    if p.len() < r.len() {
        return None;
    }
    let same = p
        .iter()
        .zip(&r)
        .all(|(a, b)| a == b || a.to_lowercase() == b.to_lowercase());
    same.then(|| p[r.len()..].join("\\"))
}

fn windows_parts(s: &str) -> Vec<String> {
    strip_verbatim_for_compare(s)
        .split(['\\', '/'])
        .filter(|c| !c.is_empty() && *c != ".")
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_verbatim_disk_and_unc_prefixes() {
        assert_eq!(
            simplify_verbatim_str(r"\\?\C:\Users\you\Downloads"),
            r"C:\Users\you\Downloads"
        );
        assert_eq!(simplify_verbatim_str(r"\\?\D:\"), r"D:\");
        assert_eq!(simplify_verbatim_str(r"\\?\d:"), r"d:");
        assert_eq!(
            simplify_verbatim_str(r"\\?\UNC\nas\share\Photos"),
            r"\\nas\share\Photos"
        );
        assert_eq!(simplify_verbatim_str(r"\\?\unc\nas\share"), r"\\nas\share");
        // Already plain, or not a Windows path at all.
        for s in [r"C:\x", r"\\nas\share\x", "/Users/you/Downloads", "", "rel"] {
            assert_eq!(simplify_verbatim_str(s), s);
        }
    }

    #[test]
    fn keeps_prefix_when_the_plain_form_means_something_else() {
        for s in [
            r"\\?\C:\Users\con\x",
            r"\\?\C:\Users\aux.txt",
            r"\\?\C:\Users\trailing.",
            r"\\?\C:\Users\space ",
            r"\\?\C:\a\..\b",
            r"\\?\C:\a\b?c",
            r"\\?\Volume{1234}\x",
            r"\\?\UNC\nas",
            r"\\?\UNC\\share",
        ] {
            assert_eq!(simplify_verbatim_str(s), s, "{s}");
        }
        let long = format!(r"\\?\C:\{}", "a".repeat(300));
        assert_eq!(simplify_verbatim_str(&long), long);
        // Under the limit is fine.
        let ok = format!(r"\\?\C:\{}\{}", "a".repeat(200), "b".repeat(40));
        assert_eq!(simplify_verbatim_str(&ok), &ok[4..]);
    }

    #[test]
    fn windows_containment_ignores_prefix_case_and_slashes() {
        let root = r"C:\Users\You\Downloads";
        assert_eq!(
            strip_root_windows(r"\\?\C:\Users\You\Downloads\a\b.txt", root).as_deref(),
            Some(r"a\b.txt")
        );
        assert_eq!(
            strip_root_windows(r"c:/users/you/downloads/New", root).as_deref(),
            Some("New")
        );
        assert_eq!(
            strip_root_windows(r"C:\Users\You\Downloads", r"\\?\C:\Users\You\Downloads\")
                .as_deref(),
            Some("")
        );
        assert_eq!(
            strip_root_windows(r"\\nas\share\x", r"\\?\UNC\NAS\share").as_deref(),
            Some("x")
        );
        assert_eq!(
            strip_root_windows(r"C:\Users\You\DownloadsOld\x", root),
            None
        );
        assert_eq!(strip_root_windows(r"D:\Users\You\Downloads\x", root), None);
        assert_eq!(strip_root_windows(r"C:\Users", root), None);
    }

    #[test]
    fn native_containment() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonicalize(dir.path()).unwrap();
        std::fs::create_dir(root.join("a")).unwrap();
        assert!(is_within(&root.join("a"), &root));
        assert!(is_within(&root, &root));
        assert_eq!(
            strip_root(&root.join("a/b"), &root),
            Some(PathBuf::from("a/b"))
        );
        assert!(!is_within(root.parent().unwrap(), &root));
    }

    #[test]
    fn canonicalize_has_no_verbatim_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let c = canonicalize(dir.path()).unwrap();
        assert!(c.is_absolute());
        assert!(!c.to_string_lossy().starts_with(VERBATIM));
    }

    #[test]
    fn falls_back_to_the_absolute_path_when_the_os_cant_canonicalize() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonicalize(dir.path()).unwrap();
        std::fs::create_dir(root.join("Drive")).unwrap();
        let broken =
            |_: &Path| -> io::Result<PathBuf> { Err(io::Error::other("incorrect function")) };

        // Exists, no symlinks: usable.
        let got = canonicalize_with(&root.join("Drive").join("."), broken).unwrap();
        assert_eq!(got, root.join("Drive"));

        // Missing: the original error.
        let err = canonicalize_with(&root.join("Missing"), broken).unwrap_err();
        assert_eq!(err.to_string(), "incorrect function");

        // `..` can't be resolved safely without the OS.
        assert!(canonicalize_with(&root.join("Drive/../Drive"), broken).is_err());

        // A symlink on the way could point anywhere: refused.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("Drive"), root.join("link")).unwrap();
            assert!(canonicalize_with(&root.join("link"), broken).is_err());
        }
    }

    #[test]
    fn lenient_resolution_of_paths_that_dont_exist_yet() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonicalize(dir.path()).unwrap();
        // The temp dir itself may sit behind a symlink (/var on macOS): the
        // missing tail is appended to the canonical ancestor.
        let got = resolve_lenient(&dir.path().join("not/yet"));
        assert_eq!(got, root.join("not").join("yet"));
        assert!(is_within(&got, &root));
    }
}
