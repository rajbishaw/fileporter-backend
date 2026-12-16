use std::path::Path;
use std::sync::Arc;

use fp_core::dto::Settings;
use fp_store::Store;
use tracing_appender::non_blocking::WorkerGuard;

use crate::jobs::JobRegistry;
use crate::platform;

pub const DB_FILE: &str = "fileporter.db";

/// Shared state handed to every command via `tauri::State<AppState>`.
pub struct AppState {
    pub store: Arc<Store>,
    pub jobs: Arc<JobRegistry>,
    /// Folder watching and triggered rules (started by the app's setup).
    pub watch: Arc<crate::services::watch::WatchService>,
    /// Defaults for settings never saved (device name comes from the OS).
    pub default_settings: Settings,
    /// Sharing (devices, pairing, transfers). `None` if it failed to start,
    /// or in tests that don't need it.
    pub node: Option<fp_net::Node>,
    /// Where Replace sends existing files: the OS Trash, or a folder set by
    /// `FILEPORTER_TRASH_DIR` (tests, manual QA).
    pub trash: Arc<fp_organize::apply::TrashFn<'static>>,
    /// Keeps the non-blocking log writer alive for the app's lifetime.
    _log_guard: Option<WorkerGuard>,
}

impl AppState {
    pub fn open(
        data_dir: &Path,
        log_guard: Option<WorkerGuard>,
    ) -> Result<Self, fp_store::StoreError> {
        let store = Store::open(&data_dir.join(DB_FILE))?;
        tracing::info!(schema = store.schema_version()?, "database ready");
        let interrupted = store.scans_reconcile_interrupted()?;
        if interrupted > 0 {
            tracing::warn!(
                interrupted,
                "marked scans interrupted by a previous exit as failed"
            );
        }
        let stale_scans = store.scans_mark_stale_after_restart()?;
        if stale_scans > 0 {
            tracing::info!(
                stale_scans,
                "marked completed scans stale after filesystem watcher downtime"
            );
        }
        let interrupted = store.transfers_reconcile_interrupted()?;
        if interrupted > 0 {
            tracing::warn!(
                interrupted,
                "settled transfers interrupted by a previous exit (resumable ones stay interrupted)"
            );
        }
        let settled = fp_organize::recover::recover(&store);
        if settled > 0 {
            tracing::warn!(
                settled,
                "settled file operations interrupted by a previous exit"
            );
        }
        prune_history(&store);
        Ok(Self::with_store(Arc::new(store), log_guard))
    }

    pub fn with_store(store: Arc<Store>, log_guard: Option<WorkerGuard>) -> Self {
        let jobs = Arc::new(JobRegistry::default());
        Self {
            watch: Arc::new(crate::services::watch::WatchService::new(
                store.clone(),
                jobs.clone(),
            )),
            store,
            jobs,
            default_settings: Settings::defaults(platform::device_name()),
            node: None,
            trash: default_trash(),
            _log_guard: log_guard,
        }
    }
}

/// Settings `historyRetentionDays`: at startup, drop the journal of
/// finished operations older than that (0 keeps everything).
pub fn prune_history(store: &Store) -> u32 {
    let days = store
        .settings_get(&Settings::defaults(""))
        .map(|s| s.history_retention_days)
        .unwrap_or(0);
    if days == 0 {
        return 0;
    }
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(u64::from(days) * 86_400))
        .unwrap_or(std::time::UNIX_EPOCH);
    match store.history_prune(&fp_core::time::to_rfc3339(cutoff)) {
        Ok(n) => {
            if n > 0 {
                tracing::info!(pruned = n, days, "old History journals removed");
            }
            n
        }
        Err(e) => {
            tracing::warn!(error = %e, "History clean-up failed");
            0
        }
    }
}

