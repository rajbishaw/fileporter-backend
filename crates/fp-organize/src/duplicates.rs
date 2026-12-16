//! Duplicate detection (size → first 64 KB → full BLAKE3) and plans that
//! remove duplicates while always keeping at least one copy. Recovery bytes
//! are estimates based on filesystem-reported allocation; unobserved hard
//! links are excluded, but APFS clone-shared extents aren't measurable here.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use fp_core::dto::{
    ActionKind, ConflictPolicy, ContextCount, CopyContext, DuplicateAction, DuplicateExclusions,
    DuplicateGroup, DuplicateGroupRef, DuplicateScope, DuplicatesListRequest, DuplicatesPage,
    DuplicatesPreviewRequest, KeepPolicy, OperationStatus, PlanKind, DUPLICATE_GROUP_FILES,
    DUPLICATE_MIN_SIZE,
};
use fp_core::events::{self as ev, emit, EventSink, OpCompleted, OpPhase, OpProgress};
use fp_core::AppError;
use fp_core::ErrorCode;
use fp_fs::hash::{hash_file, PARTIAL};
use fp_store::dupes::{DupGroupRow, KeepOrder, ALL_SET};
use fp_store::files::FileRecord;
use fp_store::Store;
use tokio_util::sync::CancellationToken;

use crate::context::{confidence_from, context_from, context_str};
use crate::dupsets::{ensure_groups, resolve, SetSpec};
use crate::plan::{completed_scan, Builder, StoredPlan};
use crate::undo::REVIEW_FOLDER;

fn progress(sink: &dyn EventSink, op: &str, done: u32, total: u32, bytes: u64, bytes_total: u64) {
    emit(
        sink,
        ev::OP_PROGRESS,
        &OpProgress {
            operation_id: op.to_string(),
            phase: OpPhase::Hashing,
            completed: done,
            total: Some(total),
            bytes_done: Some(bytes),
            bytes_total: Some(bytes_total),
        },
    );
}

/// Hash the scan's same-size files and record content hashes. Blocking.
/// Not a file change, so it isn't listed in History.
pub fn find(
    store: &Store,
    sink: &dyn EventSink,
    op: &str,
    scan_id: &str,
    token: &CancellationToken,
) -> OpCompleted {
    find_scoped(
        store,
        sink,
        op,
        scan_id,
        DuplicateScope::Scan,
        &DuplicateExclusions::default(),
        token,
    )
}

/// [`find`] in a scope, then build the groups with these exclusions so the
/// first page is fast. `allFolders` hashes files whose size matches a file
/// in any granted folder's latest scan.
pub fn find_scoped(
    store: &Store,
    sink: &dyn EventSink,
    op: &str,
    scan_id: &str,
    scope: DuplicateScope,
    ex: &DuplicateExclusions,
    token: &CancellationToken,
) -> OpCompleted {
    let result = run_find(store, sink, op, scan_id, scope, ex, token);
    let done = match result {
        Ok(((groups, freeable, protected), skipped, cancelled)) => {
            let mut detail = if cancelled {
                "Duplicate check cancelled. Results from the last finished check are kept."
                    .to_string()
            } else if groups == 0 {
                "No duplicates found.".to_string()
            } else {
                let mut d = format!(
                    "Found {groups} group{} of duplicates. About {} may be recoverable (estimate; APFS clone-shared extents aren't measured).",
                    if groups == 1 { "" } else { "s" },
                    human_bytes(freeable)
                );
                if protected > 0 {
                    d.push_str(&format!(
                        " {protected} of them are inside code projects or dependency folders."
                    ));
                }
                d
            };
            if skipped > 0 {
                detail.push_str(&format!(
                    " {skipped} file{} couldn't be read or changed since the scan.",
                    if skipped == 1 { "" } else { "s" }
                ));
            }
            OpCompleted {
                operation_id: op.to_string(),
                status: if cancelled {
                    OperationStatus::Cancelled
                } else {
                    OperationStatus::Completed
                },
                succeeded: groups,
                failed: 0,
                skipped,
                detail,
                error: None,
            }
        }
        Err(e) => OpCompleted {
            operation_id: op.to_string(),
            status: OperationStatus::Failed,
            succeeded: 0,
            failed: 0,
            skipped: 0,
            detail: e.message.clone(),
            error: Some(e),
        },
    };
    tracing::info!(operation = op, status = ?done.status, groups = done.succeeded, "duplicate check finished");
    emit(sink, ev::OP_COMPLETED, &done);
    done
}

