//! History rows and operation detail, built from operations + journal.

use std::path::Path;

use fp_core::dto::{
    ActionKind, HistoryListRequest, ItemOutcome, OperationDetail, OperationItem, OperationStatus,
    OperationSummary, Page,
};
use fp_core::{AppError, ErrorCode};
use fp_store::ops::{JournalRow, OperationRecord};
use fp_store::Store;

fn file_name(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string())
}

fn summarize(store: &Store, op: OperationRecord, rows: &[JournalRow]) -> OperationSummary {
    let primary = rows.iter().filter(|r| r.action != ActionKind::Trash);
    let (mut n, mut ok, mut failed, mut skipped) = (0, 0, 0, 0);
    for r in primary {
        n += 1;
        match r.status {
            ItemOutcome::Done | ItemOutcome::Undone => ok += 1,
            ItemOutcome::Failed => failed += 1,
            ItemOutcome::Skipped => skipped += 1,
            ItemOutcome::Pending => {}
        }
    }
    let (undoable, reason) = match op.status {
        // Cheap answers first; the full check stats every file.
        OperationStatus::Running => (false, Some("This operation is still running.".to_string())),
        _ => match crate::undo::check(store, &op.id) {
            Ok(_) => (true, None),
            Err(e) => (false, Some(e.message)),
        },
    };
    OperationSummary {
        operation_id: op.id,
        kind: op.kind,
        title: op.title,
        status: op.status,
        item_count: n,
        succeeded: ok,
        failed,
        skipped,
        started_at: op.started_at,
        finished_at: op.finished_at,
        undoable,
        undo_unavailable_reason: reason,
        detail: op.detail,
    }
}

pub fn list(store: &Store, req: &HistoryListRequest) -> Result<Page<OperationSummary>, AppError> {
    let (ops, next_cursor) = store.operations_list(&req.page)??;
    let mut items = Vec::with_capacity(ops.len());
    for op in ops {
        let rows = store.journal_rows(&op.id)?;
        items.push(summarize(store, op, &rows));
    }
    Ok(Page { items, next_cursor })
}

fn error_for(code: &str) -> AppError {
    let code: ErrorCode = serde_json::from_value(serde_json::Value::String(code.to_string()))
        .unwrap_or(ErrorCode::Internal);
    let msg = match code {
        ErrorCode::PermissionDenied => "FilePorter wasn't allowed to change this file.",
        ErrorCode::FileInUse => "The file was in use or couldn't be moved to the Trash.",
        ErrorCode::NotFound => "The file wasn't there any more.",
        ErrorCode::DiskFull => "There wasn't enough space.",
        ErrorCode::Cancelled => "FilePorter closed before this file was finished.",
        _ => "This file couldn't be changed.",
    };
    AppError::new(code, msg)
}

pub fn detail(store: &Store, op_id: &str) -> Result<OperationDetail, AppError> {
    let op = store
        .operation_get(op_id)?
        .ok_or_else(|| AppError::not_found("That operation isn't in History any more."))?;
    let rows = store.journal_rows(op_id)?;
    let items = rows
        .iter()
        .map(|r| OperationItem {
            action: r.action,
            name: file_name(&r.src),
            from: r.src.clone(),
            to: r.dst.clone(),
            outcome: r.status,
            error: r.error_code.as_deref().map(error_for),
        })
        .collect();
    Ok(OperationDetail {
        summary: summarize(store, op, &rows),
        items,
    })
}
