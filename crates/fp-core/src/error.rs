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
        if is_file_in_use(err) {
            return Self::new(ErrorCode::FileInUse, FILE_IN_USE_MESSAGE)
                .with_details(serde_json::json!({ "os": err.to_string() }));
        }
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

const FILE_IN_USE_MESSAGE: &str =
    "This file is open in another app \u{2014} close it and try again.";

/// Whether `err` means another program has the file open or locked:
/// Windows sharing (32) and lock (33) violations, `EBUSY`/`ETXTBSY` on
/// macOS and Linux. Worth a short retry, then shown as "file in use".
pub fn is_file_in_use(err: &std::io::Error) -> bool {
    let Some(code) = err.raw_os_error() else {
        return false;
    };
    if cfg!(windows) {
        // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION.
        matches!(code, 32 | 33)
    } else if cfg!(unix) {
        // EBUSY and ETXTBSY (the same numbers on macOS, Linux and the BSDs).
        matches!(code, 16 | 26)
    } else {
        false
    }
}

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

    #[cfg(windows)]
    #[test]
    fn sharing_and_lock_violations_are_file_in_use() {
        for code in [32, 33] {
            let e = AppError::from_io(&std::io::Error::from_raw_os_error(code));
            assert_eq!(e.code, ErrorCode::FileInUse);
            assert!(e.message.contains("open in another app"));
            assert!(e.retryable);
        }
        let e = AppError::from_io(&std::io::Error::from_raw_os_error(5));
        assert_eq!(e.code, ErrorCode::PermissionDenied);
    }

    #[cfg(unix)]
    #[test]
    fn busy_files_are_file_in_use() {
        for code in [16, 26] {
            let io = std::io::Error::from_raw_os_error(code);
            assert!(is_file_in_use(&io));
            let e = AppError::from_io(&io);
            assert_eq!(e.code, ErrorCode::FileInUse);
            assert!(e.message.contains("open in another app"));
            assert!(e.retryable);
        }
        // EACCES stays a permission problem.
        let e = AppError::from_io(&std::io::Error::from_raw_os_error(13));
        assert_eq!(e.code, ErrorCode::PermissionDenied);
        assert!(!is_file_in_use(&std::io::Error::other("x")));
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
