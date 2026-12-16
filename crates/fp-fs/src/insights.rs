//! Bounded, read-only measurements of a fixed catalog of known storage paths.

#[cfg(unix)]
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fp_core::dto::{SpaceInsight, SpaceInsightSizeBasis, SpaceInsightStatus, SpaceInsightsSummary};
use walkdir::WalkDir;

const MAX_DURATION: Duration = Duration::from_secs(5);
const MAX_ENTRIES_PER_LOCATION: usize = 50_000;
const MAX_DEPTH: usize = 64;

struct Location {
    id: &'static str,
    label: &'static str,
    display_path: &'static str,
    path: PathBuf,
}

pub fn measure() -> SpaceInsightsSummary {
    let measured_at = fp_core::time::now();
    let Some(locations) = catalog() else {
        return SpaceInsightsSummary {
            supported: false,
            measured_at,
            measured_bytes: 0,
            complete: false,
            items: Vec::new(),
        };
    };

    let started = Instant::now();
    let mut measured_bytes = 0u64;
    let mut complete = true;
    let mut items = Vec::with_capacity(locations.len());
    for location in locations {
        let item = if started.elapsed() >= MAX_DURATION {
            SpaceInsight {
                id: location.id.into(),
                label: location.label.into(),
                location: location.display_path.into(),
                status: SpaceInsightStatus::NotMeasured,
                bytes: None,
                file_count: 0,
                size_basis: size_basis(),
                note: Some("The overall measurement time limit was reached.".into()),
            }
        } else {
            measure_location(
                location,
                Instant::now() + MAX_DURATION.saturating_sub(started.elapsed()),
                MAX_ENTRIES_PER_LOCATION,
            )
        };
        if let Some(bytes) = item.bytes {
            measured_bytes = measured_bytes.saturating_add(bytes);
        }
        complete &= item.status == SpaceInsightStatus::Measured;
        items.push(item);
    }

    SpaceInsightsSummary {
        supported: true,
        measured_at,
        measured_bytes,
        complete,
        items,
    }
}

pub fn catalog_paths() -> Option<Vec<(String, PathBuf)>> {
    catalog().map(|locations| {
        locations
            .into_iter()
            .map(|location| (location.id.to_string(), location.path))
            .collect()
    })
}

fn measure_location(location: Location, deadline: Instant, max_entries: usize) -> SpaceInsight {
    let base = |status, bytes, file_count, note| SpaceInsight {
        id: location.id.into(),
        label: location.label.into(),
        location: location.display_path.into(),
        status,
        bytes,
        file_count,
        size_basis: size_basis(),
        note,
    };
    match std::fs::symlink_metadata(&location.path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
        Ok(_) => {
            return base(
                SpaceInsightStatus::Unavailable,
                None,
                0,
                Some("The known location is not a directory.".into()),
            )
        }
        Err(error) => {
            let note = match error.kind() {
                std::io::ErrorKind::NotFound => "The known location does not exist.",
                std::io::ErrorKind::PermissionDenied => "Access is restricted.",
                _ => "The known location could not be read.",
            };
            return base(SpaceInsightStatus::Unavailable, None, 0, Some(note.into()));
        }
    }

    let mut bytes = 0u64;
    let mut file_count = 0u32;
    let mut visited = 0usize;
    let mut partial = false;
    let placeholder_directory_skipped = std::cell::Cell::new(false);
    #[cfg(unix)]
    let mut hard_links = HashSet::new();

    let walker = WalkDir::new(&location.path)
        .follow_links(false)
        .max_depth(MAX_DEPTH)
        .max_open(16)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 || !entry.file_type().is_dir() {
                return true;
            }
            match std::fs::symlink_metadata(entry.path()) {
                Ok(metadata) if crate::platform::attributes(&metadata).placeholder => {
                    placeholder_directory_skipped.set(true);
                    false
                }
                Ok(_) => true,
                Err(_) => true,
            }
        });

    for entry in walker {
        if Instant::now() >= deadline || visited >= max_entries {
            partial = true;
            break;
        }
        visited += 1;
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                partial = true;
                continue;
            }
        };
        if entry.depth() >= MAX_DEPTH && entry.file_type().is_dir() {
            partial = true;
        }
        if entry.depth() == 0 || !entry.file_type().is_file() {
            continue;
        }
        let metadata = match std::fs::symlink_metadata(entry.path()) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => metadata,
            Ok(_) => continue,
            Err(_) => {
                partial = true;
                continue;
            }
        };
        if crate::platform::attributes(&metadata).placeholder {
            partial = true;
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if metadata.nlink() > 1 && !hard_links.insert((metadata.dev(), metadata.ino())) {
                continue;
            }
        }
        file_count = file_count.saturating_add(1);
        bytes = bytes.saturating_add(allocated_size(&metadata));
    }
    partial |= placeholder_directory_skipped.get();

    if partial {
        base(
            SpaceInsightStatus::Partial,
            Some(bytes),
            file_count,
            Some("Some entries were unavailable or a measurement limit was reached.".into()),
        )
    } else {
        base(SpaceInsightStatus::Measured, Some(bytes), file_count, None)
    }
}

