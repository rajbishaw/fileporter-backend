# Commands

Status: ✅ implemented · 🧪 fixtures only (planned; milestone in brackets).
Request and response types are in [`/bindings`](../../bindings), and examples for each command are in `fixtures/commands/<command>.json`.

## App & settings

| Command | `req` | Response | Errors | Status |
|---|---|---|---|---|
| `app_ping` | — | `PingResponse` | — | ✅ |
| `platform_capabilities` | — | `Capabilities` | — | ✅ |
| `settings_get` | — | `Settings` | `E_INTERNAL` | ✅ |
| `settings_set` | `SettingsPatch` (only fields to change) | `Settings` (full, updated) | `E_INVALID_INPUT` | ✅ |
| `operation_cancel` | `CancelRequest { operationId }` | `null` | — (idempotent) | ✅ |
| `files_cancel` | `CancelRequest { operationId }` | `null` | — (alias of `operation_cancel`) | ✅ |
| `dev_simulate_job` | `SimulateJobRequest { steps, stepMs?, failAt? }` | `JobStarted` | `E_INVALID_INPUT`; `E_NOT_FOUND` in release builds | ✅ debug only |

`dev_simulate_job` starts a fake job that emits `op://progress` and `op://completed` (with a `partial` status and `E_FILE_IN_USE` if `failAt` is set). Use it to build progress bars, cancel buttons and partial-failure banners before the real features exist.

## Folders & scanning

| Command | `req` | Response | Errors | Status |
|---|---|---|---|---|
| `folders_grant` | `GrantFolderRequest { title? }`: backend opens the native folder picker | `GrantFolderResponse { folder? }` (absent if the picker was closed) | `E_PERMISSION_DENIED` | 🧪 [M2] |
| `folders_list` | — | `GrantedFolder[]` | — | 🧪 [M2] |
| `folders_revoke` | `IdRequest { id }` | `null` | `E_NOT_FOUND` | 🧪 [M2] |
| `files_scan` | `ScanRequest { folderId, includeHidden }` | `ScanStarted { scanId, operationId }`; then `scan://progress`, `scan://completed` | `E_PERMISSION_DENIED`, `E_PATH_NOT_FOUND`, `E_NOT_FOUND` | 🧪 [M2] |
| `files_list` | `FileListRequest { scanId, kind?, query?, sort?, direction?, cursor?, limit? }` | `Page<FileItem>` | `E_NOT_FOUND` | 🧪 [M2] |
| `files_get_metadata` | `IdRequest { id }` | `FileDetail` | `E_NOT_FOUND` | 🧪 [M2] |
| `files_reveal` | `IdRequest { id }`: shows the file in Finder / File Explorer | `null` | `E_PATH_NOT_FOUND` | 🧪 [M2] |
| `scans_latest` | — | `ScanSummary` or `null` | — | 🧪 [M2] |

## Organise: preview → apply → undo

| Command | `req` | Response | Errors | Status |
|---|---|---|---|---|
| `categories_summary` | `ScanRef { scanId }` | `CategorySummary[]` | `E_NOT_FOUND` | 🧪 [M4] |
| `categorize_preview` | `CategorizePreviewRequest { scanId, destFolderId?, kinds?, conflictPolicy? }` | `Plan` | `E_NOT_FOUND`, `E_PATH_NOT_ALLOWED` | 🧪 [M3–4] |
| `duplicates_find` | `ScanRef { scanId }` | `JobStarted`; then `op://progress` (phase `hashing`), `op://completed` | `E_NOT_FOUND` | 🧪 [M4] |
| `duplicates_list` | `ScanRef { scanId }` | `DuplicateGroup[]` | `E_NOT_FOUND` | 🧪 [M4] |
| `duplicates_preview` | `DuplicatesPreviewRequest { scanId, fileIds, action }` | `Plan` | `E_INVALID_INPUT` (would remove every copy in a group) | 🧪 [M4] |
| `rules_list` | — | `Rule[]` | — | 🧪 [M5] |
| `rules_save` | `Rule` (no `id` = create) | `Rule` (with `id`) | `E_INVALID_INPUT` | 🧪 [M5] |
| `rules_delete` | `IdRequest { id }` | `null` | `E_NOT_FOUND` | 🧪 [M5] |
| `rules_preview` | `RulePreviewRequest { ruleId, scanId, conflictPolicy? }` | `Plan` (may have 0 actions) | `E_NOT_FOUND` | 🧪 [M5] |
| `operation_apply` | `ApplyRequest { planId, confirmReplace }` | `JobStarted`; then `op://progress`, `op://completed` | `E_PLAN_STALE`, `E_INVALID_INPUT` (replace not confirmed), `E_NOT_FOUND` (plan expired) | 🧪 [M3] |
| `history_list` | `HistoryListRequest { cursor?, limit? }` | `Page<OperationSummary>` (newest first) | — | 🧪 [M3] |
| `operation_detail` | `IdRequest { id }` | `OperationDetail` (per-file outcomes) | `E_NOT_FOUND` | 🧪 [M3] |
| `operation_undo` | `IdRequest { id }` | `JobStarted` (the undo is its own operation) | `E_UNDO_UNAVAILABLE` | 🧪 [M5] |