fn default_trash() -> Arc<fp_organize::apply::TrashFn<'static>> {
    match std::env::var_os("FILEPORTER_TRASH_DIR") {
        Some(dir) => {
            let dir = std::path::PathBuf::from(dir);
            Arc::new(move |p: &Path| fp_fs::trash::move_to_folder(&dir, p))
        }
        None => Arc::new(fp_fs::trash::move_to_trash),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fp_core::dto::SettingsPatch;
    use fp_store::scans::ScanCounts;

    fn completed_scan(data_dir: &Path) -> (Store, String) {
        let store = Store::open(&data_dir.join(DB_FILE)).unwrap();
        let folder = store.folder_grant(data_dir, "Home").expect("grant folder");
        store
            .scan_create("scan-1", "op-1", &folder.id, false)
            .unwrap();
        store
            .scan_complete("scan-1", ScanCounts::default())
            .unwrap();
        (store, folder.id)
    }

    #[test]
    fn opening_the_app_marks_previous_scans_stale() {
        let data_dir = tempfile::tempdir().unwrap();
        let (store, folder_id) = completed_scan(data_dir.path());
        drop(store);

        let state = AppState::open(data_dir.path(), None).unwrap();
        assert!(
            state
                .store
                .scan_latest_for(&folder_id)
                .unwrap()
                .unwrap()
                .stale
        );
    }

    #[test]
    fn startup_invalidates_scans_with_watching_disabled() {
        let data_dir = tempfile::tempdir().unwrap();
        let (store, folder_id) = completed_scan(data_dir.path());
        store
            .settings_update(
                &Settings::defaults("test"),
                SettingsPatch {
                    watch_folders: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();
        drop(store);

        let state = AppState::open(data_dir.path(), None).unwrap();
        assert!(
            !state
                .store
                .settings_get(&state.default_settings)
                .unwrap()
                .watch_folders
        );
        state.watch.refresh();
        let summary = state.store.scan_latest_for(&folder_id).unwrap().unwrap();
        assert!(summary.stale);
        assert_eq!(summary.changed_since_scan, 0);
    }

    #[test]
    fn startup_invalidates_scans_before_a_watcher_is_available() {
        let data_dir = tempfile::tempdir().unwrap();
        let (store, folder_id) = completed_scan(data_dir.path());
        drop(store);

        // The watcher has no debouncer until start succeeds; refresh is a no-op
        // in the same state as when debouncer creation fails.
        let state = AppState::open(data_dir.path(), None).unwrap();
        assert!(
            state
                .store
                .settings_get(&state.default_settings)
                .unwrap()
                .watch_folders
        );
        state.watch.refresh();
        let summary = state.store.scan_latest_for(&folder_id).unwrap().unwrap();
        assert!(summary.stale);
        assert_eq!(summary.changed_since_scan, 0);
    }

    #[test]
    fn startup_fails_interrupted_scan_and_invalidates_previous_result() {
        let data_dir = tempfile::tempdir().unwrap();
        let (store, folder_id) = completed_scan(data_dir.path());
        store
            .scan_create("scan-running", "op-running", &folder_id, false)
            .unwrap();
        let scanned_root = data_dir.path().join("scanned");
        std::fs::create_dir(&scanned_root).unwrap();
        std::fs::write(scanned_root.join("partial.txt"), b"partial").unwrap();
        let mut files = Vec::new();
        fp_fs::scan(
            &scanned_root,
            &Default::default(),
            &|| false,
            &mut |file| files.push(file),
            &mut |_| {},
        )
        .unwrap();
        store.files_insert("scan-running", &files).unwrap();
        assert_eq!(store.files_count("scan-running").unwrap(), 1);
        drop(store);

        let state = AppState::open(data_dir.path(), None).unwrap();
        assert_eq!(
            state
                .store
                .scan_get("scan-running")
                .unwrap()
                .unwrap()
                .status,
            "failed"
        );
        assert_eq!(state.store.files_count("scan-running").unwrap(), 0);
        assert!(state.store.scan_running_for(&folder_id).unwrap().is_none());
        let summary = state.store.scan_latest_for(&folder_id).unwrap().unwrap();
        assert_eq!(summary.scan_id, "scan-1");
        assert!(summary.stale);
        assert_eq!(summary.changed_since_scan, 0);
    }
}