#[cfg(unix)]
fn allocated_size(metadata: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    metadata.blocks().saturating_mul(512)
}

#[cfg(not(unix))]
fn allocated_size(metadata: &std::fs::Metadata) -> u64 {
    metadata.len()
}

#[cfg(unix)]
fn size_basis() -> SpaceInsightSizeBasis {
    SpaceInsightSizeBasis::Allocated
}

#[cfg(not(unix))]
fn size_basis() -> SpaceInsightSizeBasis {
    SpaceInsightSizeBasis::Logical
}

fn catalog() -> Option<Vec<Location>> {
    #[cfg(target_os = "macos")]
    {
        let home = absolute_env_path("HOME")?;
        Some(vec![
            location(
                "user-caches",
                "User application caches",
                "~/Library/Caches",
                home.join("Library/Caches"),
            ),
            location(
                "xcode-derived-data",
                "Xcode Derived Data",
                "~/Library/Developer/Xcode/DerivedData",
                home.join("Library/Developer/Xcode/DerivedData"),
            ),
            location(
                "xcode-archives",
                "Xcode Archives",
                "~/Library/Developer/Xcode/Archives",
                home.join("Library/Developer/Xcode/Archives"),
            ),
            location(
                "xcode-device-support",
                "Xcode device support files",
                "~/Library/Developer/Xcode/iOS DeviceSupport",
                home.join("Library/Developer/Xcode/iOS DeviceSupport"),
            ),
            location(
                "xcode-documentation-cache",
                "Xcode documentation cache",
                "~/Library/Developer/Xcode/DocumentationCache",
                home.join("Library/Developer/Xcode/DocumentationCache"),
            ),
            location(
                "simulator-devices",
                "iOS Simulator devices",
                "~/Library/Developer/CoreSimulator/Devices",
                home.join("Library/Developer/CoreSimulator/Devices"),
            ),
            location(
                "simulator-caches",
                "iOS Simulator caches",
                "~/Library/Developer/CoreSimulator/Caches",
                home.join("Library/Developer/CoreSimulator/Caches"),
            ),
            location(
                "crash-reports",
                "Crash reports",
                "~/Library/Logs/DiagnosticReports",
                home.join("Library/Logs/DiagnosticReports"),
            ),
            location(
                "ios-backups",
                "iPhone and iPad backups",
                "~/Library/Application Support/MobileSync/Backup",
                home.join("Library/Application Support/MobileSync/Backup"),
            ),
        ])
    }
    #[cfg(target_os = "windows")]
    {
        let local = absolute_env_path("LOCALAPPDATA")?;
        Some(vec![
            location(
                "user-temp",
                "User temporary files",
                "%LOCALAPPDATA%\\Temp",
                local.join("Temp"),
            ),
            location(
                "crash-dumps",
                "Crash dumps",
                "%LOCALAPPDATA%\\CrashDumps",
                local.join("CrashDumps"),
            ),
            location(
                "directx-shader-cache",
                "DirectX shader cache",
                "%LOCALAPPDATA%\\D3DSCache",
                local.join("D3DSCache"),
            ),
            location(
                "windows-error-reports",
                "Windows error reports",
                "%LOCALAPPDATA%\\Microsoft\\Windows\\WER",
                local.join("Microsoft/Windows/WER"),
            ),
        ])
    }
    #[cfg(target_os = "linux")]
    {
        let home = absolute_env_path("HOME")?;
        let (cache, cache_display) = xdg_cache_path(&home, std::env::var_os("XDG_CACHE_HOME"));
        Some(vec![
            location(
                "user-caches",
                "User application caches",
                cache_display,
                cache,
            ),
            location(
                "legacy-thumbnail-cache",
                "Legacy thumbnail cache",
                "~/.thumbnails",
                home.join(".thumbnails"),
            ),
            location(
                "user-data",
                "Local application data",
                "~/.local/share",
                home.join(".local/share"),
            ),
        ])
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        None
    }
}

fn absolute_env_path(name: &str) -> Option<PathBuf> {
    absolute_path(PathBuf::from(std::env::var_os(name)?))
}

fn absolute_path(path: PathBuf) -> Option<PathBuf> {
    path.is_absolute().then_some(path)
}

