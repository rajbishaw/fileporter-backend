//! "Show in Finder / File Explorer".

use std::io;
use std::path::Path;
use std::process::Command;

/// Open the OS file manager with `path` selected. The caller must have
/// checked the path with the guard first.
pub fn reveal(path: &Path) -> io::Result<()> {
    if !path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "path does not exist",
        ));
    }
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg("-R").arg(path);
        c
    } else if cfg!(windows) {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path.as_os_str());
        let mut c = Command::new("explorer");
        c.arg(arg);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
        c
    };
    // Explorer returns exit code 1 even on success, so only spawn errors count.
    cmd.spawn().map(|_| ())
}