fn human_bytes(b: u64) -> String {
    match b {
        b if b < 1_000 => format!("{b} B"),
        b if b < 1_000_000 => format!("{:.0} KB", b as f64 / 1e3),
        b if b < 1_000_000_000 => format!("{:.1} MB", b as f64 / 1e6),
        b => format!("{:.2} GB", b as f64 / 1e9),
    }
}

/// Unchanged since the scan (same size and modified time)? One `lstat`.
fn fresh(f: &FileRecord) -> bool {
    let Ok(m) = std::fs::symlink_metadata(f.abs_path()) else {
        return false;
    };
    m.is_file()
        && m.len() == f.item.size_bytes
        && (f.item.modified_at.is_none()
            || m.modified().ok().map(fp_core::time::to_rfc3339) == f.item.modified_at)
}

/// Files loaded from the database at a time. Candidates are processed a few
/// sizes at a time so memory stays flat however large the scan is.
const CHUNK_FILES: u32 = 2000;

struct Hasher<'a> {
    token: &'a CancellationToken,
    skipped: u32,
    done: u32,
    total: u32,
    bytes: u64,
    bytes_total: u64,
    /// Hash results waiting to be written (one transaction per chunk).
    out: Vec<(String, Option<String>, Option<String>)>,
}

/// `Err(())` means cancelled.
type Step<T> = Result<T, ()>;

/// Hex digits of the first-64-KB hash that are stored. It only picks which
/// files get a full hash (a rare prefix collision costs one extra read);
/// duplicates are always decided by the full hash.
const PARTIAL_DIGITS: usize = 16;

/// A file in a size group, with what is known about its content.
struct Item<'a> {
    file: &'a FileRecord,
    partial: String,
    full: Option<String>,
    /// Hashes computed now that need writing back.
    dirty: bool,
}

