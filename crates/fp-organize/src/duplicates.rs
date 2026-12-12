//! Duplicate detection (size → first 64 KB → full BLAKE3) and plans that
//! remove duplicates while always keeping at least one copy.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use fp_core::dto::{
    ActionKind, ConflictPolicy, DuplicateAction, DuplicateGroup, DuplicatesPreviewRequest,
    OperationStatus, PlanKind,
};
use fp_core::events::{self as ev, emit, EventSink, OpCompleted, OpPhase, OpProgress};
use fp_core::AppError;
use fp_fs::hash::{hash_file, PARTIAL};
use fp_store::files::FileRecord;
use fp_store::Store;
use tokio_util::sync::CancellationToken;

use crate::apply::mtime_of;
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
    let result = run_find(store, sink, op, scan_id, token);
    let done = match result {
        Ok((groups, freeable, skipped, cancelled)) => {
            let mut detail = if cancelled {
                "Duplicate check cancelled. Results from the last finished check are kept."
                    .to_string()
            } else if groups == 0 {
                "No duplicates found.".to_string()
            } else {
                format!(
                    "Found {groups} group{} of duplicates. {} can be freed.",
                    if groups == 1 { "" } else { "s" },
                    human_bytes(freeable)
                )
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

/// Unchanged since the scan (same size and modified time)?
fn fresh(f: &FileRecord) -> bool {
    let p = f.abs_path();
    std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file() && m.len() == f.item.size_bytes)
        && (f.item.modified_at.is_none() || mtime_of(&p) == f.item.modified_at)
}

/// (groups, freeable bytes, skipped, cancelled)
fn run_find(
    store: &Store,
    sink: &dyn EventSink,
    op: &str,
    scan_id: &str,
    token: &CancellationToken,
) -> Result<(u32, u64, u32, bool), AppError> {
    completed_scan(store, scan_id)?;
    let candidates = store.dup_candidates(scan_id)?;
    let cancelled = || token.is_cancelled();
    let mut skipped = 0u32;
    let mut last = Instant::now() - Duration::from_secs(1);
    let mut tick = |done: u32, total: u32, bytes: u64, bytes_total: u64, force: bool| {
        if force || last.elapsed() >= Duration::from_millis(100) {
            last = Instant::now();
            progress(sink, op, done, total, bytes, bytes_total);
        }
    };

    // Pass 1: partial hash (whole file when small).
    let total = candidates.len() as u32;
    let bytes_total: u64 = candidates
        .iter()
        .map(|f| f.item.size_bytes.min(PARTIAL))
        .sum();
    let mut bytes = 0u64;
    let mut partial: HashMap<(u64, String), Vec<&FileRecord>> = HashMap::new();
    tick(0, total, 0, bytes_total, true);
    for (i, f) in candidates.iter().enumerate() {
        if cancelled() {
            return Ok((0, 0, skipped, true));
        }
        if !fresh(f) {
            skipped += 1;
            store.file_set_hash(&f.item.id, None)?;
            continue;
        }
        match hash_file(&f.abs_path(), Some(PARTIAL), &cancelled, &mut |n| {
            bytes += n
        }) {
            Ok(h) => partial.entry((f.item.size_bytes, h)).or_default().push(f),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                return Ok((0, 0, skipped, true))
            }
            Err(_) => {
                skipped += 1;
                store.file_set_hash(&f.item.id, None)?;
            }
        }
        tick(i as u32 + 1, total, bytes, bytes_total, false);
    }

    // Pass 2: full hash where the first 64 KB matched.
    let mut full_needed: Vec<&FileRecord> = Vec::new();
    for ((size, h), files) in &partial {
        if files.len() < 2 {
            for f in files {
                store.file_set_hash(&f.item.id, None)?;
            }
        } else if *size <= PARTIAL {
            for f in files {
                store.file_set_hash(&f.item.id, Some(h))?;
            }
        } else {
            full_needed.extend(files.iter().copied());
        }
    }
    let total = full_needed.len() as u32;
    let bytes_total: u64 = full_needed.iter().map(|f| f.item.size_bytes).sum();
    let mut bytes = 0u64;
    for (i, f) in full_needed.iter().enumerate() {
        if cancelled() {
            return Ok((0, 0, skipped, true));
        }
        match hash_file(&f.abs_path(), None, &cancelled, &mut |n| bytes += n) {
            Ok(h) => store.file_set_hash(&f.item.id, Some(&h))?,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                return Ok((0, 0, skipped, true))
            }
            Err(_) => {
                skipped += 1;
                store.file_set_hash(&f.item.id, None)?;
            }
        }
        tick(
            i as u32 + 1,
            total,
            bytes,
            bytes_total,
            i + 1 == full_needed.len(),
        );
    }
    store.scan_mark_dupes_checked(scan_id)?;
    let groups = list(store, scan_id)?;
    let freeable = groups.iter().map(|g| g.recoverable_bytes).sum();
    Ok((groups.len() as u32, freeable, skipped, false))
}

