# Frontend → Backend handoff: Clean up revamp, computer access, Transfers (15 Dec 2026)

Backend baseline: `production` @ `7feec13` (v0.2.2, contract `0.7.0`).
Frontend: `rajbishaw/fileporter-frontend`, branch `revamp/ui-experience`. The complete request log, with history and
rationale, is in that repo at `docs/FRONTEND_BACKEND_HANDOFF.md`; the E2E bug report is at `reports/e2e-2026-12-15/index.html`.

**No backend code was changed for this work.** Everything below is either a request, a bug seen from the frontend, or a
note on how the frontend currently works around a missing command.

---

## 1. What changed in the frontend (context)

| Area | Change | Backend commands it relies on |
|---|---|---|
| Overview | Impact strip, computer-access row (one **Grant computer access** button = home folder), Storage (startup disk + indexed files by type, one refresh = summary + re-index), Opportunities summed over **all indexed locations**, activity timeline. | `overview_summary`, `folders_list`, `folders_grant`, `files_scan`, `categories_summary`, `suggestions_list`, `duplicates_list`, `categorize_preview`, `history_list` |
| Clean up | One page (Scan). The Plan/Organise and Duplicates tabs were removed. Chips: All files · To organise · Duplicates · Large, plus a Type dropdown. Duplicate check runs in place. **Apply changes** in *To organise* applies the categorize plan directly. Start screen: *Entire computer* or *A folder*. | `files_list`, `categories_summary`, `duplicates_list`, `duplicates_find`, `categorize_preview`, `plan_actions`, `operation_apply`, `cleanup_preview` |
| Transfers | *Send Files* + *Transfers & Inbox* merged into **Transfers** with tabs Send · Incoming · Outgoing · History. The engine and events are unchanged. | unchanged transfer commands/events |
| Nearby Devices | Search again is debounced; connection details show the main address only. | `devices_*` |

The frontend keeps a local registry of the latest scan per folder (`knownScans`, from `scan://completed`) because there is no
`scans_list` (B-11). Opportunity totals are summed client-side per scan, so duplicates are only found *within* each location.

---

## 2. Requests, in priority order

| Pri | ID | Request | Why (what the user sees today) |
|---|---|---|---|
| **P0** | B-1 + B-4 | Computer-wide access status/grant, and Full Disk Access detection + `open_privacy_settings({ pane })` deep link. | Users grant the home folder, but macOS (TCC) silently blocks **Desktop, Documents, Pictures**. The home index then has 0 large files while Desktop alone has 26. The UI can't detect or explain this. |
| **P0** | B-17 *(new)* | Report folders skipped by the OS in `ScanSummary`, e.g. `skippedProtected: [{ path, reason: "tcc" \| "permission" }]`, and don't fail the whole scan. | Observed on a real machine: the home-folder scan at 10:40 **failed**, and the earlier one silently missed Desktop/Documents/Pictures. |
| **P0** | B-18 *(new)* | Fix or document `overview_summary.duplicates`: it reported **98,622** duplicate files for a scan where `duplicates_list` returned **34 files in 17 groups**. | The UI showed 98,622 on the Duplicates chip. The frontend now uses `duplicates_list` totals, but Overview/sidebar numbers must agree with the list. |
| P1 | B-10 | `categorize_count({ scanId, kinds? })` (or `organisableCount`) **without writing a plan**. | Each Overview load, chip count and *To organise* visit calls `categorize_preview`, and every call stores a plan. The *To organise* view now makes 8 calls per visit (all + one per type). |
| P1 | B-19 *(new)* | Per-kind totals on the categorize plan: `Plan.byKind: [{ kind, count, bytes }]`. | Lets the Type dropdown show "Images (24)" from **one** preview. Summing 7 per-kind previews can disagree with the full plan (e.g. projects/online-only skipped differently); the E2E run showed 21 vs 3. |
| P1 | B-5 / B-6 / B-12 | Storage summary for all volumes; persistent index with `scope: allFolders`; computer-wide Opportunities. | "Entire computer" still shows one location at a time; Opportunities are summed client-side and can't find duplicates *across* locations. |
| P1 | B-11 | `scans_list` (latest completed scan per granted folder). | Replaces the frontend's localStorage scan registry. |
| P2 | B-9 | Per-file flags on `FileItem` (`duplicateGroupId`, `isSuggestedKeep`, `organiseTo`). | So the *All files* table can flag every row without loading groups or a plan. |
| P2 | B-13 | `pathPrefix` on list/summary/preview commands (subfolder scope without a new grant + scan). | "A folder" currently creates a new grant and a full scan even when an ancestor is indexed. |
| P2 | B-14 | `startPath` / `expectPath` on `folders_grant`. | Picker can't open in the requested folder. |
| P2 | B-15 | `bytesFreed` per History operation (+ optional `history_stats`). | Activity timeline counts items, not bytes. |
| P3 | B-2, B-3, B-7, B-8 | Batch grant, real permission probe, revoke deletes index data + exclusions, contract 0.8.0. | See the full log. |
| — | B-16 | ~~`folders_create`~~ **Withdrawn**: the custom-organise page was removed; Folder Rules covers named destinations. | — |

