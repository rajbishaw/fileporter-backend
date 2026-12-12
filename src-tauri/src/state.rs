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
    pub jobs: JobRegistry,
    /// Defaults for settings never saved (device name comes from the OS).
    pub default_settings: Settings,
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
        Ok(Self::with_store(Arc::new(store), log_guard))
    }

    pub fn with_store(store: Arc<Store>, log_guard: Option<WorkerGuard>) -> Self {
        Self {
            store,
            jobs: JobRegistry::default(),
            default_settings: Settings::defaults(platform::device_name()),
            _log_guard: log_guard,
        }
    }
}
