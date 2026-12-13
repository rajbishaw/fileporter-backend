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
        explorer_select(path)
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
        c
    };
    // Explorer returns exit code 1 even on success, so only spawn errors count.
    let mut child = cmd.spawn()?;
    // Collect the exit status so the finished process doesn't linger.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// `explorer /select,"<path>"`. Explorer parses its own command line: it
/// needs the quotes around the path only (Rust's argument quoting would
/// wrap `/select,` too, and paths with spaces then open the default
/// folder), and it doesn't understand `\\?\` paths.
#[cfg(windows)]
fn explorer_select(path: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    let mut c = Command::new("explorer");
    c.raw_arg(format!(
        "/select,\"{}\"",
        explorer_path(&path.to_string_lossy())
    ));
    c
}

#[cfg(not(windows))]
fn explorer_select(_path: &Path) -> Command {
    unreachable!("Explorer is only used on Windows")
}

/// A path Explorer accepts: `\\?\C:\x` becomes `C:\x` and
/// `\\?\UNC\server\share\x` becomes `\\server\share\x`.
#[cfg_attr(not(windows), allow(dead_code))]
fn explorer_path(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::explorer_path;

    #[test]
    fn explorer_gets_plain_windows_paths() {
        assert_eq!(
            explorer_path(r"\\?\C:\Users\Your Name\Downloads\a b.pdf"),
            r"C:\Users\Your Name\Downloads\a b.pdf"
        );
        assert_eq!(
            explorer_path(r"\\?\UNC\nas\share\Photos\x.jpg"),
            r"\\nas\share\Photos\x.jpg"
        );
        assert_eq!(explorer_path(r"D:\Work\x.txt"), r"D:\Work\x.txt");
    }
}
