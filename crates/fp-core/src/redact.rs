//! Helpers to keep filenames and absolute paths out of logs by default.

use std::hash::{Hash, Hasher};
use std::path::Path;

/// A log-safe token for a path: a short stable hash plus the extension, e.g.
/// `<path:3f9a1c2b.pdf>`. The same path always gives the same token, so logs
/// can still be correlated without revealing names.
pub fn path(p: &Path) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    let hash = h.finish() as u32;
    match p.extension().and_then(|e| e.to_str()) {
        Some(ext) => format!("<path:{hash:08x}.{ext}>"),
        None => format!("<path:{hash:08x}>"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn hides_name_keeps_extension() {
        let t = super::path(Path::new("/Users/someone/Tax_Return_2025.pdf"));
        assert!(t.ends_with(".pdf>"));
        assert!(!t.contains("Tax"));
        assert_eq!(
            t,
            super::path(Path::new("/Users/someone/Tax_Return_2025.pdf"))
        );
    }
}
