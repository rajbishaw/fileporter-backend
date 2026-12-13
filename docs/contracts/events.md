# Events

Listen with `listen(name, ({ payload }) => …)` from `@tauri-apps/api/event`. Payload types are in [`/bindings`](../../bindings), and examples are in `fixtures/events/`. Every payload carries the ID of the job it belongs to. Progress events arrive at most about 10 per second per job; final events (`*completed`, `transfer://state`) always arrive.

| Event | Payload | When |
|---|---|---|
| `scan://progress` | `ScanProgress { operationId, scanId, filesScanned, foldersScanned, total? }` | While scanning; `total` is usually unknown (show an indeterminate bar) |
| `scan://completed` | `ScanCompleted { operationId, summary, elapsedMs, skippedEntries }` | Scan finished successfully. On cancel/failure, `op://completed` arrives instead |
| `op://progress` | `OpProgress { operationId, phase, completed, total?, bytesDone?, bytesTotal? }` | Hashing, apply, undo, dev job |
| `op://completed` | `OpCompleted { operationId, status, succeeded, failed, skipped, detail, error? }` | Final event for every `operationId`, with status `completed`, `partial`, `cancelled` or `failed` |
| `device://found` | `DeviceEvent { device }` | A device appeared in discovery |
| `device://updated` | `DeviceEvent { device }` | State, name or address changed (e.g. paired → `trusted`) |
| `device://lost` | `DeviceLost { deviceId }` | A discovered *new* device disappeared (trusted devices become `unavailable` via `device://updated`) |
| `pair://incoming` | `PairIncoming { pairingId, device, code, expiresAt }` | Another computer wants to pair; answer with `pair_respond` |
| `pair://result` | `PairResult { pairingId, deviceId, outcome, error? }` | Pairing ended: `approved`, `rejected`, `timedOut` or `failed` |
| `transfer://incoming` | `TransferIncoming { transferId, device, items, fileCount, totalBytes, defaultDest }` | A trusted device wants to send; answer with `transfer_accept` / `transfer_decline` |
| `transfer://state` | `TransferStateChanged { transferId, state, error? }` | Every state change on either side: `queued`, `connecting`, `awaitingApproval`, `transferring`, `verifying`, `completed`, `failed`, `cancelled`, `declined` |
| `transfer://progress` | `TransferProgress { transferId, deviceId, bytesDone, totalBytes, filesDone, fileCount, bytesPerSecond?, currentItem? }` | During `transferring` (both sides) |
| `transfer://conflict` | `TransferConflict { transferId, itemId, name, incomingSizeBytes, existingSizeBytes, existingModifiedAt? }` | Receiver only: a file with that name exists; answer with `transfer_resolve_conflict` |

## Lifecycles

**Scan:** `files_scan` → `scan://progress`* → `scan://completed` (success) or `op://completed` (`cancelled` / `failed`).

**Apply / undo / duplicate detection:** command → `op://progress`* → `op://completed`.

**Pairing (initiator):** `pair_request` → show the code → the user confirms the match → `pair_respond({ accept })` → `pair://result`.
**Pairing (receiver):** `pair://incoming` → show the code → `pair_respond({ accept })` → `pair://result`.

**Send:** `transfer_send` → `transfer://state` `connecting` → `awaitingApproval` → `transferring` (+ `transfer://progress`*) → `verifying` → `completed` | `failed` | `cancelled` | `declined`.
**Receive:** `transfer://incoming` → `transfer_accept` → `transfer://state` `transferring` (+ progress, + `transfer://conflict` as needed) → `verifying` → `completed` | `failed` | `cancelled`.

## Added in 0.7.0

- `folder://changed { folderId, paths?, changedAt }`: a watched granted folder changed, so its latest scan is now stale. See [tabs](0.7.0/tabs.md).
- `rule://suggested { ruleId, planId, actionCount }`: a triggered rule prepared a preview for the user to review. Nothing has changed yet. See [tabs](0.7.0/tabs.md).
- `transfer://state` gains `reason`, and the new states `interrupted` and `resuming`. `transfer://progress` gains `resumedFromBytes` and `secondsLeft`. See [sharing](0.7.0/sharing.md).
