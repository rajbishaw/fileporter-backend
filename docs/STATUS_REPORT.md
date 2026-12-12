# FilePorter backend: status report

Date: 12 Dec 2026 · Contract version: 0.4.0 (draft) · Everything is local: nothing committed, pushed or deployed.

## 1. Summary

The backend now covers four of the plan's milestones end to end: Foundation (M1), Scan (M2), File operations with plan → apply → journal → undo (M3), and Sharing (M6 discovery and pairing, M7 transfers). Undo, planned for M5, was built early with M3.

- **37 of the contract's commands are live.** Duplicates (M4), rules (M5) and hardening (M8) remain.
- **All 169 automated tests pass.** Clippy runs with warnings treated as errors and is clean; formatting is applied.
- **Docs for the frontend engineer are ready:**
  - [frontend/BACKEND_SETUP.md](frontend/BACKEND_SETUP.md): how to run the backend.
  - [frontend/INTEGRATION_GUIDE.md](frontend/INTEGRATION_GUIDE.md): what to build and how to connect it.

## 2. What's built

| Area | Commands | Notes |
|---|---|---|
| App | `app_ping`, `platform_capabilities`, `settings_get/set`, `operation_cancel`, `dev_simulate_job` | Settings stored in SQLite. Changing the device name updates what other computers see. |
| Folders & scan (M2) | `folders_grant/list/revoke`, `files_scan`, `files_cancel`, `scans_latest`, `files_list`, `files_get_metadata`, `files_reveal` | Native picker, path guard, refuses whole drives. Hidden files, packages, symlinks and cloud placeholders are handled. Paged list with search (Unicode-insensitive), filters and sorting. |
| **Organise (M3, new)** | `categories_summary`, `categorize_preview`, `operation_apply`, `history_list`, `operation_detail`, `operation_undo` | See below. |
| Devices & pairing (M6) | `devices_discover_start/stop`, `devices_list`, `devices_add_manual`, `devices_forget`, `pair_request/respond/cancel` | mDNS discovery, add by IP, TLS 1.3 with a 6-digit code that both people approve, trusted-device store. |
| Transfers (M7) | `transfer_pick_items`, `transfer_send/cancel/retry/accept/decline`, `transfer_resolve_conflict`, `transfers_list` | Encrypted streaming, BLAKE3 check per file, conflicts (keep both / replace to Trash / skip, apply to all), path sanitising, cancel, retry, history. |

### Milestone 3 in detail

**Planning**
- `categorize_preview` builds a concrete plan: every move, plus how each name conflict will be resolved.
- The plan is stored and expires after 30 minutes.
- Files already in their category folder are left out.

**Applying**
- `operation_apply` first checks that every file still has the size and modified time it had in the preview, and that each folder is still granted and present.
- If anything differs, it returns `E_PLAN_STALE` and changes nothing.
- A plan can only be applied once.
- Replace needs `confirmReplace`.

**Safety**
- A move never overwrites a file. On the same drive it is an atomic no-overwrite rename.
- Across drives, the file is copied to a temp file, synced to disk, size-checked, put in place, and only then is the original removed.
- Replace sends the existing file to the Trash.
- Every change is written to the journal before it is made.

**Progress and cancel**
- `op://progress` and `op://completed` events.
- `operation_cancel` stops between files.

**Scan results stay accurate**
- After a move, `files_list` shows the new locations.

**History**
- `history_list` and `operation_detail` show the status, counts, a one-line summary and per-file outcomes.
- When undo isn't safe, the list says why.

**Undo**
- Undo runs only if every moved file is still exactly where FilePorter left it.
- It puts files back in reverse order, never overwrites, and removes category folders it left empty.
- It reports files that Replace sent to the Trash, since they are not restored automatically.

**Crash recovery**
- On startup, any operation left running is settled from the journal:
  - finished moves are kept;
  - half-done moves are rolled back;
  - leftover temp files are removed.

### Code layout
- `fp-organize`: planner, executor, undo, history and recovery. Previously an empty placeholder.
- `fp-store/ops.rs`: plans, operations and journal.
- `fp-fs/ops.rs`: no-overwrite move and copy.
- `fp-fs/trash.rs`: Trash, now shared by organise and sharing.
- `src-tauri/commands/organize.rs`: the six commands.

## 3. Testing done

