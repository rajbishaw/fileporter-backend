//! Undo: reverse an operation, only if every file is still exactly where the
//! operation left it. Undo is itself an operation with its own journal.
//!
//! - moves and renames are moved back;
//! - copies are moved to the Trash;
//! - files sent to the Trash are put back when the OS told us where they
//!   went (macOS). Otherwise the user restores them from the Trash.
//! - an archive's zip goes to the Trash, but only after every original came
//!   back; an archive whose originals can't all be restored automatically
//!   isn't undoable at all.

use std::path::{Path, PathBuf};

use fp_core::dto::{ActionKind, ConflictPolicy, ItemOutcome, OperationKind, OperationStatus};
use fp_core::events::{self as ev, emit, OpCompleted, OpPhase, OpProgress};
use fp_core::{time, AppError, ErrorCode};
use fp_store::ops::{JournalRow, OperationRecord};
use fp_store::Store;
use tokio_util::sync::CancellationToken;

use crate::apply::{
    finished, finished_items, journaled_change, journaled_trash, mtime_of, sync_records, Change,
    Counts, Env, Step,
};
use crate::plan::{
    category_folder, is_month_folder, is_year_folder, StoredPlan, ALL_KINDS, UNDATED_FOLDER,
};

/// Folder duplicates are moved to with "Move to review folder".
pub const REVIEW_FOLDER: &str = "FilePorter Review";

/// What undo would reverse, or why it can't.
#[derive(Debug)]
pub struct UndoCheck {
    pub op: OperationRecord,
    /// Moves, renames and copies, in journal order.
    pub changes: Vec<JournalRow>,
    /// Files sent to the Trash whose location is known.
    pub restores: Vec<JournalRow>,
    /// Files sent to the Trash that must be restored by hand.
    pub unrestorable: u32,
    /// Zips written by an archive cleanup (moved to the Trash last).
    pub archives: Vec<JournalRow>,
    /// Only some files were chosen (`operation_undo { itemIds }`).
    pub partial: bool,
}

/// Item ID of a journal row (stable within its operation).
pub fn item_id(seq: u32) -> String {
    format!("i{seq}")
}

pub(crate) fn parse_item_id(id: &str) -> Option<u32> {
    id.strip_prefix('i')?.parse().ok()
}

/// Whether row `t` is the trash that made room for the Replace in `c`
/// (the change just before it put a file where `t`'s file was).
fn replace_pair(c: &JournalRow, t: &JournalRow) -> bool {
    t.action == ActionKind::Trash
        && c.action != ActionKind::Trash
        && c.seq + 1 == t.seq
        && c.dst.as_deref() == Some(t.src.as_str())
}

/// Done rows that can still be put back (trashed files with an unknown
/// location can't).
fn restorable(rows: &[JournalRow]) -> usize {
    rows.iter()
        .filter(|r| r.status == ItemOutcome::Done)
        .filter(|r| r.action != ActionKind::Trash || r.dst.is_some())
        .count()
}

fn unchanged(p: &Path, size: u64, mtime: &Option<String>) -> bool {
    std::fs::symlink_metadata(p)
        .ok()
        .filter(|m| m.is_file())
        .is_some_and(|m| m.len() == size && (mtime.is_none() || mtime_of(p) == *mtime))
}

fn plural(n: u32, one: &str, many: &str) -> String {
    format!(
        "{n} file{} {}",
        if n == 1 { "" } else { "s" },
        if n == 1 { one } else { many }
    )
}

/// The checks that need no journal rows or disk access.
pub(crate) fn precheck(op: &OperationRecord) -> Result<(), AppError> {
    let unavailable = |msg: &str| Err(AppError::new(ErrorCode::UndoUnavailable, msg));
    match op.status {
        OperationStatus::Running => return unavailable("This operation is still running."),
        OperationStatus::Undone => return unavailable("This was already undone."),
        _ => {}
    }
    match op.kind {
        OperationKind::Undo => {
            unavailable("An undo can't be undone. Run the original change again instead.")
        }
        OperationKind::Scan => unavailable("Scans don't change files."),
        _ => Ok(()),
    }
}

pub fn check(store: &Store, op_id: &str) -> Result<UndoCheck, AppError> {
    check_items(store, op_id, None)
}

