//! Receiver-side path safety. Paths in an offer come from another computer:
//! they must never escape the destination folder, and every name must be one
//! this computer's file system can actually store (and Explorer can open).
//!
//! Names are cleaned rather than refused wherever possible, so one odd name
//! doesn't sink a whole transfer:
//! - Unicode is normalised to NFC (Macs often send decomposed names, which
//!   would otherwise sit next to a visually identical file on Windows);
//! - characters Windows can't store (`<>:"/\|?*`, control characters) become
//!   `_`, and trailing dots and spaces are dropped;
//! - Windows device names (`CON`, `NUL`, `COM1`, `aux.c`, ...) get a `_`
//!   prefix, on every receiver, so the files can be moved to Windows later;
//! - over-long names are shortened, keeping the extension: 255 UTF-16 units
//!   on Windows (NTFS), 255 bytes elsewhere;
//! - names that collide inside one offer (e.g. `Photo.JPG` and `photo.jpg`
//!   on a case-insensitive disk) are renamed `name (2).ext`.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use unicode_normalization::UnicodeNormalization;

/// Extension of a file still being received. Kept (rather than `.part`) so
/// the folder watcher and the clean-up suggestions recognise them.
pub const PART_SUFFIX: &str = ".fporter-part";

/// Longest file name the receiving file system stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameLimit {
    /// NTFS / exFAT: UTF-16 code units.
    Utf16Units(usize),
    /// APFS, ext4 and most Unix file systems: bytes of UTF-8.
    Bytes(usize),
}

impl NameLimit {
    /// The limit of the file systems this computer normally uses.
    pub const HOST: NameLimit = if cfg!(windows) {
        NameLimit::Utf16Units(255)
    } else {
        NameLimit::Bytes(255)
    };

    fn measure(self, s: &str) -> usize {
        match self {
            NameLimit::Utf16Units(_) => s.encode_utf16().count(),
            NameLimit::Bytes(_) => s.len(),
        }
    }

    fn max(self) -> usize {
        match self {
            NameLimit::Utf16Units(n) | NameLimit::Bytes(n) => n,
        }
    }

    fn fits(self, s: &str) -> bool {
        self.measure(s) <= self.max()
    }
}

/// NFC form of `s`.
pub fn nfc(s: &str) -> String {
    s.nfc().collect()
}

/// Windows device names, reserved with or without an extension and in any
/// case: `CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9` (also
/// with superscript digits), `CONIN$`, `CONOUT$`.
pub fn is_reserved_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or("").trim_end_matches(' ');
    let upper = base.to_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => {
            let mut chars = upper.chars();
            let prefix: String = chars.by_ref().take(3).collect();
            let digit = chars.next();
            (prefix == "COM" || prefix == "LPT")
                && chars.next().is_none()
                && matches!(digit, Some('1'..='9' | '¹' | '²' | '³'))
        }
    }
}

/// Split "name.ext" into ("name", ".ext") when the extension looks like one
/// (short, no spaces); otherwise the whole name is the stem.
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => {
            let ext = &name[i..];
            let n = ext.chars().count();
            if (2..=16).contains(&n) && !ext.contains(' ') {
                (&name[..i], ext)
            } else {
                (name, "")
            }
        }
        _ => (name, ""),
    }
}

/// `stem` shortened (by whole characters) so `stem + tail` fits `limit`.
/// If even an empty stem doesn't fit, the tail itself is shortened.
fn fit_parts(stem: &str, tail: &str, limit: NameLimit) -> String {
    let joined = format!("{stem}{tail}");
    if limit.fits(&joined) {
        return joined;
    }
    let room = limit.max().saturating_sub(limit.measure(tail));
    if room == 0 {
        let mut out = String::new();
        for c in joined.chars() {
            let mut next = out.clone();
            next.push(c);
            if !limit.fits(&next) {
                break;
            }
            out = next;
        }
        return out;
    }
    let mut kept = String::new();
    let mut used = 0;
    for c in stem.chars() {
        let w = limit.measure(c.encode_utf8(&mut [0u8; 4]));
        if used + w > room {
            break;
        }
        used += w;
        kept.push(c);
    }
    let kept = kept.trim_end_matches(['.', ' ']);
    let kept = if kept.is_empty() { "_" } else { kept };
    format!("{kept}{tail}")
}

