//! The one error shape every command returns: `{ code, message, retryable, details? }`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Stable error codes. The string form (e.g. `E_PERMISSION_DENIED`) is part of
/// the contract; never rename a variant's serialized name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum ErrorCode {
    #[serde(rename = "E_PERMISSION_DENIED")]
    PermissionDenied,
    #[serde(rename = "E_PATH_NOT_FOUND")]
    PathNotFound,
    #[serde(rename = "E_PATH_NOT_ALLOWED")]
    PathNotAllowed,
    #[serde(rename = "E_FILE_IN_USE")]
    FileInUse,
    #[serde(rename = "E_DEST_UNAVAILABLE")]
    DestUnavailable,
    #[serde(rename = "E_CONFLICT")]
    Conflict,
    #[serde(rename = "E_UNDO_UNAVAILABLE")]
    UndoUnavailable,
    #[serde(rename = "E_PLAN_STALE")]
    PlanStale,
    #[serde(rename = "E_CANCELLED")]
    Cancelled,
    #[serde(rename = "E_DISK_FULL")]
    DiskFull,
    #[serde(rename = "E_DISCOVERY_BLOCKED")]
    DiscoveryBlocked,
    #[serde(rename = "E_NOT_PAIRED")]
    NotPaired,
    #[serde(rename = "E_PAIRING_FAILED")]
    PairingFailed,
    #[serde(rename = "E_PEER_DISCONNECTED")]
    PeerDisconnected,
    #[serde(rename = "E_TRANSFER_DECLINED")]
    TransferDeclined,
    #[serde(rename = "E_INTEGRITY_FAILED")]
    IntegrityFailed,
    #[serde(rename = "E_PROTOCOL_MISMATCH")]
    ProtocolMismatch,
    #[serde(rename = "E_NOT_FOUND")]
    NotFound,
    #[serde(rename = "E_INVALID_INPUT")]
    InvalidInput,
    #[serde(rename = "E_INTERNAL")]
    Internal,
}

impl ErrorCode {
    pub const ALL: &'static [ErrorCode] = &[
        ErrorCode::PermissionDenied,
        ErrorCode::PathNotFound,
        ErrorCode::PathNotAllowed,
        ErrorCode::FileInUse,
        ErrorCode::DestUnavailable,
        ErrorCode::Conflict,
        ErrorCode::UndoUnavailable,
        ErrorCode::PlanStale,
        ErrorCode::Cancelled,
        ErrorCode::DiskFull,
        ErrorCode::DiscoveryBlocked,
        ErrorCode::NotPaired,
        ErrorCode::PairingFailed,
        ErrorCode::PeerDisconnected,
        ErrorCode::TransferDeclined,
        ErrorCode::IntegrityFailed,
        ErrorCode::ProtocolMismatch,
        ErrorCode::NotFound,
        ErrorCode::InvalidInput,
        ErrorCode::Internal,
    ];

    /// Whether the UI may offer "Try again" without the user changing anything
    /// other than the obvious (closing an app, reconnecting a drive, fixing a
    /// permission). Documented in `docs/contracts/errors.md`.
    pub fn retryable(self) -> bool {
        use ErrorCode::*;
        matches!(
            self,
            PermissionDenied
                | FileInUse
                | DestUnavailable
                | Cancelled
                | DiskFull
                | DiscoveryBlocked
                | PairingFailed
                | PeerDisconnected
                | IntegrityFailed
        )
    }

    /// The serialized code string, e.g. `"E_FILE_IN_USE"`.
    pub fn as_str(self) -> &'static str {
        use ErrorCode::*;
        match self {
            PermissionDenied => "E_PERMISSION_DENIED",
            PathNotFound => "E_PATH_NOT_FOUND",
            PathNotAllowed => "E_PATH_NOT_ALLOWED",
            FileInUse => "E_FILE_IN_USE",
            DestUnavailable => "E_DEST_UNAVAILABLE",
            Conflict => "E_CONFLICT",
            UndoUnavailable => "E_UNDO_UNAVAILABLE",
            PlanStale => "E_PLAN_STALE",
            Cancelled => "E_CANCELLED",
            DiskFull => "E_DISK_FULL",
            DiscoveryBlocked => "E_DISCOVERY_BLOCKED",
            NotPaired => "E_NOT_PAIRED",
            PairingFailed => "E_PAIRING_FAILED",
            PeerDisconnected => "E_PEER_DISCONNECTED",
            TransferDeclined => "E_TRANSFER_DECLINED",
            IntegrityFailed => "E_INTEGRITY_FAILED",
            ProtocolMismatch => "E_PROTOCOL_MISMATCH",
            NotFound => "E_NOT_FOUND",
            InvalidInput => "E_INVALID_INPUT",
            Internal => "E_INTERNAL",
        }
    }
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned by every command. `message` is safe to show to the user;
/// it must not contain absolute paths or secrets. `details` is for debugging
/// and structured extras (e.g. which item failed) and may be omitted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
#[error("{code}: {message}")]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub details: Option<serde_json::Value>,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: code.retryable(),
            details: None,
        }
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }

    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidInput, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }

    pub fn cancelled() -> Self {
        Self::new(ErrorCode::Cancelled, "The operation was cancelled.")
    }

    /// Map an `std::io::Error` to a user-safe error. The raw OS message never
    /// goes in `message`; it goes in `details.os` so it reaches logs and
    /// debug builds only.
    pub fn from_io(err: &std::io::Error) -> Self {
        use std::io::ErrorKind as K;
        let (code, message) = match err.kind() {
            K::PermissionDenied => (
                ErrorCode::PermissionDenied,
                "FilePorter doesn't have permission to access this location.",
            ),
            K::NotFound => (
                ErrorCode::PathNotFound,
                "The file or folder no longer exists.",
            ),
            K::AlreadyExists => (
                ErrorCode::Conflict,
                "An item with that name already exists.",
            ),
            K::StorageFull => (ErrorCode::DiskFull, "There isn't enough free space."),
            _ => (
                ErrorCode::Internal,
                "Something went wrong while accessing a file.",
            ),
        };
        Self::new(code, message).with_details(serde_json::json!({ "os": err.to_string() }))
    }
}

pub type AppResult<T> = Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_to_contract_shape() {
        let e = AppError::new(ErrorCode::FileInUse, "Another app is using this file.");
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "code": "E_FILE_IN_USE",
                "message": "Another app is using this file.",
                "retryable": true
            })
        );
    }

    #[test]
    fn as_str_matches_serde_for_every_code() {
        for code in ErrorCode::ALL {
            let s = serde_json::to_value(code).unwrap();
            assert_eq!(s.as_str().unwrap(), code.as_str());
        }
    }

    #[test]
    fn io_errors_never_leak_os_text_into_message() {
        let io = std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "/Users/x/secret: denied",
        );
        let e = AppError::from_io(&io);
        assert_eq!(e.code, ErrorCode::PermissionDenied);
        assert!(!e.message.contains("/Users"));
        assert!(e.retryable);
    }
}
