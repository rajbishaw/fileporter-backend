//! Receiver-side path safety. Paths in an offer come from another computer:
//! they must never escape the destination folder.

use std::path::{Path, PathBuf};

pub const PART_SUFFIX: &str = ".fporter-part";

/// Turn a '/'-separated relative path from an offer into a safe relative
/// path. Refuses empty paths, absolute paths and `.`/`..` components.
/// Characters that are separators or invalid on some OS (`\`, `:`, control
/// characters) are replaced with `_`, so an unusual name doesn't sink the
/// whole transfer.
pub fn sanitize_rel(rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') || rel.len() > 4096 {
        return None;
    }
    let mut out = PathBuf::new();
    let mut parts = 0;
    for comp in rel.split('/') {
        if comp.is_empty() || comp == "." || comp == ".." {
            return None;
        }
        let clean: String = comp
            .chars()
            .map(|c| match c {
                '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                c if c.is_control() => '_',
                c => c,
            })
            .collect();
        // Windows silently drops trailing dots and spaces; make that explicit
        // so two different names can't land on the same file.
        let clean = clean.trim_end_matches(['.', ' ']).to_string();
        if clean.is_empty() || clean.len() > 255 {
            return None;
        }
        out.push(clean);
        parts += 1;
    }
    (parts <= 64).then_some(out)
}

/// `path` with `.fporter-part` appended to its file name.
pub fn part_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(PART_SUFFIX);
    path.with_file_name(name)
}

pub use fp_fs::trash::move_to_trash;

/// First free "name (n).ext" next to `path` (used for Keep both).
pub fn keep_both_path(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()));
    for n in 1.. {
        let candidate =
            path.with_file_name(format!("{stem} ({n}){}", ext.as_deref().unwrap_or("")));
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(part_path(&f), dir.path().join("photo.jpg.fporter-part"));
    }
}
