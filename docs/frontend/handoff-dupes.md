# Frontend handoff: Duplicates (project-aware, cleanups, cross-folder)

Contract details: `docs/contracts/0.7.0/duplicates.md`. Types: `bindings/*.ts` (regenerated). Fixtures with full payloads: `fixtures/commands/duplicates_*.json`, `regenerable_folders_*.json`, `folder_duplicates_*.json`.

## Duplicates screen: exact copies

1. **Check**: `duplicates_find({ scanId })` (or `{ scanId, scope: "allFolders" }` when the "All folders" toggle is on). Wait for `op://completed`; its `detail` now also says how many groups are project/dependency files.
2. **List**: `duplicates_list({ scanId, cursor?, limit? })`. The default now shows only **user** files of **64 KB or more**:
   - Banner from `contextCounts`: e.g. `contextCounts[1].groupCount` project groups and `contextCounts[2].groupCount` dependency groups hidden: "31,900 project groups hidden · Show". "Show" → re-request with `contexts: ["user","project","dependency"]`.
   - `smallGroupCount` > 0 → "1,204 small groups hidden · Show all sizes" → `minSizeBytes: 0`.
   - `keptGroupCount` > 0 → "3 groups you kept · Show" → `includeKept: true` (rows have `kept: true`; offer "Stop keeping").
   - `groupCount` / `fileCount` / `recoverableBytes` describe what is listed (filtered), not the whole scan.
3. **Each group row**: show `reason` as the subtitle; a badge from `confidence` (`safe` green "Safe to remove", `review` amber "Check first", `keep` grey "Part of a project"); a context chip from `context`. Pre-tick the extra copies only when `preselect` is true (never the `suggestedKeepId` copy). For `keep` groups, show "Keep all" prominently.
4. **Which copy to keep** (dropdown): `keepPolicy: "oldest" | "newest" | "shortestPath" | "inFolder"`. For "In folder…", send `keepFolderPath` (relative to the scanned folder, e.g. `"Photos"`, or an absolute path from a folder picker inside a granted folder). The suggested copy is always `files[0]`.
5. **Keep all copies**: `duplicates_keep_group({ scanId, groupId })` → `null`; re-fetch the page. Undo with `duplicates_unkeep_group`. Kept groups stay kept after rescans.
6. **Remove**: unchanged `duplicates_preview({ scanId, fileIds, action })`, plus `scope` if listed with `allFolders`. Then `operation_apply({ planId })`.

Example request (show everything, keep newest):
```json
{ "scanId": "scan-5b10e2d4", "contexts": ["user","project","dependency"], "minSizeBytes": 0, "keepPolicy": "newest" }
```
Example group:
```json
{ "groupId": "dup-4a1b2c3d4e5f6071", "context": "dependency", "confidence": "keep",
  "reason": "1,324 copies of LICENSE, each inside a different npm package",
  "preselect": false, "kept": false, "fileCount": 1324, "suggestedKeepId": "file-l0", "files": [ … ] }
```

## Duplicates screen: "Project files" cleanups

### Regenerable folders (node_modules, .terraform, venv, target…)
- `regenerable_folders_list({ scanId })` → `{ items, totalBytes, fileCount }`, biggest first. Row: `name` in `projectName` (`projectRelPath`), `sizeBytes`, `fileCount`, and "To get it back: `restoreHint`".
- Always warn: "You'll need to run `restoreHint` in that project before using it again."
- Remove: `regenerable_folders_preview({ scanId, folderPaths: [relPath, …] })` → `Plan` with `trashFolder` actions (`fileId` = relPath) → `operation_apply`.

### Identical folders
- `folder_duplicates_list({ scanId, cursor?, limit? })` → `{ items: FolderDuplicateSet[], setCount, recoverableBytes, checked, nextCursor? }`. Needs a finished duplicate check (`checked`). Each set: `folders` (first = `suggestedKeepRelPath`), `sizeBytes` and `fileCount` per copy.
- Remove: `folder_duplicates_preview({ scanId, folderPaths })` → `Plan` → `operation_apply`. Choosing every copy of a set returns `E_INVALID_INPUT` with `details.setId`.

### History / undo
- Plans show `action: "trashFolder"`. Summaries read "2 folders moved to the Trash." Undo works on macOS (folder put back); on Windows/Linux `undoUnavailableReason` says to restore from the Recycle Bin/Trash.

## Settings screen: duplicate exclusions
- `settings_get()` may include `duplicateExclusions: { folders, patterns }` (absent = none).
- Save with `settings_set({ duplicateExclusions: { folders: ["code/archive"], patterns: ["*.tf", "LICENSE"] } })` (replaces the whole object; send empty lists to clear). Absolute folders outside granted folders → `E_PATH_NOT_ALLOWED` (`details.folder`).
- After saving, re-fetch `duplicates_list`; the first call rebuilds the groups (can take ~0.5 s on very large scans).

## Not built
Similar photos (`similar_images_list`).
