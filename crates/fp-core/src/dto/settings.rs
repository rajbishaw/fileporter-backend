use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::files::FileKind;
use super::organize::ConflictPolicy;

/// Extension overrides per category, e.g. `{ "code": ["log"] }`. Extensions
/// are lowercase without the dot; one extension belongs to one kind.
pub type CategoryExtensions = BTreeMap<FileKind, Vec<String>>;

fn yes() -> bool {
    true
}

/// How paths are displayed in tables (open decision from the plan; the UI
/// renders it, the backend only stores it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum PathDisplayMode {
    Friendly,
    Short,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DuplicateAction {
    Trash,
    MoveToReview,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Settings {
    pub path_display_mode: PathDisplayMode,
    pub default_conflict_policy: ConflictPolicy,
    pub default_duplicate_action: DuplicateAction,
    /// Name other computers see during discovery.
    pub device_name: String,
    /// Whether this computer advertises itself on the local network.
    pub discoverable: bool,
    /// Keep the computer from idle-sleeping while a transfer runs.
    #[serde(default = "yes")]
    pub keep_awake_during_transfers: bool,
    /// Upload limit for sending, in kilobits per second (1000 bits). 0 = no limit.
    #[serde(default)]
    pub bandwidth_limit_kbps: u32,
    /// Granted folder that received files go to by default; absent = Downloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default_receive_folder_id: Option<String>,
    /// Watch granted folders for changes (`folder://changed`, stale scans,
    /// `onChange` rules).
    #[serde(default = "yes")]
    pub watch_folders: bool,
    /// Remove the file-by-file journal of finished operations older than
    /// this many days, at startup. 0 keeps History forever (default).
    #[serde(default)]
    pub history_retention_days: u32,
    /// Extensions moved into another category by the next scan. Empty: the
    /// built-in table.
    #[serde(default)]
    pub category_extensions: CategoryExtensions,
    /// Files the duplicate finder leaves out. Omitted when empty.
    #[serde(default, skip_serializing_if = "DuplicateExclusions::is_empty")]
    #[ts(as = "Option<DuplicateExclusions>", optional)]
    pub duplicate_exclusions: DuplicateExclusions,
}

/// Files that never appear in duplicate groups.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DuplicateExclusions {
    /// Folders relative to a scanned folder (`"code/old"`, matched in every
    /// granted folder) or absolute paths inside a granted folder.
    #[serde(default)]
    pub folders: Vec<String>,
    /// File name patterns, case-insensitive, `*` and `?` wildcards
    /// (`"*.tf"`, `"LICENSE"`).
    #[serde(default)]
    pub patterns: Vec<String>,
}

impl DuplicateExclusions {
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.patterns.is_empty()
    }
}

impl Settings {
    pub fn defaults(device_name: impl Into<String>) -> Self {
        Self {
            path_display_mode: PathDisplayMode::Friendly,
            default_conflict_policy: ConflictPolicy::KeepBoth,
            default_duplicate_action: DuplicateAction::Trash,
            device_name: device_name.into(),
            discoverable: true,
            duplicate_exclusions: DuplicateExclusions::default(),
            watch_folders: true,
            history_retention_days: 0,
            category_extensions: CategoryExtensions::new(),
            keep_awake_during_transfers: true,
            bandwidth_limit_kbps: 0,
            default_receive_folder_id: None,
        }
    }

    pub fn apply(&mut self, patch: SettingsPatch) {
        if let Some(v) = patch.path_display_mode {
            self.path_display_mode = v;
        }
        if let Some(v) = patch.default_conflict_policy {
            self.default_conflict_policy = v;
        }
        if let Some(v) = patch.default_duplicate_action {
            self.default_duplicate_action = v;
        }
        if let Some(v) = patch.device_name {
            self.device_name = v;
        }
        if let Some(v) = patch.discoverable {
            self.discoverable = v;
        }
        if let Some(v) = patch.duplicate_exclusions {
            self.duplicate_exclusions = v;
        }
        if let Some(v) = patch.watch_folders {
            self.watch_folders = v;
        }
        if let Some(v) = patch.history_retention_days {
            self.history_retention_days = v;
        }
        if let Some(v) = patch.category_extensions {
            self.category_extensions = v;
        }
        if let Some(v) = patch.keep_awake_during_transfers {
            self.keep_awake_during_transfers = v;
        }
        if let Some(v) = patch.bandwidth_limit_kbps {
            self.bandwidth_limit_kbps = v;
        }
        if let Some(v) = patch.default_receive_folder_id {
            self.default_receive_folder_id = (!v.is_empty()).then_some(v);
        }
    }
}

/// `settings_set` request: only the fields present are changed. Returns the
/// full updated [`Settings`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub path_display_mode: Option<PathDisplayMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default_conflict_policy: Option<ConflictPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default_duplicate_action: Option<DuplicateAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub device_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub discoverable: Option<bool>,
    /// Replaces the whole exclusion list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub duplicate_exclusions: Option<DuplicateExclusions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub watch_folders: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub history_retention_days: Option<u32>,
    /// Replaces the whole override table (send `{}` to go back to the
    /// built-in categories).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub category_extensions: Option<CategoryExtensions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub keep_awake_during_transfers: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub bandwidth_limit_kbps: Option<u32>,
    /// A granted folder ID, or "" to go back to Downloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default_receive_folder_id: Option<String>,
}