A plan expires 30 minutes after it's created. Applying checks that every file still has the size and modified time it had in the preview; if any differ, the result is `E_PLAN_STALE` and nothing changes.

## Devices & pairing

| Command | `req` | Response | Errors | Status |
|---|---|---|---|---|
| `devices_discover_start` | — | `null`; then `device://found / updated / lost` | `E_DISCOVERY_BLOCKED` | 🧪 [M6] |
| `devices_discover_stop` | — | `null` | — | 🧪 [M6] |
| `devices_list` | — | `Device[]` | — | 🧪 [M6] |
| `devices_add_manual` | `ManualDeviceRequest { host, port? }` | `Device` | `E_PEER_DISCONNECTED`, `E_PROTOCOL_MISMATCH` | 🧪 [M6] |
| `devices_forget` | `DeviceRef { deviceId }` | `null` | `E_NOT_FOUND` | 🧪 [M6] |
| `pair_request` | `DeviceRef { deviceId }` | `PairingStarted { pairingId, code, expiresAt }`; then `pair://result` | `E_PAIRING_FAILED` | 🧪 [M6] |
| `pair_respond` | `PairRespondRequest { pairingId, accept }`: used on both sides after comparing codes | `null` | `E_PAIRING_FAILED` (expired) | 🧪 [M6] |
| `pair_cancel` | `PairingRef { pairingId }` | `null` | — | 🧪 [M6] |

## Transfers

| Command | `req` | Response | Errors | Status |
|---|---|---|---|---|
| `transfer_pick_items` | `PickItemsRequest { mode: files \| folder }`: backend opens the native picker | `PickedItems { selectionId?, items, totalBytes }` | — | 🧪 [M7] |
| `transfer_send` | `SendRequest { deviceId, selectionId }` | `TransferStarted`; then `transfer://state`, `transfer://progress` | `E_NOT_PAIRED`, `E_PEER_DISCONNECTED` | 🧪 [M7] |
| `transfer_cancel` | `TransferRef { transferId }` | `null` | — (idempotent) | 🧪 [M7] |
| `transfer_retry` | `TransferRef { transferId }` | `TransferStarted` (new ID; starts again from the beginning) | `E_NOT_PAIRED` | 🧪 [M7] |
| `transfer_accept` | `AcceptTransferRequest { transferId, destFolderId? }` | `null` | `E_DISK_FULL`, `E_NOT_FOUND` | 🧪 [M7] |
| `transfer_decline` | `TransferRef { transferId }` | `null` | — | 🧪 [M7] |
| `transfer_resolve_conflict` | `ResolveConflictRequest { transferId, itemId, choice, applyToAll }` | `null` | `E_NOT_FOUND` | 🧪 [M7] |
| `transfers_list` | `TransfersListRequest { cursor?, limit? }` | `Page<TransferSummary>` | — | 🧪 [M7] |

## Changes from the plan docx (for review)

- **Naming follows the prototype**, not the docx: `operation_apply` instead of `files_move` / `files_copy`, and `pair_*` / `transfer_*` instead of `sharing_*`. Events use `domain://name` (`scan://progress`) instead of `scan-progress`.
- **No direct `files_move` / `files_copy`.** Every change goes through a plan, so the "preview before any destructive action" rule holds by construction.
- **Added `transfer_pick_items` and `folders_grant`** so the UI never sends paths (security requirement in §9 of the docx).
- **Added `scans_latest`** for the Overview screen.
- **Transfer progress** uses `bytesDone` rather than the docx's `bytesSent`, because the receiver emits it too.
