use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::app::Os;
use super::common::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DeviceState {
    /// Paired and currently reachable.
    Trusted,
    /// Discovered but not paired. Cannot send/receive until paired.
    New,
    /// Pairing in progress.
    Pairing,
    /// Paired but not seen recently.
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Device {
    /// Stable device ID (derived from the device certificate fingerprint).
    pub device_id: String,
    pub name: String,
    pub os: Os,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub os_version: Option<String>,
    pub state: DeviceState,
    /// Last known network address, e.g. "192.168.1.24".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_seen_at: Option<Timestamp>,
    /// Short fingerprint for the device details panel, e.g. "3F9A 1C2B 77E0 4D11".
    pub fingerprint: String,
}

/// `devices_add_manual` request (fallback when discovery is blocked).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ManualDeviceRequest {
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DeviceRef {
    pub device_id: String,
}

/// `pair_request` response: show `code` and ask the user to compare it with
/// the other screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PairingStarted {
    pub pairing_id: String,
    pub device_id: String,
    /// Six digits, e.g. "482913". Display as "482 913".
    pub code: String,
    pub expires_at: Timestamp,
}

/// `pair_respond` request: the local user's verdict on the code comparison.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PairRespondRequest {
    pub pairing_id: String,
    pub accept: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PairingRef {
    pub pairing_id: String,
}

/// `device_self` response: this computer's own identity and addresses, so
/// the user can type them into "Add by IP" on the other computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DeviceSelf {
    pub device_id: String,
    pub name: String,
    /// Local IP addresses, best first (private IPv4 first), e.g. "192.168.1.24".
    pub addresses: Vec<String>,
    /// Port FilePorter listens on.
    pub port: u16,
}
