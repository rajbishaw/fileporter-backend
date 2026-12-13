//! Platform facts and capability flags. Real Windows/macOS adapters grow here
//! (and in `fp-fs`) during Milestone 8.

use fp_core::dto::{Capabilities, Os};

pub fn os_version() -> String {
    let info = os_info::get();
    format!("{} {}", info.os_type(), info.version())
}

/// Default device name shown to other computers: the OS host name, without a
/// `.local` suffix.
pub fn device_name() -> String {
    let raw = gethostname::gethostname().to_string_lossy().into_owned();
    let name = raw.trim_end_matches(".local").trim();
    if name.is_empty() {
        "FilePorter device".to_string()
    } else {
        name.to_string()
    }
}

pub fn capabilities() -> Capabilities {
    let os = Os::current();
    Capabilities {
        os,
        trash: true,
        // Only macOS reports where a trashed file landed (NSFileManager, see
        // fp_fs::trash); the Recycle Bin / Linux trash crate path doesn't, so
        // undo there tells the user to restore by hand.
        trash_undo: matches!(os, Os::Macos),
        lan_discovery: true,
        folder_monitoring: true,
        resumable_transfers: true,
        keep_awake: fp_net::awake::supported(),
        long_paths: true,
        trash_label: match os {
            Os::Windows => "Recycle Bin",
            _ => "Trash",
        }
        .to_string(),
        file_manager_label: match os {
            Os::Macos => "Finder",
            Os::Windows => "File Explorer",
            Os::Linux => "Files",
        }
        .to_string(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn trash_undo_only_where_trash_reports_the_location() {
        // fp_fs::trash returns the trashed file's new location only on macOS.
        assert_eq!(super::capabilities().trash_undo, cfg!(target_os = "macos"));
    }
}
