//! Path guard: every path the backend touches must resolve inside a folder
//! the user granted. Paths are canonicalised first, so `..` segments and
//! symlinks can't be used to escape.

use std::path::{Component, Path, PathBuf};

use fp_core::{AppError, ErrorCode};

#[derive(Debug, thiserror::Error)]
pub enum GuardError {
    #[error("path escapes the granted folder")]
    OutsideRoot,
    #[error("relative path is not allowed: {0}")]
    BadRelative(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<GuardError> for AppError {
    fn from(e: GuardError) -> Self {
        match e {
            GuardError::OutsideRoot | GuardError::BadRelative(_) => AppError::new(
                ErrorCode::PathNotAllowed,
                "That location is outside the folders FilePorter can use.",
            ),
            GuardError::Io(io) => AppError::from_io(&io),
        }
    }
}

/// A canonicalised granted folder.
#[derive(Debug, Clone)]
pub struct PathGuard {
    root: PathBuf,
}

impl PathGuard {
    /// Canonicalise `root`. Fails if it doesn't exist or can't be read.
    pub fn new(root: &Path) -> Result<Self, GuardError> {
        Ok(Self {
            root: crate::paths::canonicalize(root)?,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Join a stored relative path to the root, rejecting absolute paths,
    /// `..`, and drive prefixes. Doesn't touch the filesystem.
    pub fn join(&self, rel: &str) -> Result<PathBuf, GuardError> {
        let rel_path = Path::new(rel);
        let mut out = self.root.clone();
        for c in rel_path.components() {
            match c {
                Component::Normal(part) => out.push(part),
                Component::CurDir => {}
                _ => return Err(GuardError::BadRelative(rel.to_string())),
            }
        }
        Ok(out)
    }

    /// Resolve an existing path and check it is inside the root (following
    /// symlinks, so a link pointing outside is rejected).
    pub fn check_existing(&self, path: &Path) -> Result<PathBuf, GuardError> {
        let canonical = crate::paths::canonicalize(path)?;
        if crate::paths::is_within(&canonical, &self.root) {
            Ok(canonical)
        } else {
            Err(GuardError::OutsideRoot)
        }
    }

    /// `join` then `check_existing`.
    pub fn resolve(&self, rel: &str) -> Result<PathBuf, GuardError> {
        let joined = self.join(rel)?;
        self.check_existing(&joined)
    }
}

/// `true` for a filesystem or volume root (`/`, `C:\`, `/Volumes/X`), which
/// FilePorter refuses to grant as a whole.
pub fn is_volume_root(path: &Path) -> bool {
    if path.parent().is_none() {
        return true;
    }
    let comps: Vec<_> = path.components().collect();
    // /Volumes/<name> on macOS, /media/<user>/<name> and /mnt/<name> on Linux.
    matches!(
        comps.as_slice(),
        [Component::RootDir, Component::Normal(v), Component::Normal(_)] if *v == "Volumes" || *v == "mnt"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_rejects_escapes() {
        let dir = tempfile::tempdir().unwrap();
        let g = PathGuard::new(dir.path()).unwrap();
        assert!(g.join("a/b.txt").is_ok());
        assert!(g.join("./a.txt").is_ok());
        assert!(matches!(
            g.join("../etc/passwd"),
            Err(GuardError::BadRelative(_))
        ));
        assert!(matches!(
            g.join("a/../../x"),
            Err(GuardError::BadRelative(_))
        ));
        assert!(matches!(
            g.join("/etc/passwd"),
            Err(GuardError::BadRelative(_))
        ));
    }

    #[test]
    fn check_existing_rejects_outside_paths() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("in.txt"), "x").unwrap();
        std::fs::write(other.path().join("out.txt"), "x").unwrap();
        let g = PathGuard::new(root.path()).unwrap();
        assert!(g.resolve("in.txt").is_ok());
        assert!(matches!(
            g.check_existing(&other.path().join("out.txt")),
            Err(GuardError::OutsideRoot)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_pointing_outside_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("secret.txt"), "x").unwrap();
        std::os::unix::fs::symlink(
            other.path().join("secret.txt"),
            root.path().join("link.txt"),
        )
        .unwrap();
        let g = PathGuard::new(root.path()).unwrap();
        assert!(matches!(
            g.resolve("link.txt"),
            Err(GuardError::OutsideRoot)
        ));
    }

    #[test]
    fn volume_roots() {
        assert!(is_volume_root(Path::new("/")));
        assert!(is_volume_root(Path::new("/Volumes/Backup")));
        assert!(!is_volume_root(Path::new("/Volumes/Backup/Projects")));
        assert!(!is_volume_root(Path::new("/Users/alex/Downloads")));
    }
}
