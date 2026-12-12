use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::common::Timestamp;

/// A folder the user granted access to through the native picker. All file
/// access is confined to granted folders.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GrantedFolder {
    pub id: String,
    /// Friendly label, e.g. "Downloads".
    pub display_name: String,
    /// Absolute path, for display according to the path display mode.
    pub path: String,
    pub granted_at: Timestamp,
    /// `false` if the folder is currently missing (e.g. drive unplugged).
    pub available: bool,
}

/// `folders_grant` request. The backend opens the native folder picker; the
/// UI never sends a path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GrantFolderRequest {
    /// Purpose shown in the picker title, e.g. "Choose a folder to scan".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
}

/// `folders_grant` response. `folder` is absent if the user closed the picker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GrantFolderResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub folder: Option<GrantedFolder>,
}