/// `check` for some files only (`item_ids` from `operation_detail`). A
/// Replace and the file it sent to the Trash go back together, so choosing
/// either includes both.
pub fn check_items(
    store: &Store,
    op_id: &str,
    item_ids: Option<&[String]>,
) -> Result<UndoCheck, AppError> {
    let op = store
        .operation_get(op_id)?
        .ok_or_else(|| AppError::not_found("That operation isn't in History any more."))?;
    let unavailable = |msg: String| AppError::new(ErrorCode::UndoUnavailable, msg);
    precheck(&op)?;
    if store.operation_pruned(op_id)? {
        return Err(unavailable(
            "History clean-up removed this operation's file-by-file record, so it can't be undone."
                .into(),
        ));
    }
    let all = store.journal_rows(op_id)?;
    let chosen: Option<std::collections::HashSet<u32>> = match item_ids {
        None => None,
        Some([]) => return Err(AppError::invalid_input("Choose at least one file to undo.")),
        Some(ids) => {
            let mut set = std::collections::HashSet::new();
            for id in ids {
                let seq = parse_item_id(id)
                    .filter(|s| all.iter().any(|r| r.seq == *s))
                    .ok_or_else(|| {
                        AppError::invalid_input(
                            "Some chosen files aren't part of this operation. Reload History.",
                        )
                    })?;
                set.insert(seq);
            }
            for w in all.windows(2) {
                if replace_pair(&w[0], &w[1])
                    && (set.contains(&w[0].seq) || set.contains(&w[1].seq))
                {
                    set.insert(w[0].seq);
                    set.insert(w[1].seq);
                }
            }
            Some(set)
        }
    };
    let partial = chosen.is_some();
    let done: Vec<JournalRow> = all
        .into_iter()
        .filter(|r| r.status == ItemOutcome::Done)
        .filter(|r| chosen.as_ref().is_none_or(|c| c.contains(&r.seq)))
        .collect();
    let (archives, done): (Vec<_>, Vec<_>) = done
        .into_iter()
        .partition(|r| r.action == ActionKind::Archive);
    let (trashed, changes): (Vec<_>, Vec<_>) = done
        .into_iter()
        .partition(|r| matches!(r.action, ActionKind::Trash | ActionKind::TrashFolder));
    let (restores, lost): (Vec<_>, Vec<_>) = trashed.into_iter().partition(|r| r.dst.is_some());
    let unrestorable = lost.len() as u32;
    if !archives.is_empty() && unrestorable > 0 {
        return Err(unavailable(format!(
            "{} in the Trash and FilePorter doesn't know where, so the zip was kept. Restore {} from the Trash, then remove the zip if you no longer need it.",
            plural(unrestorable, "is", "are"),
            if unrestorable == 1 { "it" } else { "them" }
        )));
    }
    if changes.is_empty() && restores.is_empty() && archives.is_empty() {
        return Err(unavailable(if unrestorable > 0 {
            format!(
                "{} in the Trash. Restore {} from there.",
                plural(unrestorable, "is", "are"),
                if unrestorable == 1 { "it" } else { "them" }
            )
        } else if partial {
            "The chosen files were already put back or weren't changed.".into()
        } else {
            "Nothing was changed, so there's nothing to undo.".into()
        }));
    }
    // Places the reversed moves free up (a Replace trashed what was there).
    let freed: Vec<&str> = changes
        .iter()
        .filter(|r| r.action != ActionKind::Copy)
        .filter_map(|r| r.dst.as_deref())
        .collect();
    let mut changed = 0u32;
    for r in &changes {
        let Some(dst) = r.dst.as_deref().map(Path::new) else {
            changed += 1;
            continue;
        };
        let ok = unchanged(dst, r.size, &r.mtime)
            && (r.action == ActionKind::Copy || std::fs::symlink_metadata(&r.src).is_err());
        if !ok {
            changed += 1;
        }
    }
    for r in &restores {
        let at = Path::new(r.dst.as_deref().unwrap_or_default());
        let src_free =
            std::fs::symlink_metadata(&r.src).is_err() || freed.contains(&r.src.as_str());
        let there = std::fs::symlink_metadata(at).is_ok_and(|m| {
            if r.action == ActionKind::TrashFolder {
                m.is_dir()
            } else {
                m.len() == r.size
            }
        });
        if !there || !src_free {
            changed += 1;
        }
    }
    for r in &archives {
        let zip = Path::new(r.dst.as_deref().unwrap_or(&r.src));
        if !unchanged(zip, r.size, &r.mtime) {
            return Err(unavailable(
                "The zip was moved or changed since, so undo won't touch it. Restore the originals from the Trash if you need them.".into(),
            ));
        }
    }
    if changed > 0 {
        return Err(unavailable(format!(
            "{} been moved, changed or replaced since, so undo could put the wrong thing back.",
            plural(changed, "has", "have")
        ))
        .with_details(serde_json::json!({ "changedItems": changed })));
    }
    Ok(UndoCheck {
        op,
        changes,
        restores,
        unrestorable,
        partial,
        archives,
    })
}