#[cfg(target_os = "linux")]
fn xdg_cache_path(
    home: &std::path::Path,
    configured: Option<std::ffi::OsString>,
) -> (PathBuf, &'static str) {
    configured
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| (path, "XDG_CACHE_HOME"))
        .unwrap_or_else(|| (home.join(".cache"), "~/.cache"))
}

fn location(
    id: &'static str,
    label: &'static str,
    display_path: &'static str,
    path: PathBuf,
) -> Location {
    Location {
        id,
        label,
        display_path,
        path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn measures_allocated_bytes_and_counts_hard_links_once() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        std::fs::write(&first, vec![1u8; 1000]).unwrap();
        std::fs::hard_link(&first, &second).unwrap();
        let item = measure_location(
            location("test", "Test", "~/test", dir.path().to_path_buf()),
            Instant::now() + Duration::from_secs(1),
            100,
        );
        assert_eq!(item.status, SpaceInsightStatus::Measured);
        assert_eq!(item.file_count, 1);
        assert!(item.bytes.unwrap() > 0);
    }

    #[test]
    fn refuses_a_symlink_as_the_catalog_root() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        let link = dir.path().join("link");
        std::fs::create_dir(&target).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&target, &link).unwrap();
        let item = measure_location(
            location("test", "Test", "~/test", link),
            Instant::now() + Duration::from_secs(1),
            100,
        );
        assert_eq!(item.status, SpaceInsightStatus::Unavailable);
        assert!(item.bytes.is_none());
    }

    #[test]
    fn reports_partial_when_entry_budget_is_exceeded() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..3 {
            std::fs::write(dir.path().join(format!("{i}.txt")), "x").unwrap();
        }
        let item = measure_location(
            location("test", "Test", "~/test", dir.path().to_path_buf()),
            Instant::now() + Duration::from_secs(1),
            1,
        );
        assert_eq!(item.status, SpaceInsightStatus::Partial);
    }

    #[test]
    fn reports_partial_when_depth_budget_truncates_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let mut nested = dir.path().to_path_buf();
        for depth in 1..=MAX_DEPTH + 1 {
            nested.push(format!("level-{depth}"));
            std::fs::create_dir(&nested).unwrap();
        }
        std::fs::write(nested.join("file.txt"), "x").unwrap();

        let item = measure_location(
            location("test", "Test", "~/test", dir.path().to_path_buf()),
            Instant::now() + Duration::from_secs(2),
            usize::MAX,
        );
        assert_eq!(item.status, SpaceInsightStatus::Partial);
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_symlinked_directories_inside_a_location() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        let root = dir.path().join("root");
        std::fs::create_dir(&target).unwrap();
        std::fs::create_dir(&root).unwrap();
        std::fs::write(target.join("outside.txt"), vec![1u8; 1000]).unwrap();
        std::os::unix::fs::symlink(&target, root.join("linked")).unwrap();
        std::fs::write(root.join("inside.txt"), vec![1u8; 1000]).unwrap();

        let item = measure_location(
            location("test", "Test", "~/test", root),
            Instant::now() + Duration::from_secs(1),
            100,
        );
        assert_eq!(item.status, SpaceInsightStatus::Measured);
        assert_eq!(item.file_count, 1);
    }

    #[test]
    fn catalog_contains_additional_known_locations_for_the_current_os() {
        let Some(locations) = catalog() else {
            return;
        };
        let ids = locations
            .iter()
            .map(|location| location.id)
            .collect::<Vec<_>>();
        #[cfg(target_os = "macos")]
        for id in [
            "xcode-device-support",
            "xcode-documentation-cache",
            "simulator-caches",
        ] {
            assert!(ids.contains(&id), "missing location {id}");
        }
        #[cfg(target_os = "windows")]
        for id in ["directx-shader-cache", "windows-error-reports"] {
            assert!(ids.contains(&id), "missing location {id}");
        }
        #[cfg(target_os = "linux")]
        assert!(ids.contains(&"legacy-thumbnail-cache"));
    }

    #[test]
    fn relative_paths_are_not_accepted_as_catalog_roots() {
        assert!(absolute_path(PathBuf::from("relative/path")).is_none());
        let absolute = std::env::current_dir().unwrap().join("absolute");
        assert_eq!(absolute_path(absolute.clone()), Some(absolute));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn relative_xdg_cache_path_uses_the_home_cache_directory() {
        let home = PathBuf::from("/home/test-user");
        assert_eq!(
            xdg_cache_path(&home, Some("relative/cache".into())),
            (home.join(".cache"), "~/.cache")
        );
        assert_eq!(
            xdg_cache_path(&home, Some("/custom/cache".into())),
            (PathBuf::from("/custom/cache"), "XDG_CACHE_HOME")
        );
    }
}