/// `name` shortened to fit `limit`, keeping its extension.
pub fn fit_name(name: &str, limit: NameLimit) -> String {
    let (stem, ext) = split_ext(name);
    fit_parts(stem, ext, limit)
}

/// "name (n).ext", shortened to fit `limit` if needed.
pub fn numbered_name(name: &str, n: u32, limit: NameLimit) -> String {
    let (stem, ext) = split_ext(name);
    fit_parts(stem, &format!(" ({n}){ext}"), limit)
}

/// One cleaned path component, or `None` if nothing usable is left.
fn sanitize_component(comp: &str, limit: NameLimit) -> Option<String> {
    let clean: String = nfc(comp)
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    // Windows silently drops trailing dots and spaces; make that explicit
    // so two different names can't land on the same file.
    let clean = clean.trim_end_matches(['.', ' ']);
    if clean.is_empty() {
        return None;
    }
    let mut out = fit_name(clean, limit);
    if is_reserved_name(&out) {
        out = fit_name(&format!("_{out}"), limit);
    }
    Some(out)
}

/// Turn a '/'-separated relative path from an offer into a safe relative
/// path for this computer. Refuses empty paths, absolute paths and
/// `.`/`..` components; everything else is cleaned (see the module docs).
pub fn sanitize_rel(rel: &str) -> Option<PathBuf> {
    sanitize_rel_for(rel, NameLimit::HOST)
}

/// [`sanitize_rel`] for a given file-name limit (tests use both).
pub fn sanitize_rel_for(rel: &str, limit: NameLimit) -> Option<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') || rel.len() > 4096 {
        return None;
    }
    let mut out = PathBuf::new();
    let mut parts = 0;
    for comp in rel.split('/') {
        if comp.is_empty() || comp == "." || comp == ".." {
            return None;
        }
        out.push(sanitize_component(comp, limit)?);
        parts += 1;
    }
    (parts <= 64).then_some(out)
}

/// How two received paths are compared: NFC and case-insensitive (Mac and
/// Windows disks are case-insensitive by default).
fn collision_key(p: &Path) -> String {
    let parts: Vec<String> = p
        .components()
        .map(|c| nfc(&c.as_os_str().to_string_lossy()).to_lowercase())
        .collect();
    parts.join("/")
}

/// Rename later paths that would land on the same file as an earlier one
/// ("Photo.JPG" then "photo.jpg" → "photo (2).jpg"). Returns how many were
/// renamed.
pub fn dedupe_rels(rels: &mut [PathBuf], limit: NameLimit) -> usize {
    let mut seen: HashSet<String> = HashSet::with_capacity(rels.len());
    let mut renamed = 0;
    for rel in rels.iter_mut() {
        let mut key = collision_key(rel);
        if seen.contains(&key) {
            let name = rel
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            for n in 2.. {
                let candidate = rel.with_file_name(numbered_name(&name, n, limit));
                let k = collision_key(&candidate);
                if !seen.contains(&k) {
                    *rel = candidate;
                    key = k;
                    break;
                }
            }
            renamed += 1;
        }
        seen.insert(key);
    }
    renamed
}

/// Where a file is written while it arrives: a short hidden name in the
/// target's folder, so a name near the length limit still has room. The
/// same target always gives the same name (resume finds it again).
pub fn part_path(target: &Path) -> PathBuf {
    let h = blake3::hash(target.as_os_str().as_encoded_bytes());
    let hex: String = h.as_bytes()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    target.with_file_name(format!(".fp-{hex}{PART_SUFFIX}"))
}

/// The partial-file name older builds used (`name.fporter-part`), so it can
/// be cleaned up.
pub fn legacy_part_path(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(PART_SUFFIX);
    target.with_file_name(name)
}

pub use fp_fs::trash::move_to_trash;

