use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::common::{PageRequest, Timestamp};
use super::organize::ConflictPolicy;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TransferDirection {
    Sent,
    Received,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TransferState {
    Queued,
    Connecting,
    AwaitingApproval,
    Transferring,
    Verifying,
    Completed,
    Failed,
    Cancelled,
    Declined,
    /// The connection dropped; partial data is kept and the transfer can be
    /// resumed (automatically for a while, or with `transfer_resume`).
    Interrupted,
    /// Reconnecting and agreeing where to continue.
    Resuming,
}

/// Why a transfer was interrupted (`TransferState::Interrupted`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum InterruptReason {
    /// Nothing heard from the other computer for 20 seconds.
    ConnectionLost,
    /// This computer's network went away (Wi-Fi off, cable out).
    NetworkLost,
    /// The other computer closed the connection (FilePorter quit or the
    /// computer shut down).
    PeerQuit,
    /// This computer was asleep.
    Slept,
    /// FilePorter on this computer was closed mid-transfer.
    AppClosed,
}

/// `transfer_pick_items` response: the backend opens the native picker and
/// returns a selection token plus a summary. The UI passes the token to
/// `transfer_send`; it never sends paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PickedItems {
    /// Absent if the user closed the picker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub selection_id: Option<String>,
    pub items: Vec<TransferItemSummary>,
    #[ts(type = "number")]
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum PickMode {
    Files,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PickItemsRequest {
    pub mode: PickMode,
}

/// A top-level item in a transfer (a file, or a folder with its file count).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TransferItemSummary {
    pub name: String,
    pub is_folder: bool,
    /// Number of files inside (1 for a file).
    pub file_count: u32,
    #[ts(type = "number")]
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SendRequest {
    pub device_id: String,
    pub selection_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TransferStarted {
    pub transfer_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TransferRef {
    pub transfer_id: String,
}

/// `transfer_accept` request (receiver side).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AcceptTransferRequest {
    pub transfer_id: String,
    /// Granted folder to save into; default is the user's Downloads folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub dest_folder_id: Option<String>,
}

/// `transfer_resolve_conflict` request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ResolveConflictRequest {
    pub transfer_id: String,
    pub item_id: String,
    pub choice: ConflictPolicy,
    /// Use the same choice for every later conflict in this transfer.
    #[serde(default)]
    pub apply_to_all: bool,
}

/// One row in Transfers & Inbox history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TransferSummary {
    pub transfer_id: String,
    pub direction: TransferDirection,
    pub device_id: String,
    pub device_name: String,
    /// Human summary, e.g. "Design assets (folder, 48 files)".
    pub title: String,
    pub file_count: u32,
    #[ts(type = "number")]
    pub total_bytes: u64,
    pub state: TransferState,
    /// Every file's BLAKE3 hash matched after arrival.
    pub verified: bool,
    pub started_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub finished_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<crate::AppError>,
    /// Set while `state` is `interrupted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<InterruptReason>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TransfersListRequest {
    #[serde(flatten)]
    pub page: PageRequest,
}
