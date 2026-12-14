use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Os {
    Macos,
    Windows,
    Linux,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// `app_update_check` response when a newer version is published.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UpdateInfo {
    /// The new version, e.g. "0.2.3".
    pub version: String,
    /// The version running now.
    pub current_version: String,
    /// Release notes, if the release has any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub notes: Option<String>,
}

/// `app_ping` response: proves the UI ↔ backend bridge works.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PingResponse {
    pub app_version: String,
    pub contract_version: String,
    pub protocol_version: u32,
    pub os: Os,
    pub os_version: String,
    /// `true` once the local database opened and migrated.
    pub db_ready: bool,
    /// Every command this backend accepts, so the UI can feature-detect
    /// instead of comparing versions. Absent from backends before 0.7.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub commands: Option<Vec<String>>,
}

/// `platform_capabilities` response. The UI must hide or explain features
/// whose flag is `false` instead of failing at runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Capabilities {
    pub os: Os,
    /// Native Trash / Recycle Bin is available.
    pub trash: bool,
    /// Items moved to Trash can be put back by `operation_undo`.
    pub trash_undo: bool,
    /// Local-network discovery (mDNS) is available.
    pub lan_discovery: bool,
    /// Background folder monitoring (P1; `false` in the first release).
    pub folder_monitoring: bool,
    /// Interrupted transfers continue from the last verified byte.
    pub resumable_transfers: bool,
    /// The computer is kept awake while a transfer runs (see the
    /// `keepAwakeDuringTransfers` setting).
    pub keep_awake: bool,
    /// Paths longer than 260 characters work (Windows long-path support).
    pub long_paths: bool,
    /// Name of the OS bin, for UI copy: "Trash" or "Recycle Bin".
    pub trash_label: String,
    /// Name of the OS file manager, for "Show in …": "Finder" or "File Explorer".
    pub file_manager_label: String,
}

/// `dev_simulate_job` request (debug builds only). Starts a fake job that
/// emits `op://progress` and `op://completed`, so the UI can wire progress,
/// cancellation and failure handling before real features land.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SimulateJobRequest {
    /// Number of steps (1–1000).
    pub steps: u32,
    /// Milliseconds per step (0–5000).
    #[serde(default = "default_step_ms")]
    pub step_ms: u32,
    /// Fail with `E_FILE_IN_USE` (status `partial`) at this step, if set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub fail_at: Option<u32>,
}

fn default_step_ms() -> u32 {
    50
}
