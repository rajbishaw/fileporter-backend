# Frontend handoff: assistant suggestions, cleanup, item previews

Backend contract: `docs/contracts/0.7.0/frontend-requests.md`. Every request goes as `invoke(name, { req })`. Errors use the usual `AppError` shape.

## Startup: feature detection

`app_ping()` now returns `commands: string[]`. Show a feature only when its command is listed. For example, show the assistant only if `commands.includes("suggestions_list")`. Older backends leave out `commands`.

## Assistant / suggestions panel (Files or Home screen)

1. After a scan completes, call:

   ```json
   { "scanId": "scan-5b10e2d4", "limit": 50 }
   ```

   The response:

   ```json
   {
     "items": [
       { "suggestionId": "sg-3f0c…", "kind": "large", "fileId": "file-11",
         "name": "Screen Recording.mov", "path": "/Users/alex/Downloads/Screen Recording.mov",
         "location": [], "sizeBytes": 2400000000, "modifiedAt": "2026-03-02T10:15:00Z",
         "reason": "Large file (2.4 GB)" },
       { "suggestionId": "sg-c2d9…", "kind": "duplicates", "fileId": "file-03",
         "name": "IMG_4021 (1).HEIC", "reason": "Identical copy of “IMG_4021.HEIC” (2 copies)",
         "keepFileId": "file-02", "…": "…" }
     ],
     "nextCursor": "o50",
     "totals": [
       { "kind": "large", "count": 1, "bytes": 2400000000 },
       { "kind": "temporary", "count": 1, "bytes": 81000000 },
       { "kind": "duplicates", "count": 92482, "bytes": 1600313388 },
       { "kind": "old", "count": 159, "bytes": 139208913 }
     ],
     "duplicatesChecked": true
   }
   ```

   - Use `totals` for the section headers or chips ("1 large file · 2.4 GB"); they cover all pages.
   - Page with `cursor: nextCursor`.
   - For one section only, pass `kinds: ["old"]`. The thresholds are optional: `largeFileBytes` (at least 1,000,000) and `olderThanDays` (30–36,500).
   - When `duplicatesChecked` is `false`, the Duplicates section should offer "Check for duplicates" (`duplicates_find`), not show "none".
   - Show `reason` as the secondary line. For duplicates, `keepFileId` is the copy that stays, so you can link to it.
   - Thumbnails: `files_thumbnail({ id: fileId })`.
2. Dismiss ("Not now"): `suggestions_dismiss({ suggestionIds: [id] })` returns `{ changed, dismissedTotal }`. Remove the row, then refresh `totals` with the next `suggestions_list`.
   - Dismissals survive restarts.
   - A file that changes (size or modified time) comes back with a new ID.
3. "Show dismissed again" in settings: `suggestions_restore({ all: true })`. To restore some, use `{ suggestionIds: [...] }`.
4. Acting on suggestions always goes through a preview (next section). Nothing is changed by the list itself.

## Cleanup (from suggestions or any file selection)

```json
cleanup_preview { "scanId": "scan-5b10e2d4", "fileIds": ["file-11","file-12"], "action": "trash" }
cleanup_preview { "scanId": "…", "fileIds": [...], "action": "moveToFolder" }                      // into "FilePorter Review"
cleanup_preview { "scanId": "…", "fileIds": [...], "action": "moveToFolder", "destFolderId": "fld-…" }
cleanup_preview { "scanId": "…", "fileIds": [...], "action": "archive", "archiveName": "Old reports" }
```

- The response is the same `Plan` as the other previews (`kind: "cleanup"`). Reuse the existing preview dialog, then `operation_apply({ planId })` and the usual `op://progress` / `op://completed`.
  - Archive progress shows phase `archiving` (with `bytesDone`/`bytesTotal`), then `trashing`.
- Archive copy for the dialog: "The files are zipped into ‘Old reports.zip’, the zip is checked against the originals, then the originals go to the Trash. Undo puts them back."
  - Every archive action has the same `to` (the zip path). Show it once, not per row.
- Errors to handle:
  - `E_INVALID_INPUT` with `details.groupId`: the selection includes every copy of a duplicate group. Say "Keep at least one copy".
  - `E_INVALID_INPUT` with `details.field: "archiveName"`: the name is invalid.
  - `E_PLAN_STALE` on apply: preview again.
- When an archive can't finish (a file changed while zipping, the name was taken, or the check failed), `op://completed` has `status: "failed"`. `error.message` says nothing was changed; show it as is.

## History screen

- Rows of kind `cleanup` are new. Use a broom or archive icon; the title comes from the backend ("Archive 3 files into “Old stuff.zip”").
- `itemCount` and `succeeded` are now correct for Trash-only operations (duplicates or cleanup to the Trash). They used to show 0.
- Detail rows now have `itemId`. For a thumbnail, call `history_item_thumbnail({ operationId, itemId })`. It returns a PNG data URL or `null`; on `null` show the file-type icon.
  - It is `null` for files now in the Trash and for the zip row (`action: "archive"`, the first row of an archive operation).
- Undo of an archive puts the originals back, then moves the zip to the Trash. On Windows/Linux it is refused, and `undoUnavailableReason` explains why. Show it.

## Transfers & Inbox

- To expand a transfer row, call `transfer_items({ transferId, limit: 100 })` and page with `cursor`. It returns `{ itemId, name, relPath, sizeBytes }`.
  - Older sent transfers list the top-level items that were chosen (`itemId` like `src-0`, `sizeBytes` 0 for folders).
  - Both sent and received transfers list every file (recorded at send and after each received file is saved). Transfers from before 0.7.0 list only the top-level items that were chosen, or nothing for received ones; hide the expander when `items` is empty.
- For a thumbnail, call `transfer_item_thumbnail({ transferId, itemId })`. It returns a data URL or `null` (the file isn't on this computer any more, or it's a folder or a format without a preview).

## File details panel

`files_get_metadata` may return `addedAt` (macOS "Date Added": when the file arrived in this folder). Show it as "Added" when present. It is absent on Windows/Linux.
