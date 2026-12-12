//! Per-OS file attributes: hidden flag and cloud placeholders.
//!
//! Placeholders (iCloud "dataless" files, OneDrive/Dropbox online-only files)
//! must never be opened or hashed, because reading them triggers a download.

use std::fs::Metadata;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Attributes {
    pub hidden: bool,
    pub placeholder: bool,
}

#[cfg(target_os = "macos")]
pub fn attributes(meta: &Metadata) -> Attributes {
    use std::os::macos::fs::MetadataExt;
    const UF_HIDDEN: u32 = 0x0000_8000;
    const SF_DATALESS: u32 = 0x4000_0000;
    let flags = meta.st_flags();
    Attributes {
        hidden: flags & UF_HIDDEN != 0,
        placeholder: flags & SF_DATALESS != 0,
    }
}

#[cfg(windows)]
pub fn attributes(meta: &Metadata) -> Attributes {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    let a = meta.file_attributes();
    Attributes {
        hidden: a & (HIDDEN | SYSTEM) != 0,
        placeholder: a & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0,
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn attributes(_meta: &Metadata) -> Attributes {
    Attributes::default()
}

/// Older iCloud Drive versions replace an evicted `Report.pdf` with a hidden
/// stub named `.Report.pdf.icloud`. Returns the real name for such stubs.
pub fn icloud_stub_name(file_name: &str) -> Option<&str> {
    file_name
        .strip_prefix('.')?
        .strip_suffix(".icloud")
        .filter(|n| !n.is_empty())
}

/// macOS package directories (apps, photo libraries…) look like folders but
/// must be treated as a single item: reorganising their insides breaks them.
pub fn is_package_dir(dir_name: &str) -> bool {
    let Some((_, ext)) = dir_name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "app"
            | "bundle"
            | "framework"
            | "plugin"
            | "kext"
            | "photoslibrary"
            | "photolibrary"
            | "musiclibrary"
            | "tvlibrary"
            | "fcpbundle"
            | "imovielibrary"
            | "logicx"
            | "band"
            | "xcodeproj"
            | "xcworkspace"
            | "lrlibrary"
            | "rtfd"
            | "pages"
            | "numbers"
            | "key"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icloud_stubs() {
        assert_eq!(icloud_stub_name(".Report.pdf.icloud"), Some("Report.pdf"));
        assert_eq!(icloud_stub_name("Report.pdf"), None);
        assert_eq!(icloud_stub_name("..icloud"), None);
    }

    #[test]
    fn packages() {
        assert!(is_package_dir("Safari.app"));
        assert!(is_package_dir("Photos Library.photoslibrary"));
        assert!(!is_package_dir("Projects"));
        assert!(!is_package_dir("v1.2"));
    }
}
