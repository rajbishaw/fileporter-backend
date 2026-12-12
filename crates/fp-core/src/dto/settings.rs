use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::organize::ConflictPolicy;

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
}

impl Settings {
    pub fn defaults(device_name: impl Into<String>) -> Self {
        Self {
            path_display_mode: PathDisplayMode::Friendly,
            default_conflict_policy: ConflictPolicy::KeepBoth,
            default_duplicate_action: DuplicateAction::Trash,
            device_name: device_name.into(),
            discoverable: true,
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
}