/// Finds files already in the destination by their NFC name, so an
/// incoming "Résumé.pdf" (NFC) matches an existing decomposed (NFD) one on
/// file systems that don't normalise (NTFS, ext4). Folder listings are read
/// once per folder and only for non-ASCII names.
#[derive(Default)]
pub struct ExistingNames {
    /// Per folder: NFC name → actual path, for entries not already in NFC.
    dirs: HashMap<PathBuf, HashMap<String, PathBuf>>,
}

impl ExistingNames {
    /// The existing file or folder `target` would collide with, if any.
    pub fn find(&mut self, target: &Path) -> Option<PathBuf> {
        if std::fs::symlink_metadata(target).is_ok() {
            return Some(target.to_path_buf());
        }
        let name = target.file_name()?.to_str()?;
        if name.is_ascii() {
            return None;
        }
        let parent = target.parent()?;
        let index = self
            .dirs
            .entry(parent.to_path_buf())
            .or_insert_with(|| index_unnormalised(parent));
        let found = index.get(&nfc(name))?;
        std::fs::symlink_metadata(found)
            .is_ok()
            .then(|| found.clone())
    }
}

fn index_unnormalised(dir: &Path) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(s) = name.to_str() else { continue };
        let n = nfc(s);
        if n != s {
            out.insert(n, e.path());
        }
    }
    out
}

/// First free "name (n).ext" next to `path` (used for Keep both).
pub fn keep_both_path(path: &Path) -> PathBuf {
    keep_both_in(path, &mut ExistingNames::default(), NameLimit::HOST)
}

/// [`keep_both_path`], checking names by NFC with `names`.
pub fn keep_both_in(path: &Path, names: &mut ExistingNames, limit: NameLimit) -> PathBuf {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    for n in 1.. {
        let candidate = path.with_file_name(numbered_name(&name, n, limit));
        if names.find(&candidate).is_none() {
            return candidate;
        }
    }
    unreachable!()
}

/// Waits between attempts to put a received file in place: about a second
/// in all, for antivirus or the search indexer to let go of the new file.
pub const RENAME_WAITS: [Duration; 5] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(150),
    Duration::from_millis(250),
    Duration::from_millis(450),
];

/// A file briefly held by another program (Windows: access denied, sharing
/// or lock violation). Elsewhere these errors don't clear up by waiting.
pub fn is_transient_lock(e: &io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

/// The file is open in another program that doesn't share it (Windows
/// sharing or lock violation).
pub fn is_locked(e: &io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33))
}

