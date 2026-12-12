# Contract changelog

## 0.5.0 — 2026-12-12

Additive only; no breaking changes. Types and events are unchanged.

- Implemented (M4): `duplicates_find`, `duplicates_list`, `duplicates_preview`. `duplicates_preview` refusing a whole group gives `E_INVALID_INPUT` with `details.groupId`; empty or unknown `fileIds` give `details.field: "fileIds"` / `details.fileId`.
- Implemented (M5): `rules_list`, `rules_save`, `rules_delete`, `rules_preview`. `rules_save` validation errors carry `details.field` (`name`, `conditions`, `action`); a destination folder that isn't granted gives `E_PATH_NOT_ALLOWED`.
- `operation_apply` / `operation_undo` now handle plans of kind `duplicates` and `rule` (actions `move`, `copy`, `rename`, `trash`).
- **Behaviour change:** Undo now restores files FilePorter put in the Trash (Replace, duplicates) on macOS, where the Trash location is known. Elsewhere those files stay in the Recycle Bin / Trash and the undo's detail (or `undoUnavailableReason`) says so.
- Settings: `discoverable: false` now stops advertising this computer and refuses pairing requests from new computers (trusted computers can still send). A device-name change is re-advertised at once.
- `transfer_retry` works after the app restarts: it rebuilds the selection from what was picked (as it is now on disk).
- New "Duplicates behaviour" and "Rules behaviour" notes in commands.md.

## 0.4.0 — 2026-12-12

Additive only; no breaking changes. Types and events are unchanged.

- Implemented: `categories_summary`, `categorize_preview`, `operation_apply`, `history_list`, `operation_detail`, `operation_undo` (moved forward from M5), and `op://progress` / `op://completed` for applies and undos.
- `E_PLAN_STALE` and `E_UNDO_UNAVAILABLE` carry `details.changedItems`.
- `history_list`: `req` may be omitted; scans are not listed.
- New "Organise behaviour" notes in commands.md.

## 0.3.0 — 2026-12-12

Additive only; no breaking changes. Types and events are unchanged.

- Implemented: all device, pairing and transfer commands (`devices_*`, `pair_*`, `transfer_*`, `transfers_list`) and their events.
- New "Sharing behaviour" notes in commands.md: identity, discovery, pairing with approval on both sides, Replace moves to the Trash, path sanitising, retry.
- `devices_discover_stop` keeps the app discoverable (no-op).
- `transfers_list`: `req` may be omitted.

## 0.2.0 — 2026-12-12

Additive only; no breaking changes.

- Implemented: `folders_grant`, `folders_list`, `folders_revoke`, `files_scan`, `files_cancel`, `files_list`, `files_get_metadata`, `files_reveal`, `scans_latest`.
- `folders_grant`: `req` may be omitted. Refuses whole drives with `E_INVALID_INPUT`.
- `files_scan`: new error case `E_INVALID_INPUT` with `details.operationId` when the folder is already being scanned.
- `files_list`: `E_INVALID_INPUT` for a bad cursor.
- New "Scan behaviour" notes in commands.md (hidden items, packages, placeholders, one result set per folder).

## 0.1.0 (draft) — 2026-12-12

First proposal, for review with Developer 2.

- All P0 commands, events and error codes defined, with fixtures for each.
- Implemented: `app_ping`, `platform_capabilities`, `settings_get`, `settings_set`, `operation_cancel`, `files_cancel`, `dev_simulate_job` (debug only).
- Naming follows the prototype (`domain_verb` commands, `domain://name` events). See "Changes from the plan docx" in commands.md.