Acceptance criteria for B-1…B-15 are unchanged from the full log (`docs/FRONTEND_BACKEND_HANDOFF.md`, *Backend Team
Requirements — Pending*).

### B-17 — Protected folders skipped during a scan
- `ScanSummary.skippedProtected?: Array<{ path: string, reason: "tcc" | "permission" | "unavailable" }>`, capped (e.g. 50), plus a count.
- A permission error on a subfolder must **not** fail the scan; record it and continue.
- Acceptance: scanning `~` on macOS without Full Disk Access completes and lists Desktop/Documents/Pictures as `tcc`; with access granted the list is empty.

### B-18 — Duplicate totals disagree
- Repro (real data): `overview_summary().duplicates.fileCount = 98,622` for the latest scan of `~`; `duplicates_list({ scanId, limit: 1 })` → `fileCount 34`, `groupCount 17`, `checked: true`.
- Expected: same definition everywhere (files in groups after exclusions/contexts), or rename the field if it counts candidates (size matches) rather than confirmed duplicates.

### B-19 — Per-kind plan totals
- `Plan.byKind?: Array<{ kind: FileKind, count: number, bytes: number }>` on `categorize_preview` (only when `kinds` is absent).
- Acceptance: `sum(byKind.count) === actionCount` and `sum(byKind.bytes) === totalBytes`.

---

## 3. Bugs and risks seen from the frontend

| # | Severity | Finding | Owner |
|---|---|---|---|
| 1 | High | Scanning the home folder without Full Disk Access silently misses TCC-protected folders and can fail (B-17). | Backend |
| 2 | High | `overview_summary.duplicates` ≠ `duplicates_list` totals (B-18). | Backend |
| 3 | Medium | `categorize_preview` writes a plan per call; the frontend calls it for counts many times per session → plan table growth (B-10). | Backend (frontend will drop calls once B-10/B-19 exist) |
| 4 | Medium | Every `files_scan` of an already indexed location rescans fully; Overview's refresh re-indexes all indexed roots (B-6). | Backend |
| 5 | Info | The folder picker on macOS allows creating folders (rfd default), but there is no command to create one (B-16, withdrawn). | — |

Frontend-only bugs from the same E2E run (e.g. the hidden Organise page loading every file into memory) are tracked in the
frontend repo and are being fixed there.

---

## 4. Contract notes (unchanged usage, please keep stable)
- `operation_apply({ planId, confirmReplace })` is now called directly from Clean up → *To organise* → **Apply changes** (no
  separate preview screen). `E_PLAN_STALE` / `E_NOT_FOUND` are shown inline.
- `duplicates_find({ scanId })` + `op://progress` / `op://completed` drive the in-place "Check for duplicates".
- `categorize_preview({ scanId, kinds: [k] })` is used per type; please keep `kinds` filtering exact.
- Deep links `?page=categories` and `?page=duplicates` now open Clean up (Scan) with the *To organise* / *Duplicates* view.
