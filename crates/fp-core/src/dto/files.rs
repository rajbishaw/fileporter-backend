use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::common::{PageRequest, SortDirection, Timestamp};

/// Category derived from extension / metadata. Matches the prototype's
/// category cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FileKind {
    Document,
    Image,
    Video,
    Audio,
    Archive,
    Code,
    Other,
}

/// `files_scan` request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ScanRequest {
    pub folder_id: String,
    #[serde(default)]
    pub include_hidden: bool,
}

/// `files_scan` response. Progress arrives on `scan://progress`, the result
/// on `scan://completed` (or `op://completed` with a failed/cancelled status).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ScanStarted {
    pub scan_id: String,
    pub operation_id: String,
}

/// One scanned file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileItem {
    pub id: String,
    pub name: String,
    /// Absolute path for display only; never send it back to the backend.
    pub path: String,
    /// Folder segments relative to the scanned folder, for friendly display,
    /// e.g. `["Work", "2026"]`.
    pub location: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub extension: Option<String>,
    #[ts(type = "number")]
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub created_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub modified_at: Option<Timestamp>,
    pub file_kind: FileKind,
    /// Cloud placeholder (iCloud / OneDrive) not downloaded locally. Such
    /// files are never read or hashed.
    #[serde(default)]
    pub is_placeholder: bool,
    #[serde(default)]
    pub is_symlink: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FileSortKey {
    Name,
    Kind,
    Size,
    Modified,
    Location,
}

/// `files_list` request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileListRequest {
    pub scan_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kind: Option<FileKind>,
    /// Case-insensitive substring match on the file name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sort: Option<FileSortKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub direction: Option<SortDirection>,
    #[serde(flatten)]
    pub page: PageRequest,
}

/// `files_get_metadata` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileDetail {
    pub file: FileItem,
    #[serde(default)]
    pub is_hidden: bool,
    #[serde(default)]
    pub is_read_only: bool,
    /// BLAKE3 content hash (hex), present once computed by duplicate detection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub content_hash: Option<String>,
}

/// Summary of the most recent completed scan (used by Overview).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ScanSummary {
    pub scan_id: String,
    pub folder_id: String,
    pub folder_name: String,
    pub files_scanned: u32,
    pub folders_scanned: u32,
    #[ts(type = "number")]
    pub total_bytes: u64,
    pub finished_at: Timestamp,
}