impl Hasher<'_> {
    fn hash(&mut self, f: &FileRecord, limit: Option<u64>) -> Step<Option<String>> {
        let token = self.token;
        let bytes = &mut self.bytes;
        match hash_file(&f.abs_path(), limit, &|| token.is_cancelled(), &mut |n| {
            *bytes += n
        }) {
            Ok(h) => Ok(Some(h)),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Err(()),
            Err(_) => {
                self.skipped += 1;
                self.done += 1;
                self.out.push((f.item.id.clone(), None, None));
                Ok(None)
            }
        }
    }

    /// One size group (two or more files of `size` bytes). Stage 1: hash of
    /// the first 64 KB (the whole file when smaller). Stage 2: full hash only
    /// for files whose first 64 KB matches another file's. Hashes carried over
    /// from the previous scan (unchanged files) are reused without reading.
    fn group(&mut self, size: u64, files: &[FileRecord]) -> Step<()> {
        let first = size.min(PARTIAL);
        let mut items: Vec<Item> = Vec::with_capacity(files.len());
        for f in files {
            if self.token.is_cancelled() {
                return Err(());
            }
            if !fresh(f) {
                self.skipped += 1;
                self.done += 1;
                self.bytes_total -= first;
                self.out.push((f.item.id.clone(), None, None));
                continue;
            }
            let small_known = (size <= PARTIAL).then(|| f.content_hash.clone()).flatten();
            let known = f.partial_hash.clone().or_else(|| {
                small_known
                    .as_ref()
                    .map(|h| h[..PARTIAL_DIGITS.min(h.len())].to_string())
            });
            if let Some(partial) = known {
                self.bytes_total -= first;
                items.push(Item {
                    file: f,
                    partial,
                    full: f.content_hash.clone(),
                    dirty: false,
                });
                continue;
            }
            let Some(h) = self.hash(f, Some(PARTIAL))? else {
                continue;
            };
            let partial = h[..PARTIAL_DIGITS].to_string();
            // Up to 64 KB, the first-64-KB hash is the whole file's hash.
            let full = (size <= PARTIAL).then_some(h);
            items.push(Item {
                file: f,
                partial,
                full,
                dirty: true,
            });
        }
        items.sort_by(|a, b| a.partial.cmp(&b.partial));
        for same in items.chunk_by_mut(|a, b| a.partial == b.partial) {
            if same.len() > 1 {
                for it in same.iter_mut().filter(|it| it.full.is_none()) {
                    self.bytes_total += size;
                    let Some(h) = self.hash(it.file, None)? else {
                        it.dirty = false; // recorded as unreadable
                        it.partial.clear();
                        continue;
                    };
                    it.full = Some(h);
                    it.dirty = true;
                }
            }
            for it in same.iter() {
                if it.partial.is_empty() {
                    continue;
                }
                self.done += 1;
                if it.dirty {
                    self.out.push((
                        it.file.item.id.clone(),
                        Some(it.partial.clone()),
                        it.full.clone(),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// ((groups, freeable bytes, groups in projects/dependencies), skipped,
/// cancelled)
type FindResult = ((u32, u64, u32), u32, bool);

fn run_find(
    store: &Store,
    sink: &dyn EventSink,
    op: &str,
    scan_id: &str,
    scope: DuplicateScope,
    ex: &DuplicateExclusions,
    token: &CancellationToken,
) -> Result<FindResult, AppError> {
    let spec = resolve(store, scan_id, scope)?;
    let scan_ids = spec.scan_ids();
    let sizes = store.dup_sizes_in(&scan_ids)?;
    let mut h = Hasher {
        token,
        skipped: 0,
        done: 0,
        total: sizes.iter().map(|(_, n)| n).sum(),
        bytes: 0,
        bytes_total: sizes.iter().map(|(s, n)| s.min(&PARTIAL) * *n as u64).sum(),
        out: Vec::new(),
    };
    let mut last = Instant::now() - Duration::from_secs(1);
    let mut tick = |h: &Hasher, force: bool| {
        if force || last.elapsed() >= Duration::from_millis(100) {
            last = Instant::now();
            progress(sink, op, h.done, h.total, h.bytes, h.bytes_total);
        }
    };
    tick(&h, true);

    let mut i = 0;
    while i < sizes.len() {
        // The next few sizes, about CHUNK_FILES files in all.
        let start = i;
        let mut n = 0;
        while i < sizes.len() && (i == start || n + sizes[i].1 <= CHUNK_FILES) {
            n += sizes[i].1;
            i += 1;
        }
        let wanted = &sizes[start..i];
        let rows =
            store.dup_candidates_between_in(&scan_ids, wanted[0].0, wanted[wanted.len() - 1].0)?;
        let mut cancelled = false;
        for group in rows.chunk_by(|a, b| a.item.size_bytes == b.item.size_bytes) {
            let size = group[0].item.size_bytes;
            if group.len() < 2 || wanted.binary_search_by_key(&size, |w| w.0).is_err() {
                continue;
            }
            if h.group(size, group).is_err() {
                cancelled = true;
                break;
            }
            tick(&h, false);
        }
        // Keep what was hashed even when cancelled: the next check reuses it.
        store.files_set_hashes(&std::mem::take(&mut h.out))?;
        if cancelled {
            return Ok(((0, 0, 0), h.skipped, true));
        }
    }
    tick(&h, true);
    // Every scan's own candidates were part of this check.
    for id in &scan_ids {
        store.scan_mark_dupes_checked(id)?;
    }
    if scope == DuplicateScope::AllFolders {
        store.dup_check_set(ALL_SET, &joined(&scan_ids))?;
    }
    ensure_groups(store, &spec, ex)?;
    let (mut groups, mut freeable, mut protected) = (0, 0, 0);
    for (ctx, r) in store.dup_group_summary(&spec.key, 0)? {
        groups += r.groups;
        freeable += r.bytes;
        if ctx != "user" {
            protected += r.groups;
        }
    }
    Ok(((groups, freeable, protected), h.skipped, false))
}

fn joined(ids: &[String]) -> String {
    let mut v = ids.to_vec();
    v.sort();
    v.join(",")
}

fn group_dto(row: DupGroupRow, files: Vec<FileRecord>) -> DuplicateGroup {
    let confidence = confidence_from(&row.confidence);
    DuplicateGroup {
        group_id: row.group_id,
        content_hash: row.hash,
        size_bytes: row.size,
        recoverable_bytes: row.recoverable,
        suggested_keep_id: files[0].item.id.clone(),
        file_count: row.file_count,
        files: files.into_iter().map(|f| f.item).collect(),
        context: context_from(&row.context),
        confidence,
        reason: row.reason,
        preselect: confidence == fp_core::dto::DuplicateConfidence::Safe,
        kept: row.kept,
    }
}

const ALL_CONTEXTS: [CopyContext; 3] = [
    CopyContext::User,
    CopyContext::Project,
    CopyContext::Dependency,
];

/// `keepPolicy` as a store ordering. `inFolder` needs `keepFolderPath`:
/// relative to the requested scan's folder, or absolute inside a folder of
/// the set.
fn keep_order<'a>(
    spec: &'a SetSpec,
    req: &DuplicatesListRequest,
    rel_out: &'a mut String,
) -> Result<KeepOrder<'a>, AppError> {
    Ok(match req.keep_policy.unwrap_or_default() {
        KeepPolicy::Oldest => KeepOrder::Oldest,
        KeepPolicy::Newest => KeepOrder::Newest,
        KeepPolicy::ShortestPath => KeepOrder::ShortestPath,
        KeepPolicy::InFolder => {
            let bad = || {
                AppError::invalid_input(
                    "Choose a folder inside the scanned folder to keep copies in.",
                )
                .with_details(serde_json::json!({ "field": "keepFolderPath" }))
            };
            let raw = req.keep_folder_path.as_deref().map(str::trim).unwrap_or("");
            if raw.is_empty() {
                return Err(bad());
            }
            let p = Path::new(raw);
            let (scan_id, rel) = if p.is_absolute() {
                let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                spec.scans
                    .iter()
                    .filter(|(_, r)| canon.starts_with(r))
                    .max_by_key(|(_, r)| r.as_os_str().len())
                    .map(|(s, r)| {
                        let rel = canon
                            .strip_prefix(r)
                            .unwrap_or(Path::new(""))
                            .components()
                            .map(|c| c.as_os_str().to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join("/");
                        (s.id.as_str(), rel)
                    })
                    .ok_or_else(bad)?
            } else {
                let rel = raw.replace('\\', "/").trim_matches('/').to_string();
                if rel.split('/').any(|s| s == "..") {
                    return Err(bad());
                }
                (spec.scans[0].0.id.as_str(), rel)
            };
            *rel_out = rel;
            KeepOrder::InFolder {
                scan_id,
                rel: rel_out.as_str(),
            }
        }
    })
}

/// One page of duplicate groups from the last finished check, most space to
/// free first, with totals for the filtered groups. Each group lists at most
/// [`DUPLICATE_GROUP_FILES`] files (the suggested copy first). No
/// exclusions; the app uses [`page_with`].
pub fn page(store: &Store, req: &DuplicatesListRequest) -> Result<DuplicatesPage, AppError> {
    page_with(store, req, &DuplicateExclusions::default())
}

/// [`page`] with the user's exclusions.
pub fn page_with(
    store: &Store,
    req: &DuplicatesListRequest,
    ex: &DuplicateExclusions,
) -> Result<DuplicatesPage, AppError> {
    let scope = req.scope.unwrap_or_default();
    let spec = resolve(store, &req.scan_id, scope)?;
    let offset = fp_store::files::parse_cursor(req.page.cursor.as_deref())?;
    let limit = req
        .page
        .limit
        .unwrap_or(GROUPS_PAGE)
        .clamp(1, GROUPS_PAGE_MAX);
    let mut rel = String::new();
    let order = keep_order(&spec, req, &mut rel)?;
    ensure_groups(store, &spec, ex)?;

    let mut contexts: Vec<CopyContext> = req
        .contexts
        .clone()
        .unwrap_or_else(|| vec![CopyContext::User]);
    contexts.sort_by_key(|c| ALL_CONTEXTS.iter().position(|x| x == c));
    contexts.dedup();
    let ctx_strs: Vec<&str> = contexts.iter().map(|c| context_str(*c)).collect();
    let min = req.min_size_bytes.unwrap_or(DUPLICATE_MIN_SIZE);
    let include_kept = req.include_kept.unwrap_or(false);

    let (mut group_count, mut file_count, mut recoverable_bytes) = (0u32, 0u32, 0u64);
    let (mut kept_group_count, mut small_group_count) = (0u32, 0u32);
    let mut context_counts: Vec<ContextCount> = ALL_CONTEXTS
        .iter()
        .map(|c| ContextCount {
            context: *c,
            group_count: 0,
            file_count: 0,
            recoverable_bytes: 0,
        })
        .collect();
    for (ctx, r) in store.dup_group_summary(&spec.key, min)? {
        let chosen = ctx_strs.contains(&ctx.as_str());
        if r.kept {
            kept_group_count += r.groups;
        } else if let Some(c) = context_counts
            .iter_mut()
            .find(|c| context_str(c.context) == ctx)
        {
            c.group_count += r.groups;
            c.file_count += r.files;
            c.recoverable_bytes += r.bytes;
        }
        if !chosen || (r.kept && !include_kept) {
            continue;
        }
        if r.big {
            group_count += r.groups;
            file_count += r.files;
            recoverable_bytes += r.bytes;
        } else {
            small_group_count += r.groups;
        }
    }

    let rows = store.dup_group_rows(&spec.key, &ctx_strs, min, include_kept, offset, limit)?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let files = store.dup_group_members(
            &spec.key,
            &row.group_id,
            order,
            Some(DUPLICATE_GROUP_FILES as u32),
        )?;
        if !files.is_empty() {
            items.push(group_dto(row, files));
        }
    }
    let next_cursor = (offset + limit < group_count).then(|| format!("o{}", offset + limit));
    Ok(DuplicatesPage {
        items,
        next_cursor,
        group_count,
        file_count,
        recoverable_bytes,
        checked: checked(store, &spec)?,
        context_counts,
        kept_group_count,
        small_group_count,
    })
}

/// Whether a duplicate check has finished for the set's scans.
pub(crate) fn checked(store: &Store, spec: &SetSpec) -> Result<bool, AppError> {
    Ok(match spec.scope {
        DuplicateScope::Scan => store.scan_dupes_checked(&spec.key)?,
        DuplicateScope::AllFolders => store
            .dup_check_get(ALL_SET)?
            .is_some_and(|(ids, _)| ids == joined(&spec.scan_ids())),
    })
}

/// Every duplicate group of a scan with every file, in page order, whatever
/// the context, size or kept flag, without exclusions. For tests and small
/// scans; the UI pages with [`page_with`].
pub fn list(store: &Store, scan_id: &str) -> Result<Vec<DuplicateGroup>, AppError> {
    let spec = resolve(store, scan_id, DuplicateScope::Scan)?;
    ensure_groups(store, &spec, &DuplicateExclusions::default())?;
    let ctx: Vec<&str> = ALL_CONTEXTS.iter().map(|c| context_str(*c)).collect();
    let mut out = Vec::new();
    for row in store.dup_group_rows(&spec.key, &ctx, 0, true, 0, u32::MAX)? {
        let files = store.dup_group_members(&spec.key, &row.group_id, KeepOrder::Oldest, None)?;
        if !files.is_empty() {
            out.push(group_dto(row, files));
        }
    }
    Ok(out)
}

const GROUPS_PAGE: u32 = 50;
const GROUPS_PAGE_MAX: u32 = 200;

/// Keep every copy of a group (`keep`), or stop keeping it. Remembered by
/// content hash and size, so the group stays kept after a rescan.
pub fn keep_group(store: &Store, req: &DuplicateGroupRef, keep: bool) -> Result<(), AppError> {
    completed_scan(store, &req.scan_id)?;
    let row = match store.dup_group_get(&req.scan_id, &req.group_id)? {
        Some(r) => Some(r),
        None => store.dup_group_get(ALL_SET, &req.group_id)?,
    };
    let row = row.ok_or_else(|| {
        AppError::new(
            ErrorCode::NotFound,
            "That duplicate group isn't listed any more. Check for duplicates again.",
        )
        .with_details(serde_json::json!({ "groupId": req.group_id }))
    })?;
    store.dup_kept_set(&row.hash, row.size, keep)?;
    Ok(())
}

/// Plan removing the chosen duplicates. Refuses a plan that would remove
/// every listed copy in a group, or files that aren't listed duplicates.
/// No exclusions; the app uses [`preview_with`].
pub fn preview(store: &Store, req: &DuplicatesPreviewRequest) -> Result<StoredPlan, AppError> {
    preview_with(store, req, &DuplicateExclusions::default())
}

/// [`preview`] with the user's exclusions (excluded files aren't in any
/// group, so they can't be chosen and don't count as kept copies).
pub fn preview_with(
    store: &Store,
    req: &DuplicatesPreviewRequest,
    ex: &DuplicateExclusions,
) -> Result<StoredPlan, AppError> {
    let spec = resolve(store, &req.scan_id, req.scope.unwrap_or_default())?;
    if req.file_ids.is_empty() {
        return Err(
            AppError::invalid_input("Choose at least one duplicate to remove.")
                .with_details(serde_json::json!({ "field": "fileIds" })),
        );
    }
    ensure_groups(store, &spec, ex)?;
    // Only the groups the chosen files belong to, not every group.
    let mut groups: Vec<(String, Vec<FileRecord>)> = Vec::new();
    for gid in store.dup_groups_of_files(&spec.key, &req.file_ids)? {
        let files = store.dup_group_members(&spec.key, &gid, KeepOrder::Oldest, None)?;
        if files.len() > 1 {
            groups.push((gid, files));
        }
    }
    let wanted: HashSet<&str> = req.file_ids.iter().map(String::as_str).collect();
    let known: HashSet<&str> = groups
        .iter()
        .flat_map(|(_, g)| g.iter())
        .map(|f| f.item.id.as_str())
        .collect();
    if let Some(bad) = req.file_ids.iter().find(|id| !known.contains(id.as_str())) {
        return Err(AppError::invalid_input(
            "Only files found as duplicates can be removed here. Run the duplicate check again.",
        )
        .with_details(serde_json::json!({ "fileId": bad })));
    }
    let (scan, root) = &spec.scans[0];
    let mut b = Builder::new(ConflictPolicy::KeepBoth);
    let mut keepers = Vec::new();
    let mut folders = vec![scan.folder.id.clone()];
    let mut count = 0u32;
    let root_of = |f: &FileRecord| -> Result<(String, std::path::PathBuf), AppError> {
        spec.by_folder(&f.folder_id)
            .map(|(s, r)| (s.to_string(), r.clone()))
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::PlanStale,
                    "A folder in this group is no longer available. Check for duplicates again.",
                )
            })
    };
    for (gid, g) in &groups {
        let chosen: Vec<&FileRecord> = g
            .iter()
            .filter(|f| wanted.contains(f.item.id.as_str()))
            .collect();
        if chosen.is_empty() {
            continue;
        }
        if chosen.len() == g.len() {
            return Err(
                AppError::invalid_input("At least one copy in each group must be kept.")
                    .with_details(serde_json::json!({ "groupId": gid })),
            );
        }
        for f in g.iter().filter(|f| !wanted.contains(f.item.id.as_str())) {
            let (_, r) = root_of(f)?;
            keepers.push((fp_fs::scan::rel_to_path(&r, &f.rel_path), f.item.size_bytes));
        }
        for f in chosen {
            let (sid, r) = root_of(f)?;
            if sid != scan.id && !b.extra_scans.iter().any(|(s, _)| *s == sid) {
                b.extra_scans.push((sid, r.clone()));
                folders.push(f.folder_id.clone());
            }
            let src = fp_fs::scan::rel_to_path(&r, &f.rel_path);
            match req.action {
                DuplicateAction::Trash => b.add(f, ActionKind::Trash, src, None),
                DuplicateAction::MoveToReview => {
                    let dst = r.join(REVIEW_FOLDER).join(&f.item.name);
                    b.add(f, ActionKind::Move, src, Some(dst));
                }
            }
            count += 1;
        }
    }
    // Kept copies in other folders must stay granted too.
    for (p, _) in &keepers {
        if let Some((s, _)) = spec.scans.iter().find(|(_, r)| p.starts_with(r)) {
            if !folders.contains(&s.folder.id) {
                folders.push(s.folder.id.clone());
            }
        }
    }
    let n = |n: u32| format!("{n} duplicate{}", if n == 1 { "" } else { "s" });
    let (title, verb) = match req.action {
        DuplicateAction::Trash => (format!("Move {} to Trash", n(count)), "moved to the Trash"),
        DuplicateAction::MoveToReview => (
            format!("Move {} to review folder", n(count)),
            "moved to the review folder",
        ),
    };
    b.finish(
        store,
        PlanKind::Duplicates,
        title,
        verb,
        folders,
        &req.scan_id,
        root.clone(),
        keepers,
    )
}