/// Reverse an operation that passed `check`. Blocking.
pub fn undo(
    env: &Env<'_>,
    undo_op: &str,
    chk: &UndoCheck,
    token: &CancellationToken,
) -> OpCompleted {
    let rec = OperationRecord {
        id: undo_op.to_string(),
        plan_id: None,
        kind: OperationKind::Undo,
        title: if chk.partial {
            let n = chk.changes.len() + chk.restores.len();
            format!(
                "Undo {n} file{}: {}",
                if n == 1 { "" } else { "s" },
                chk.op.title
            )
        } else {
            format!("Undo: {}", chk.op.title)
        },
        status: OperationStatus::Running,
        started_at: time::now(),
        finished_at: None,
        undo_of: Some(chk.op.id.clone()),
        detail: String::new(),
    };
    let mut c = Counts {
        succeeded: 0,
        failed: 0,
        skipped: 0,
        first_error: None,
    };
    if let Err(e) = env.store.operation_insert(&rec) {
        c.first_error = Some(e.into());
        return finished(
            env,
            undo_op,
            OperationKind::Undo,
            c,
            false,
            OperationStatus::Failed,
            "put back",
            "",
        );
    }
    let total = (chk.changes.len() + chk.restores.len() + chk.archives.len()) as u32;
    let (mut seq, mut cancelled, mut i) = (0u32, false, 0u32);
    let mut log: Vec<Change> = Vec::new();
    // Original rows put back, marked `undone` at the end.
    let mut reversed: Vec<u32> = Vec::new();
    let mut emptied: Vec<PathBuf> = Vec::new();
    let tally = |step: Step, c: &mut Counts| match step {
        Step::Done(_) => {
            c.succeeded += 1;
            true
        }
        Step::Skipped => {
            c.skipped += 1;
            false
        }
        Step::Failed(e) => {
            c.failed += 1;
            c.first_error.get_or_insert(e);
            false
        }
    };
    // Pass 1: moves, renames and copies, newest first. Pass 2: restore
    // trashed files (a Replace's old file goes back where the new one was).
    let passes = chk.changes.iter().rev().chain(chk.restores.iter().rev());
    for r in passes {
        if token.is_cancelled() {
            cancelled = true;
            break;
        }
        emit(
            env.sink,
            ev::OP_PROGRESS,
            &OpProgress {
                operation_id: undo_op.to_string(),
                phase: OpPhase::Undoing,
                completed: i,
                total: Some(total),
                bytes_done: None,
                bytes_total: None,
            },
        );
        i += 1;
        let dst = PathBuf::from(r.dst.as_deref().unwrap_or_default());
        let src = PathBuf::from(&r.src);
        match r.action {
            ActionKind::Copy => {
                if tally(journaled_trash(env, undo_op, &mut seq, &dst), &mut c) {
                    reversed.push(r.seq);
                    log.push(Change::Removed(dst.clone()));
                    emptied.push(dst);
                }
            }
            ActionKind::TrashFolder => {
                if tally(
                    journaled_move_dir(env, undo_op, &mut seq, &dst, &src, r.size),
                    &mut c,
                ) {
                    log.push(Change::RestoredTree(src));
                }
            }
            ActionKind::Trash => {
                // Never overwrite: if something now sits at the original place, skip.
                if tally(
                    journaled_change(
                        env,
                        undo_op,
                        &mut seq,
                        ActionKind::Move,
                        &dst,
                        &src,
                        r.size,
                        ConflictPolicy::Skip,
                    ),
                    &mut c,
                ) {
                    reversed.push(r.seq);
                    log.push(Change::Restored(src));
                }
            }
            _ => {
                if tally(
                    journaled_change(
                        env,
                        undo_op,
                        &mut seq,
                        ActionKind::Move,
                        &dst,
                        &src,
                        r.size,
                        ConflictPolicy::Skip,
                    ),
                    &mut c,
                ) {
                    reversed.push(r.seq);
                    log.push(Change::Moved(dst.clone(), src));
                    emptied.push(dst);
                }
            }
        }
    }
    // The zip goes only once every original is back where it was.
    let mut zip_kept = false;
    if !chk.archives.is_empty() {
        if !cancelled && c.failed == 0 && c.skipped == 0 {
            for r in &chk.archives {
                let zip = PathBuf::from(r.dst.as_deref().unwrap_or(&r.src));
                tally(journaled_trash(env, undo_op, &mut seq, &zip), &mut c);
            }
        } else {
            zip_kept = true;
        }
    }
    // Remove folders FilePorter created (category / date / review) if now
    // empty; for date folders the year too.
    for p in &emptied {
        let Some(parent) = p.parent() else { continue };
        let name = parent
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ours = name == REVIEW_FOLDER
            || name == UNDATED_FOLDER
            || is_month_folder(&name)
            || ALL_KINDS.iter().any(|k| name == category_folder(*k));
        if ours && std::fs::remove_dir(parent).is_ok() && is_month_folder(&name) {
            if let Some(year) = parent.parent().filter(|y| {
                y.file_name()
                    .is_some_and(|n| is_year_folder(&n.to_string_lossy()))
            }) {
                let _ = std::fs::remove_dir(year);
            }
        }
    }
    if let Err(e) = env.store.journal_mark_undone(&chk.op.id, &reversed) {
        tracing::warn!(error = %e, "undone rows not marked");
    }
    if let Some(sp) = chk
        .op
        .plan_id
        .as_deref()
        .and_then(|p| env.store.plan_get(p).ok().flatten())
        .and_then(|rec| serde_json::from_str::<StoredPlan>(&rec.payload).ok())
    {
        sync_records(env.store, &sp, &log);
    }
    let status = crate::apply::final_status(&c, cancelled);
    // Fully undone once nothing restorable is left; partly once anything
    // was put back (now or by an earlier partial undo).
    if let Ok(rows) = env.store.journal_rows(&chk.op.id) {
        let left = restorable(&rows);
        let any_undone = rows.iter().any(|r| r.status == ItemOutcome::Undone);
        let new_status = if left == 0 && (any_undone || status == OperationStatus::Completed) {
            Some(OperationStatus::Undone)
        } else if any_undone {
            Some(OperationStatus::PartiallyUndone)
        } else {
            None
        };
        if let Some(st) = new_status {
            let _ = env.store.operation_set_status(&chk.op.id, st);
        }
    }
    let note = if zip_kept {
        " The zip was kept because not every original could be put back.".to_string()
    } else if chk.unrestorable > 0 && status == OperationStatus::Completed {
        format!(
            " {} still in the Trash.",
            plural(chk.unrestorable, "is", "are")
        )
    } else {
        String::new()
    };
    let folders = !chk.restores.is_empty()
        && chk.changes.is_empty()
        && chk
            .restores
            .iter()
            .all(|r| r.action == ActionKind::TrashFolder);
    finished_items(
        env,
        undo_op,
        OperationKind::Undo,
        c,
        cancelled,
        status,
        if folders { "folder" } else { "file" },
        "put back",
        &note,
    )
}