/// The copy to suggest keeping: oldest modified, then shortest path.
fn suggested_keep(files: &[FileRecord]) -> &FileRecord {
    files
        .iter()
        .min_by(|a, b| {
            let am = a.item.modified_at.as_deref().unwrap_or("9999");
            let bm = b.item.modified_at.as_deref().unwrap_or("9999");
            am.cmp(bm)
                .then(a.rel_path.len().cmp(&b.rel_path.len()))
                .then(a.rel_path.cmp(&b.rel_path))
        })
        .expect("a group has at least two files")
}

/// Duplicate groups from the last finished check (empty if never run).
pub fn list(store: &Store, scan_id: &str) -> Result<Vec<DuplicateGroup>, AppError> {
    completed_scan(store, scan_id)?;
    let groups = store.dup_groups(scan_id)?;
    Ok(groups
        .into_iter()
        .map(|files| {
            let hash = files[0].content_hash.clone().unwrap_or_default();
            let size = files[0].item.size_bytes;
            let keep = suggested_keep(&files).item.id.clone();
            DuplicateGroup {
                group_id: format!("dup-{}", &hash[..hash.len().min(16)]),
                content_hash: hash,
                size_bytes: size,
                recoverable_bytes: size * (files.len() as u64 - 1),
                suggested_keep_id: keep,
                files: files.into_iter().map(|f| f.item).collect(),
            }
        })
        .collect())
}

/// Plan removing the chosen duplicates. Refuses a plan that would remove
/// every copy in a group, or files that aren't known duplicates.
pub fn preview(store: &Store, req: &DuplicatesPreviewRequest) -> Result<StoredPlan, AppError> {
    let (scan, root) = completed_scan(store, &req.scan_id)?;
    if req.file_ids.is_empty() {
        return Err(
            AppError::invalid_input("Choose at least one duplicate to remove.")
                .with_details(serde_json::json!({ "field": "fileIds" })),
        );
    }
    let groups = store.dup_groups(&req.scan_id)?;
    let wanted: HashSet<&str> = req.file_ids.iter().map(String::as_str).collect();
    let known: HashSet<&str> = groups
        .iter()
        .flatten()
        .map(|f| f.item.id.as_str())
        .collect();
    if let Some(bad) = req.file_ids.iter().find(|id| !known.contains(id.as_str())) {
        return Err(AppError::invalid_input(
            "Only files found as duplicates can be removed here. Run the duplicate check again.",
        )
        .with_details(serde_json::json!({ "fileId": bad })));
    }
    let mut b = Builder::new(ConflictPolicy::KeepBoth);
    let mut keepers = Vec::new();
    let mut count = 0u32;
    for g in &groups {
        let chosen: Vec<&FileRecord> = g
            .iter()
            .filter(|f| wanted.contains(f.item.id.as_str()))
            .collect();
        if chosen.is_empty() {
            continue;
        }
        if chosen.len() == g.len() {
            let hash = g[0].content_hash.clone().unwrap_or_default();
            return Err(AppError::invalid_input("At least one copy in each group must be kept.")
                .with_details(serde_json::json!({ "groupId": format!("dup-{}", &hash[..hash.len().min(16)]) })));
        }
        for f in g.iter().filter(|f| !wanted.contains(f.item.id.as_str())) {
            keepers.push((
                fp_fs::scan::rel_to_path(&root, &f.rel_path),
                f.item.size_bytes,
            ));
        }
        for f in chosen {
            let src = fp_fs::scan::rel_to_path(&root, &f.rel_path);
            match req.action {
                DuplicateAction::Trash => b.add(f, ActionKind::Trash, src, None),
                DuplicateAction::MoveToReview => {
                    let dst = root.join(REVIEW_FOLDER).join(&f.item.name);
                    b.add(f, ActionKind::Move, src, Some(dst));
                }
            }
            count += 1;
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
        vec![scan.folder.id],
        &req.scan_id,
        root,
        keepers,
    )
}
