//! Event names and payloads emitted from backend to UI.
//!
//! Every payload carries the `operationId` / `transferId` / `pairingId` of the
//! job it belongs to so the UI can route it to the right task. Progress events
//! are throttled to at most ~10 per second per job.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::dto::{
    Device, OperationStatus, ScanSummary, Timestamp, TransferItemSummary, TransferState,
};
use crate::AppError;

/// Where backend code sends events. The app implements it over the Tauri
/// window; tests record events in memory. Lives here so every crate can emit
/// without depending on Tauri.
pub trait EventSink: Send + Sync {
    fn emit_json(&self, event: &str, payload: serde_json::Value);
}

/// Serialise and emit one event.
pub fn emit<T: Serialize>(sink: &dyn EventSink, event: &str, payload: &T) {
    if let Ok(v) = serde_json::to_value(payload) {
        sink.emit_json(event, v);
    }
}

/// Collects events in memory, for tests in any crate.
#[derive(Default)]
pub struct Recorder(pub std::sync::Mutex<Vec<(String, serde_json::Value)>>);

impl EventSink for Recorder {
    fn emit_json(&self, event: &str, payload: serde_json::Value) {
        self.0.lock().unwrap().push((event.to_string(), payload));
    }
}

impl Recorder {
    pub fn names(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|(n, _)| n.clone())
            .collect()
    }
    /// The latest event of this name.
    pub fn last(&self, name: &str) -> Option<serde_json::Value> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    }
    /// Every event of this name, oldest first.
    pub fn all(&self, name: &str) -> Vec<serde_json::Value> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .collect()
    }
}

pub const SCAN_PROGRESS: &str = "scan://progress";
pub const SCAN_COMPLETED: &str = "scan://completed";
pub const OP_PROGRESS: &str = "op://progress";
pub const OP_COMPLETED: &str = "op://completed";
pub const DEVICE_FOUND: &str = "device://found";
pub const DEVICE_UPDATED: &str = "device://updated";
pub const DEVICE_LOST: &str = "device://lost";
pub const PAIR_INCOMING: &str = "pair://incoming";
pub const PAIR_RESULT: &str = "pair://result";
pub const TRANSFER_INCOMING: &str = "transfer://incoming";
pub const TRANSFER_STATE: &str = "transfer://state";
pub const TRANSFER_PROGRESS: &str = "transfer://progress";
pub const TRANSFER_CONFLICT: &str = "transfer://conflict";

/// Every event name, for docs/tests.
pub const ALL: &[&str] = &[
    SCAN_PROGRESS,
    SCAN_COMPLETED,
    OP_PROGRESS,
    OP_COMPLETED,
    DEVICE_FOUND,
    DEVICE_UPDATED,
    DEVICE_LOST,
    PAIR_INCOMING,
    PAIR_RESULT,
    TRANSFER_INCOMING,
    TRANSFER_STATE,
    TRANSFER_PROGRESS,
    TRANSFER_CONFLICT,
];

/// `scan://progress`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ScanProgress {
    pub operation_id: String,
    pub scan_id: String,
    pub files_scanned: u32,
    pub folders_scanned: u32,
    /// Unknown while walking; the UI shows an indeterminate bar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub total: Option<u32>,
}

/// `scan://completed`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ScanCompleted {
    pub operation_id: String,
    pub summary: ScanSummary,
    pub elapsed_ms: u32,
    /// Entries that couldn't be read (permission denied etc.), skipped.
    pub skipped_entries: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum OpPhase {
    Scanning,
    Hashing,
    Planning,
    Copying,
    Moving,
    Renaming,
    Trashing,
    Verifying,
    Undoing,
}

/// `op://progress`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpProgress {
    pub operation_id: String,
    pub phase: OpPhase,
    pub completed: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub total: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    #[ts(type = "number")]
    pub bytes_done: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    #[ts(type = "number")]
    pub bytes_total: Option<u64>,
}

/// `op://completed` — final event for any operation started with an
/// `operationId` (scans, duplicate detection, apply, undo).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpCompleted {
    pub operation_id: String,
    pub status: OperationStatus,
    pub succeeded: u32,
    pub failed: u32,
    pub skipped: u32,
    /// User-facing one-liner.
    pub detail: String,
    /// Present when `status` is `failed` (or `partial`, for the first failure).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<AppError>,
}

/// `device://found`, `device://updated`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DeviceEvent {
    pub device: Device,
}

/// `device://lost`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DeviceLost {
    pub device_id: String,
}

/// `pair://incoming` — another computer wants to pair. Show the code and ask
/// the user to approve only if it matches the other screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PairIncoming {
    pub pairing_id: String,
    pub device: Device,
    pub code: String,
    pub expires_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum PairOutcome {
    Approved,
    Rejected,
    TimedOut,
    Failed,
}

/// `pair://result`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PairResult {
    pub pairing_id: String,
    pub device_id: String,
    pub outcome: PairOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<AppError>,
}

/// `transfer://incoming` — receiver must accept or decline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TransferIncoming {
    pub transfer_id: String,
    pub device: Device,
    pub items: Vec<TransferItemSummary>,
    pub file_count: u32,
    #[ts(type = "number")]
    pub total_bytes: u64,
    /// Default save location shown on the card (display only).
    pub default_dest: String,
}

/// `transfer://state`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TransferStateChanged {
    pub transfer_id: String,
    pub state: TransferState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<AppError>,
}

/// `transfer://progress`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TransferProgress {
    pub transfer_id: String,
    pub device_id: String,
    #[ts(type = "number")]
    pub bytes_done: u64,
    #[ts(type = "number")]
    pub total_bytes: u64,
    pub files_done: u32,
    pub file_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    #[ts(type = "number")]
    pub bytes_per_second: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub current_item: Option<String>,
}

/// `transfer://conflict` — receiver side; answer with
/// `transfer_resolve_conflict`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TransferConflict {
    pub transfer_id: String,
    pub item_id: String,
    /// Relative path inside the transfer, e.g. "Design assets/logo.svg".
    pub name: String,
    #[ts(type = "number")]
    pub incoming_size_bytes: u64,
    #[ts(type = "number")]
    pub existing_size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub existing_modified_at: Option<Timestamp>,
}
