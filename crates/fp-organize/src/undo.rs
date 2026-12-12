//! Undo: put moved files back, only if every one is still exactly where the
//! operation left it. Undo is itself an operation with its own journal.

use std::path::{Path, PathBuf};

use fp_core::dto::{ActionKind, ConflictPolicy, ItemOutcome, OperationKind, OperationStatus};
use fp_core::events::{self as ev, emit, OpCompleted, OpPhase, OpProgress};
use fp_core::{time, AppError, ErrorCode};
use fp_store::ops::{JournalRow, OperationRecord};
use fp_store::Store;
use tokio_util::sync::CancellationToken;

use crate::apply::{finished, journaled_move, mtime_of, sync_records, Counts, Env, Step};
use crate::plan::{category_folder, StoredPlan};

/// What undo would reverse, or why it can't.
#[derive(Debug)]
pub struct UndoCheck {
    pub op: OperationRecord,
    pub moves: Vec<JournalRow>,
    /// Files that went to the Trash on Replace (not restored automatically).
    pub trashed: u32,
}

pub fn check(store: &Store, op_id: &str) -> Result<UndoCheck, AppError> {
    let op = store
        .operation_get(op_id)?
        .ok_or_else(|| AppError::not_found("That operation isn't in History any more."))?;
    let unavailable = |msg: &str| AppError::new(ErrorCode::UndoUnavailable, msg.to_string());
    match op.status {
        OperationStatus::Running => return Err(unavailable("This operation is still running.")),
        OperationStatus::Undone => return Err(unavailable("This was already undone.")),
        _ => {}
    }
    if op.kind == OperationKind::Undo {
        return Err(unavailable(
            "An undo can't be undone. Run the original change again instead.",
        ));
    }
    if op.kind == OperationKind::Scan {
        return Err(unavailable("Scans don't change files."));
    }
    let rows = store.journal_rows(op_id)?;
    let trashed = rows
        .iter()
        .filter(|r| r.action == ActionKind::Trash && r.status == ItemOutcome::Done)
        .count() as u32;
    let moves: Vec<JournalRow> = rows
        .into_iter()
        .filter(|r| {
            matches!(r.action, ActionKind::Move | ActionKind::Rename)
                && r.status == ItemOutcome::Done
        })
        .collect();
    if moves.is_empty() {
        return Err(unavailable(
            "Nothing was changed, so there's nothing to undo.",
        ));
    }
    let mut changed = 0u32;
    for r in &moves {
        let Some(dst) = r.dst.as_deref().map(Path::new) else {
            changed += 1;
            continue;
        };
        let same = std::fs::symlink_metadata(dst)
            .ok()
            .filter(|m| m.is_file())
            .is_some_and(|m| m.len() == r.size && (r.mtime.is_none() || mtime_of(dst) == r.mtime));
        if !same || std::fs::symlink_metadata(&r.src).is_ok() {
            changed += 1;
        }
    }
    if changed > 0 {
        return Err(unavailable(&format!(
            "{changed} file{} {} been moved, changed or replaced since, so undo could put the wrong thing back.",
            if changed == 1 { "" } else { "s" },
            if changed == 1 { "has" } else { "have" }
        ))
        .with_details(serde_json::json!({ "changedItems": changed })));
    }
    Ok(UndoCheck { op, moves, trashed })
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
        title: format!("Undo: {}", chk.op.title),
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
            "",
        );
    }
    let total = chk.moves.len() as u32;
    let (mut seq, mut cancelled) = (0u32, false);
    let mut back: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (i, r) in chk.moves.iter().rev().enumerate() {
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
                completed: i as u32,
                total: Some(total),
                bytes_done: None,
                bytes_total: None,
            },
        );
        let dst = PathBuf::from(r.dst.as_deref().unwrap_or_default());
        let src = PathBuf::from(&r.src);
        // Never overwrite: if something now sits at the original place, skip.
        match journaled_move(
            env,
            undo_op,
            &mut seq,
            &dst,
            &src,
            r.size,
            ConflictPolicy::Skip,
        ) {
            Step::Done(_) => {
                c.succeeded += 1;
                back.push((dst, src));
            }
            Step::Skipped => c.skipped += 1,
            Step::Failed(e) => {
                c.failed += 1;
                c.first_error.get_or_insert(e);
            }
        }
    }
    // Remove category folders the operation created and left empty.
    for (dst, _) in &back {
        if let Some(parent) = dst.parent() {
            let is_category = parent.file_name().is_some_and(|n| {
                crate::plan::ALL_KINDS
                    .iter()
                    .any(|k| n == category_folder(*k))
            });
            if is_category {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }
    // Follow the files in the scan results.
    if let Some(sp) = chk
        .op
        .plan_id
        .as_deref()
        .and_then(|p| env.store.plan_get(p).ok().flatten())
        .and_then(|rec| serde_json::from_str::<StoredPlan>(&rec.payload).ok())
    {
        let moved: Vec<(String, PathBuf)> = back
            .iter()
            .filter_map(|(_, src)| {
                sp.items
                    .iter()
                    .find(|it| &it.src == src)
                    .map(|it| (it.file_id.clone(), src.clone()))
            })
            .collect();
        sync_records(env.store, &sp, &moved);
    }
    let status = crate::apply::final_status(&c, cancelled);
    if status == OperationStatus::Completed {
        let _ = env
            .store
            .operation_set_status(&chk.op.id, OperationStatus::Undone);
    }
    let note = if chk.trashed > 0 && status == OperationStatus::Completed {
        format!(
            " {} replaced file{} {} still in the Trash.",
            chk.trashed,
            if chk.trashed == 1 { "" } else { "s" },
            if chk.trashed == 1 { "is" } else { "are" }
        )
    } else {
        String::new()
    };
    finished(
        env,
        undo_op,
        OperationKind::Undo,
        c,
        cancelled,
        status,
        &note,
    )
}
