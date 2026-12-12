# Contract changelog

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
