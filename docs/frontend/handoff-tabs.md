# Frontend handoff: tab upgrades

What each screen can use now. The full contract is in `docs/contracts/0.7.0/tabs.md`, types are in `/bindings`, and examples are in `/fixtures`.

## Overview

- Replace the separate calls with one call to `overview_summary`.
- Use `folders[].freeBytes` and `totalBytes` for a disk-space bar. When `available: false`, show the folder as unavailable.
- Show `lifetime.bytesFreed` as a running total only when non-null; show “Unavailable” when null. Do not infer reclaimed bytes from Trash item sizes. `duplicatesRemoved` and `filesOrganised` remain running totals.
- `duplicates` is absent until a duplicate check has run for the latest scan.

## Scan

- `files_list` returns `total` on the first page, so you can show "312 images". Keep the first page's `total` while paging.
- **Filters:**
  - `minSize` / `maxSize` in bytes
  - `modifiedAfter` / `modifiedBefore` as ISO strings
  - `sort: "largest"` for a "Largest files" shortcut
- **Stale results:**
  - Listen to `folder://changed`. When its `folderId` matches the folder on screen, show "Files changed since this scan" with a Rescan button.
  - `scans_latest` also says `stale: true` after a restart.
  - File IDs from an old scan become `E_NOT_FOUND` after a rescan.
- Users can turn watching off with `settings_set { watchFolders: false }`.

## Organise

- **Layout:** offer "By type" or "By date" (`layout: "date"`). The `to` paths are under `YYYY/MM Month/`.
- **Leave folders out:** send `excludePaths` (relative paths, e.g. `"Work/Clients"`).
- **Code projects** are skipped by default:
  - When `plan.skippedProjects > 0`, show "N code projects left out".
  - Add a toggle that previews again with `includeProjects: true`.
- **Category editor:**
  - `settings_get().categoryExtensions` is the override table. `settings_set { categoryExtensions: {...} }` replaces it, and `{}` resets it.
  - Errors carry `details.extension`.
  - Changes apply from the next scan, so suggest a rescan.

## Rules

- **Match:** `match: "any" | "all"`.
- **Trigger:**
  - `{ type: "manual" }`
  - `{ type: "onChange" }`
  - `{ type: "daily", time: "HH:MM" }`. A bad time comes back as `details.field: "trigger"`.
- **Order:**
  - Show rules by `order`. Drag to reorder, then call `rules_reorder { ids }` with every rule ID.
  - Earlier rules win when triggered rules match the same file.
- **Suggestions:**
  - Listen to `rule://suggested` and show "Rule X has N files to tidy" with Review and Apply.
  - Review uses `plan_actions { planId }`; Apply uses `operation_apply { planId }`.
  - On start, call `rules_suggestions` for pending ones. Each stays valid for 24 hours.
- A triggered rule rescans the folder first, so expect scan events that the user didn't start.

## History

- **Filters:** `history_list { kind?, status?, from?, to?, query? }`.
- **Partial undo:**
  - `operation_detail` items have `itemId`. Let users tick files, then call `operation_undo { id, itemIds }`.
  - The operation shows `status: "partiallyUndone"` until everything is undone.
  - Items already put back show `outcome: "undone"`.
- **Clean-up:**
  - `history_prune { olderThanDays }` removes file-by-file records but keeps the rows and counts. Those operations can't be undone afterwards.
  - For automatic clean-up at startup, set `settings_set { historyRetentionDays: N }`. 0 keeps everything.