/// Run `op`, retrying after each of `waits` while it fails with an error
/// `transient` accepts. Blocking: call from a blocking thread.
pub fn retry_io<T>(
    mut op: impl FnMut() -> io::Result<T>,
    transient: impl Fn(&io::Error) -> bool,
    waits: &[Duration],
) -> io::Result<T> {
    let mut waits = waits.iter();
    loop {
        match op() {
            Err(e) if transient(&e) => match waits.next() {
                Some(w) => std::thread::sleep(*w),
                None => return Err(e),
            },
            r => return r,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BYTES: NameLimit = NameLimit::Bytes(255);
    const UTF16: NameLimit = NameLimit::Utf16Units(255);

    #[test]
    fn traversal_and_absolute_paths_are_refused() {
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a//b",
            "./a",
            "a/.",
            "..",
            "...",
            " ",
        ] {
            assert!(sanitize_rel(bad).is_none(), "{bad:?} should be refused");
        }
        let deep = vec!["d"; 65].join("/");
        assert!(sanitize_rel(&deep).is_none());
    }

    #[test]
    fn odd_characters_are_replaced_not_refused() {
        assert_eq!(
            sanitize_rel("Design assets/logo.svg").unwrap(),
            Path::new("Design assets").join("logo.svg")
        );
        assert_eq!(sanitize_rel("a\\..\\b").unwrap(), PathBuf::from("a_.._b"));
        assert_eq!(sanitize_rel("C:/x").unwrap(), Path::new("C_").join("x"));
        assert_eq!(
            sanitize_rel("report v2. ").unwrap(),
            PathBuf::from("report v2")
        );
        assert_eq!(
            sanitize_rel("tab\there").unwrap(),
            PathBuf::from("tab_here")
        );
        assert_eq!(
            sanitize_rel("Résumé.pdf").unwrap(),
            PathBuf::from("Résumé.pdf")
        );
        assert_eq!(
            sanitize_rel("q<1>|\"x\"?*.txt").unwrap(),
            PathBuf::from("q_1___x___.txt")
        );
    }

    #[test]
    fn windows_device_names_are_prefixed_on_every_receiver() {
        for (name, want) in [
            ("CON", "_CON"),
            ("nul", "_nul"),
            ("aux.c", "_aux.c"),
            ("Com1.txt", "_Com1.txt"),
            ("lpt9", "_lpt9"),
            ("NUL.tar.gz", "_NUL.tar.gz"),
            ("con .txt", "_con .txt"),
            ("prn.", "_prn"),
            ("COM¹", "_COM¹"),
        ] {
            assert_eq!(sanitize_rel(name).unwrap(), PathBuf::from(want), "{name:?}");
        }
        // Folders too.
        assert_eq!(
            sanitize_rel("aux/file.txt").unwrap(),
            Path::new("_aux").join("file.txt")
        );
        for fine in [
            "CONSOLE.txt",
            "com10",
            "LPT0",
            "nully",
            "auxiliary.c",
            "COM",
        ] {
            assert!(!is_reserved_name(fine), "{fine}");
            assert_eq!(sanitize_rel(fine).unwrap(), PathBuf::from(fine));
        }
    }

    #[test]
    fn decomposed_names_become_nfc() {
        let nfd = "Re\u{301}sume\u{301}.pdf";
        let got = sanitize_rel(nfd).unwrap();
        assert_eq!(got, PathBuf::from("Résumé.pdf"));
        assert_eq!(got.to_str().unwrap().chars().count(), 10);
    }

    #[test]
    fn long_names_are_shortened_keeping_the_extension() {
        // 250 ASCII characters + ".jpg" = 254: fits as is, and the partial
        // file's name stays short.
        let name = format!("{}.jpg", "a".repeat(250));
        let p = sanitize_rel_for(&name, BYTES).unwrap();
        assert_eq!(p, PathBuf::from(&name));
        let part = part_path(&Path::new("/dest").join(&p));
        assert!(part.file_name().unwrap().len() < 40, "{part:?}");

        // 300 characters: shortened to 255, extension kept.
        let long = format!("{}.jpeg", "b".repeat(300));
        let p = sanitize_rel_for(&long, BYTES).unwrap();
        let s = p.to_str().unwrap();
        assert_eq!(s.len(), 255);
        assert!(s.ends_with(".jpeg"));

        // Japanese: 100 characters are 300 bytes of UTF-8 but 100 UTF-16
        // units. Windows keeps them; byte-limited disks shorten them on a
        // character boundary.
        let jp = format!("{}.txt", "写".repeat(100));
        assert_eq!(sanitize_rel_for(&jp, UTF16).unwrap(), PathBuf::from(&jp));
        let short = sanitize_rel_for(&jp, BYTES).unwrap();
        let s = short.to_str().unwrap();
        assert!(s.len() <= 255 && s.ends_with(".txt"), "{s}");
        assert_eq!(s.chars().filter(|c| *c == '写').count(), 83);

        // Emoji (two UTF-16 units each) are never split in half.
        let emoji = "😀".repeat(200);
        let s = sanitize_rel_for(&emoji, UTF16).unwrap();
        assert_eq!(s.to_str().unwrap().encode_utf16().count(), 254);

        // An absurdly long "extension" is shortened as part of the name.
        let odd = format!("x.{}", "e".repeat(400));
        let s = sanitize_rel_for(&odd, BYTES).unwrap();
        assert_eq!(s.to_str().unwrap().len(), 255);
    }

    #[test]
    fn collisions_inside_an_offer_are_renamed() {
        let mut rels: Vec<PathBuf> = [
            "Photo.JPG",
            "photo.jpg",
            "PHOTO.jpg",
            "Re\u{301}sume\u{301}.pdf",
            "Résumé.pdf",
            "dir/a.txt",
            "DIR/A.txt",
            "dir/b.txt",
        ]
        .iter()
        .map(|r| sanitize_rel(r).unwrap())
        .collect();
        assert_eq!(dedupe_rels(&mut rels, BYTES), 4);
        let got: Vec<String> = rels
            .iter()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        assert_eq!(
            got,
            [
                "Photo.JPG",
                "photo (2).jpg",
                "PHOTO (3).jpg",
                "Résumé.pdf",
                "Résumé (2).pdf",
                "dir/a.txt",
                "DIR/A (2).txt",
                "dir/b.txt",
            ]
        );
        // A renamed long name still fits.
        let long = "z".repeat(255);
        let mut rels = vec![PathBuf::from(&long), PathBuf::from(long.to_uppercase())];
        dedupe_rels(&mut rels, BYTES);
        let second = rels[1].to_str().unwrap();
        assert_eq!(second.len(), 255);
        assert!(second.ends_with(" (2)"));
    }

    #[test]
    fn existing_files_are_found_by_nfc_name() {
        let dir = tempfile::tempdir().unwrap();
        let nfd = dir.path().join("Re\u{301}sume\u{301}.pdf");
        std::fs::write(&nfd, b"old").unwrap();
        std::fs::write(dir.path().join("Re\u{301}sume\u{301} (1).pdf"), b"").unwrap();
        let mut names = ExistingNames::default();
        let found = names.find(&dir.path().join("Résumé.pdf"));
        assert!(found.is_some(), "the decomposed file counts as existing");
        assert!(names.find(&dir.path().join("Other.pdf")).is_none());
        // Keep both skips names taken in either form.
        let kb = keep_both_in(&dir.path().join("Résumé.pdf"), &mut names, BYTES);
        assert_eq!(kb, dir.path().join("Résumé (2).pdf"));
    }

    #[test]
    fn keep_both_and_part_names() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("photo.jpg");
        std::fs::write(&f, b"").unwrap();
        assert_eq!(keep_both_path(&f), dir.path().join("photo (1).jpg"));
        std::fs::write(dir.path().join("photo (1).jpg"), b"").unwrap();
        assert_eq!(keep_both_path(&f), dir.path().join("photo (2).jpg"));
        assert_eq!(
            keep_both_path(&dir.path().join("README")),
            dir.path().join("README (1)")
        );
        let part = part_path(&f);
        assert_eq!(part.parent(), f.parent());
        let name = part.file_name().unwrap().to_str().unwrap();
        assert!(
            name.starts_with(".fp-") && name.ends_with(PART_SUFFIX),
            "{name}"
        );
        assert_eq!(part, part_path(&f), "stable for resume");
        assert_ne!(part, part_path(&dir.path().join("Photo.jpg")));
        assert_eq!(
            legacy_part_path(&f),
            dir.path().join("photo.jpg.fporter-part")
        );
    }

    #[test]
    fn retries_only_transient_errors_and_gives_up() {
        let waits = [Duration::from_millis(1); 3];
        let mut n = 0;
        let r = retry_io(
            || {
                n += 1;
                if n < 3 {
                    Err(io::Error::from(io::ErrorKind::PermissionDenied))
                } else {
                    Ok(n)
                }
            },
            |e| e.kind() == io::ErrorKind::PermissionDenied,
            &waits,
        );
        assert_eq!(r.unwrap(), 3);
        let mut n = 0;
        let r: io::Result<()> = retry_io(
            || {
                n += 1;
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            },
            |_| true,
            &waits,
        );
        assert!(r.is_err());
        assert_eq!(n, 4, "first try plus one per wait");
        let mut n = 0;
        let _ = retry_io(
            || -> io::Result<()> {
                n += 1;
                Err(io::Error::from(io::ErrorKind::NotFound))
            },
            |e| e.kind() == io::ErrorKind::PermissionDenied,
            &waits,
        );
        assert_eq!(n, 1, "other errors aren't retried");
        assert_eq!(
            RENAME_WAITS.iter().sum::<Duration>(),
            Duration::from_secs(1)
        );
    }
}
