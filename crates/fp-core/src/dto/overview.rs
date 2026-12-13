//! The Overview screen in one call (`overview_summary`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::files::ScanSummary;
use super::organize::{CategorySummary, OperationSummary};
use super::transfer::TransferSummary;

/// `overview_summary` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OverviewSummary {
    /// Same as `scans_latest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub latest_scan: Option<ScanSummary>,
    /// Category totals of `latestScan` (empty without one), in the same
    /// order as `categories_summary`.
    pub categories: Vec<CategorySummary>,
    /// Duplicate totals of `latestScan`, once a duplicate check finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub duplicates: Option<DuplicateTotals>,
    pub devices: DeviceCounts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_transfer: Option<TransferSummary>,
    /// The 5 newest History rows.
    pub recent_history: Vec<OperationSummary>,
    /// Free space per granted folder, oldest grant first.
    pub folders: Vec<FolderSpace>,
    pub lifetime: LifetimeTotals,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DuplicateTotals {
    pub group_count: u32,
    pub file_count: u32,
    #[ts(type = "number")]
    pub recoverable_bytes: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DeviceCounts {
    /// Paired computers.
    pub paired: u32,
    /// Paired computers reachable now (0 while sharing is off).
    pub online: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FolderSpace {
    pub folder_id: String,
    pub display_name: String,
    /// `false` if the folder (or its drive) isn't there now.
    pub available: bool,
    /// Bytes free for this user on the folder's volume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub free_bytes: Option<u64>,
    /// Size of the folder's volume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub total_bytes: Option<u64>,
}

/// What FilePorter has done so far, from History. Undone changes don't
/// count; pruned operations keep counting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LifetimeTotals {
    /// Bytes of files sent to the Trash (duplicates removed, files replaced).
    #[ts(type = "number")]
    pub bytes_freed: u64,
    /// Duplicate copies removed (to the Trash or the review folder).
    pub duplicates_removed: u32,
    /// Files moved, renamed or copied by Organise and rules.
    pub files_organised: u32,
}