/// Put a trashed folder back, journalled. Never replaces anything at `dst`.
fn journaled_move_dir(
    env: &Env<'_>,
    op: &str,
    seq: &mut u32,
    src: &Path,
    dst: &Path,
    size: u64,
) -> Step {
    let my_seq = *seq;
    *seq += 1;
    let row = JournalRow {
        seq: my_seq,
        action: ActionKind::Move,
        src: src.to_string_lossy().into_owned(),
        dst: Some(dst.to_string_lossy().into_owned()),
        size,
        mtime: None,
        status: ItemOutcome::Pending,
        error_code: None,
    };
    if let Err(e) = env.store.journal_begin(op, &row) {
        return Step::Failed(e.into());
    }
    match fp_fs::ops::move_dir(src, dst) {
        Ok(()) => {
            let d = dst.to_string_lossy().into_owned();
            let _ = env
                .store
                .journal_end(op, my_seq, ItemOutcome::Done, Some(&d), None, None);
            Step::Done(dst.to_path_buf())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = env
                .store
                .journal_end(op, my_seq, ItemOutcome::Skipped, None, None, None);
            Step::Skipped
        }
        Err(e) => {
            let err = AppError::from_io(&e);
            let _ = env.store.journal_end(
                op,
                my_seq,
                ItemOutcome::Failed,
                None,
                None,
                Some(err.code.as_str()),
            );
            Step::Failed(err)
        }
    }
}
