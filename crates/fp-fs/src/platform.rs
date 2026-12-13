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

/// When the file was added to its current folder (macOS "Date Added":
/// download, copy or move into the folder). `None` elsewhere or if the
/// volume doesn't record it. One `getattrlist` call; not used by scans.
#[cfg(target_os = "macos")]
pub fn added_time(path: &std::path::Path) -> Option<std::time::SystemTime> {
    use std::os::unix::ffi::OsStrExt;
    use std::time::{Duration, UNIX_EPOCH};

    #[repr(C, packed(4))]
    struct Buf {
        len: u32,
        added: libc::timespec,
    }
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_ADDEDTIME,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    let mut buf = std::mem::MaybeUninit::<Buf>::zeroed();
    // SAFETY: valid C string, attrlist and a buffer of the size passed.
    let rc = unsafe {
        libc::getattrlist(
            c.as_ptr(),
            (&mut attrs as *mut libc::attrlist).cast(),
            buf.as_mut_ptr().cast(),
            std::mem::size_of::<Buf>(),
            libc::FSOPT_NOFOLLOW,
        )
    };
    if rc != 0 {
        return None;
    }
    // SAFETY: zero-initialised and filled by the kernel.
    let buf = unsafe { buf.assume_init() };
    let len = buf.len;
    if (len as usize) < std::mem::size_of::<Buf>() {
        return None; // attribute not returned by this volume
    }
    let ts = buf.added;
    let secs = u64::try_from(ts.tv_sec).ok()?;
    if secs == 0 {
        return None;
    }
    Some(UNIX_EPOCH + Duration::new(secs, ts.tv_nsec.clamp(0, 999_999_999) as u32))
}

#[cfg(not(target_os = "macos"))]
pub fn added_time(_path: &std::path::Path) -> Option<std::time::SystemTime> {
    None
}

#[cfg(all(test, target_os = "macos"))]
mod added_tests {
    #[test]
    fn added_time_is_recent_for_a_new_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("x.txt");
        std::fs::write(&p, "x").unwrap();
        // APFS records it; other volumes may not.
        if let Some(t) = super::added_time(&p) {
            let age = std::time::SystemTime::now()
                .duration_since(t)
                .unwrap_or_default();
            assert!(age.as_secs() < 600, "{age:?}");
        }
        assert!(super::added_time(&d.path().join("missing")).is_none());
    }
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