| Level | What | Result |
|---|---|---|
| Unit + integration | 169 tests across every crate | ✅ all pass |
| Organise engine (new) | 9 tests against real temp folders. See the list below. | ✅ |
| IPC (new) | The organise flow through Tauri's real command layer. See the list below. | ✅ |
| Sharing | 6 tests with two nodes: pair, send and receive, decline, cancel, conflicts, retry. Plus 2 IPC tests. | ✅ |
| Dev UI (browser + fake backend) | Categories preview, change conflict choice, replace confirmation, apply with progress, cancel, toast with Undo, History with per-file detail, undo, stale preview, Overview recent activity | ✅ no console errors. Found and fixed one bug (a function-name clash that stopped History from loading). |
| **Real app: crash recovery** | Built the app and left three moves in the journal of a real database: one finished, one not started, one half-done (new name linked, old one not removed). Then launched the app. | ✅ Operation marked `partial` with "Interrupted…". The finished move was kept, the half-done one rolled back, the untouched file left alone. Logged at startup. |
| Real app: sharing (earlier) | Two instances on one Mac (ports 47800 and 47801) found each other over mDNS | ✅ |

The organise engine tests cover:
- the full round trip;
- keep both, skip, and replace (with confirmation and Trash);
- stale previews;
- folders that were removed;
- the kind filter and a separate destination folder;
- undo refused after a file was edited;
- cancel;
- crash recovery;
- a rescan after moves.

The IPC test covers:
- category totals and the preview;
- a stale preview that changes nothing;
- apply with its events;
- a second apply refused;
- the file list after moves;
- History, detail and undo;
- a second undo refused.

**Not tested:**
- Clicking through the real app window: I couldn't control native windows from here, so the screens were tested in the browser against a fake backend.
- Two physical computers.
- Windows.

## 4. What's pending

### Backend milestones
| # | Work | Notes |
|---|---|---|
| M4 | Duplicates: `duplicates_find/list/preview`, hashing (size → first 64 KB → full BLAKE3), keep-oldest suggestion | The plan/apply/undo engine is ready to take duplicate plans (Trash actions) |
| M5 | Rules: `rules_list/save/delete/preview`, rename patterns | Undo is already done |
| M8 | Hardening: long Windows paths, removable drives, NFC/NFD edge cases, permission denial, signed builds (notarised macOS, signed Windows) | — |

### Known gaps
- **Device key storage:** the key is a file in the app data folder (mode 0600), not the OS keychain yet.
- **Replaced files:** undo doesn't bring back files that Replace sent to the Trash. It reports them instead. The plan's macOS route (`NSFileManager` plus the resulting URL) is not built.
- **Retry:** transfer retry only works while the app stays open, and it starts from the beginning. Resuming partial transfers is planned for later.
- **Security setting:** `tauri.conf.json` has a relaxed Content Security Policy for the `ui-dev` prototype. Restore the strict one when the real UI replaces it (see the integration guide).
- **History cost:** each row checks the files on disk to decide whether undo is safe, which may need caching for very large operations.
- **CI:** the GitHub Actions workflow hasn't run, because nothing was pushed.

### Contract questions for the frontend engineer
These are also in the integration guide.
1. `Settings.discoverable` is saved, but turning it off has no effect.
2. No command reports the app's own address and port, which the manual-add fallback needs.
3. `Page<T>` has no total count.
4. It's unclear whether `Plan.actions` is ever capped (it isn't today).
5. `SimulateJobRequest.stepMs` is optional in the backend but required in the generated TypeScript type.
6. Whether a file in use counts as "skipped" or "failed" in `op://completed`.

## 5. How to check it yourself
```bash
cargo test --workspace          # 169 tests
cargo run -p fileporter          # the app, with the dev UI (Categories and History are live)
```
- See [frontend/BACKEND_SETUP.md](frontend/BACKEND_SETUP.md) for a second instance, a separate data folder, and logs.
- Set `FILEPORTER_TRASH_DIR=/some/folder` to send replaced files to a folder instead of the real Trash while testing.

## 6. Housekeeping note
The disk filled up during this session; 117 MB was left. I deleted the rebuildable build cache (`target/debug/incremental`, about 4 GB) with your approval. About 1.7 GB is free now. Builds and tests were run with `CARGO_INCREMENTAL=0` to avoid recreating the cache. Free more space before regular development.
