# Errors

Every failed command rejects with:

```ts
interface AppError {
  code: ErrorCode;        // stable, e.g. "E_FILE_IN_USE"
  message: string;        // safe to show; never contains absolute paths or secrets
  retryable: boolean;     // the UI may offer "Try again"
  details?: unknown;      // structured extras (e.g. { changedItems: 34 }); for logic and debugging, not display
}
```

The same object appears inside events (`OpCompleted.error`, `TransferStateChanged.error`, …) and per-file results (`OperationItem.error`).

`retryable` means trying again can succeed without changing the request, though the user may first need to fix something obvious (close the app using the file, reconnect the drive, allow the folder in OS settings). The UI should still word the message for the situation.

| Code | Retryable | Meaning | Typical UI |
|---|---|---|---|
| `E_PERMISSION_DENIED` | ✅ | The OS refused access (macOS Files & Folders, Windows Controlled Folder Access, ACLs) | Banner with "Open System Settings / Windows Security" + Try again |
| `E_PATH_NOT_FOUND` | ❌ | File or folder no longer exists | Rescan suggestion |
| `E_PATH_NOT_ALLOWED` | ❌ | Path is outside folders the user granted | Shouldn't reach users; report as a bug |
| `E_FILE_IN_USE` | ✅ | Another app has the file open (usually per-file, gives `partial`) | "Close Photos and Retry 2 files" |
| `E_DEST_UNAVAILABLE` | ✅ | Destination drive disconnected or read-only | "Reconnect the drive and try again" |
| `E_CONFLICT` | ❌ | Destination exists and the policy forbids continuing | Ask for keep both / replace / skip |
| `E_UNDO_UNAVAILABLE` | ❌ | Files changed since the operation, so undo isn't safe | Show `details` / reason; no undo button |
| `E_PLAN_STALE` | ❌ | Files changed after the preview | "Preview again" |
| `E_CANCELLED` | ✅ | User cancelled | Neutral "Cancelled" state |
| `E_DISK_FULL` | ✅ | Not enough space | Show needed space if in `details.neededBytes` |
| `E_DISCOVERY_BLOCKED` | ✅ | Firewall / network blocks discovery | Firewall banner + Try again; offer manual add |
| `E_NOT_PAIRED` | ❌ | Device isn't trusted | Send user to pairing |
| `E_PAIRING_FAILED` | ✅ | Pairing couldn't complete (unreachable, expired, error) | "Try pairing again" |
| `E_PEER_DISCONNECTED` | ✅ | Connection lost mid-way | "Retry from start" |
| `E_TRANSFER_DECLINED` | ❌ | Receiver declined | Neutral message |
| `E_INTEGRITY_FAILED` | ✅ | Hash mismatch after arrival; the bad file was removed | "Retry" |
| `E_PROTOCOL_MISMATCH` | ❌ | Other device runs an incompatible FilePorter version | "Update FilePorter on both computers" |
| `E_NOT_FOUND` | ❌ | Unknown or expired ID (scan, plan, operation, device, transfer) | Refresh the screen |
| `E_INVALID_INPUT` | ❌ | Request failed validation; `details.field` may name the field | Inline validation message |
| `E_INTERNAL` | ❌ | Unexpected failure; details are in the log | Generic error + "Copy diagnostics" (later) |

Source of truth: `ErrorCode` and `ErrorCode::retryable()` in `crates/fp-core/src/error.rs`. The fixture test checks that every error fixture's `retryable` matches.
