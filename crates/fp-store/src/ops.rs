//! Plans (what the user previewed), operations (what ran) and the journal
//! (every file change, written before it happens).

use fp_core::dto::{
    ActionKind, HistoryListRequest, ItemOutcome, LifetimeTotals, OperationKind, OperationStatus,
    PageRequest, PlanKind,
};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::files::parse_cursor;
use crate::{Store, StoreResult};

fn enum_str<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn enum_parse<T: serde::de::DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(s.to_owned())).ok()
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanRecord {
    pub id: String,
    pub kind: PlanKind,
    pub created_at: String,
    pub expires_at: String,
    /// open | applied
    pub status: String,
    /// Opaque JSON owned by fp-organize.
    pub payload: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OperationRecord {
    pub id: String,
    pub plan_id: Option<String>,
    pub kind: OperationKind,
    pub title: String,
    pub status: OperationStatus,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub undo_of: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JournalRow {
    pub seq: u32,
    pub action: ActionKind,
    pub src: String,
    pub dst: Option<String>,
    pub size: u64,
    /// mtime of the file after the change (for undo safety checks).
    pub mtime: Option<String>,
    pub status: ItemOutcome,
    pub error_code: Option<String>,
}

impl JournalRow {
    /// Whether row `i` of an operation's rows (ordered by `seq`) counts as a
    /// user-visible item. Same rule as [`Store::journal_counts`].
    pub fn is_item(rows: &[JournalRow], i: usize) -> bool {
        let r = &rows[i];
        match r.action {
            ActionKind::Archive => false,
            ActionKind::Trash => !i.checked_sub(1).is_some_and(|p| {
                let p = &rows[p];
                p.seq + 1 == r.seq
                    && matches!(
                        p.action,
                        ActionKind::Move | ActionKind::Copy | ActionKind::Rename
                    )
                    && p.dst.as_deref() == Some(r.src.as_str())
            }),
            _ => true,
        }
    }
}

/// One page of operations and the cursor for the next.
pub type OpPage = (Vec<OperationRecord>, Option<String>);

const OP_COLS: &str = "id, plan_id, kind, title, status, started_at, finished_at, undo_of, detail";

fn op_from_row(r: &Row<'_>) -> rusqlite::Result<OperationRecord> {
    Ok(OperationRecord {
        id: r.get(0)?,
        plan_id: r.get(1)?,
        kind: enum_parse(&r.get::<_, String>(2)?).unwrap_or(OperationKind::Categorize),
        title: r.get(3)?,
        status: enum_parse(&r.get::<_, String>(4)?).unwrap_or(OperationStatus::Failed),
        started_at: r.get(5)?,
        finished_at: r.get(6)?,
        undo_of: r.get(7)?,
        detail: r.get(8)?,
    })
}

fn journal_from_row(r: &Row<'_>) -> rusqlite::Result<JournalRow> {
    Ok(JournalRow {
        seq: r.get(0)?,
        action: enum_parse(&r.get::<_, String>(1)?).unwrap_or(ActionKind::Move),
        src: r.get(2)?,
        dst: r.get(3)?,
        size: r.get::<_, i64>(4)? as u64,
        mtime: r.get(5)?,
        status: enum_parse(&r.get::<_, String>(6)?).unwrap_or(ItemOutcome::Failed),
        error_code: r.get(7)?,
    })
}

/// Per-operation counts (see `journal_counts`). A trash row that belongs to a
/// Replace (it directly follows the move/copy/rename whose destination it
/// cleared) and `archive` rows aren't counted as items; every other row is.
/// Pruned operations keep these (with `done_rows` 0) in
/// `operations.pruned_totals`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct JournalCounts {
    pub items: u32,
    pub succeeded: u32,
    pub failed: u32,
    pub skipped: u32,
    /// Rows of any action still `done` (what an undo would reverse).
    pub done_rows: u32,
}

/// What a pruned operation keeps: its counts and its part of the lifetime
/// totals.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PrunedTotals {
    counts: JournalCounts,
    duplicates_removed: u32,
    files_organised: u32,
}

/// A trash row that made room for a Replace: the change just before it put
/// a file where this one was. `j` is the trash row.
const REPLACE_TRASH: &str = "EXISTS (SELECT 1 FROM journal c WHERE c.operation_id = j.operation_id
    AND c.seq = j.seq - 1 AND c.action <> 'trash' AND c.dst_path = j.src_path)";

/// Lifetime contributions of journal rows, grouped by operation (`j`
/// joined to `o`). Undone rows have status `undone` and don't count.
/// Journaled file sizes are intentionally not counted as freed bytes:
/// moving an item to Trash doesn't establish that storage was reclaimed.
fn lifetime_sql(cond: &str) -> String {
    format!(
        "SELECT
            COALESCE(SUM(o.kind = 'duplicates' AND j.status = 'done'
                AND (j.action = 'move' OR (j.action = 'trash' AND NOT {REPLACE_TRASH}))), 0),
            COALESCE(SUM(o.kind IN ('categorize', 'rule') AND j.status = 'done'
                AND j.action IN ('move', 'rename', 'copy')), 0)
         FROM journal j JOIN operations o ON o.id = j.operation_id
         WHERE o.kind NOT IN ('undo', 'scan') AND {cond}"
    )
}

fn journal_counts_for(conn: &rusqlite::Connection, op: &str) -> StoreResult<JournalCounts> {
    Ok(conn.query_row(
        "WITH j AS (
            SELECT j.status,
                   NOT (j.action = 'archive'
                        OR (j.action = 'trash' AND EXISTS (
                            SELECT 1 FROM journal p
                             WHERE p.operation_id = j.operation_id AND p.seq = j.seq - 1
                               AND p.action IN ('move', 'copy', 'rename')
                               AND p.dst_path = j.src_path))) AS item
              FROM journal j WHERE j.operation_id = ?1)
         SELECT
            COALESCE(SUM(item), 0),
            COALESCE(SUM(item AND status IN ('done', 'undone')), 0),
            COALESCE(SUM(item AND status = 'failed'), 0),
            COALESCE(SUM(item AND status = 'skipped'), 0),
            COALESCE(SUM(status = 'done'), 0)
         FROM j",
        params![op],
        |r| {
            Ok(JournalCounts {
                items: r.get(0)?,
                succeeded: r.get(1)?,
                failed: r.get(2)?,
                skipped: r.get(3)?,
                done_rows: r.get(4)?,
            })
        },
    )?)
}

/// `%` and `_` match themselves in a LIKE with `ESCAPE '\\'`.
fn like_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for ch in s.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

impl Store {
    // ---------------------------------------------------------------- plans

    pub fn plan_insert(&self, p: &PlanRecord) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO plans(id, kind, created_at, expires_at, status, payload) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![p.id, enum_str(&p.kind), p.created_at, p.expires_at, p.status, p.payload],
        )?;
        Ok(())
    }

    pub fn plan_get(&self, id: &str) -> StoreResult<Option<PlanRecord>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT id, kind, created_at, expires_at, status, payload FROM plans WHERE id = ?1",
                params![id],
                |r| {
                    Ok(PlanRecord {
                        id: r.get(0)?,
                        kind: enum_parse(&r.get::<_, String>(1)?).unwrap_or(PlanKind::Categorize),
                        created_at: r.get(2)?,
                        expires_at: r.get(3)?,
                        status: r.get(4)?,
                        payload: r.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    /// Replace an open plan's payload (it gained a field after saving).
    pub fn plan_update_payload(&self, id: &str, payload: &str) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE plans SET payload = ?2 WHERE id = ?1 AND status = 'open'",
            params![id, payload],
        )?;
        Ok(())
    }

    /// Mark a plan expired (a newer automatic suggestion replaced it).
    pub fn plan_expire(&self, id: &str) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE plans SET status = 'expired' WHERE id = ?1 AND status = 'open'",
            params![id],
        )?;
        Ok(())
    }

    /// Mark a plan applied. Returns false if it wasn't open (already applied
    /// by a double click, say), so it can't run twice.
    pub fn plan_take(&self, id: &str) -> StoreResult<bool> {
        Ok(self.conn().execute(
            "UPDATE plans SET status = 'applied' WHERE id = ?1 AND status = 'open'",
            params![id],
        )? == 1)
    }

    /// Drop expired, unapplied plans.
    pub fn plans_prune(&self, now: &str) -> StoreResult<usize> {
        Ok(self.conn().execute(
            "DELETE FROM plans WHERE status = 'open' AND expires_at < ?1
               AND id NOT IN (SELECT plan_id FROM operations WHERE plan_id IS NOT NULL)",
            params![now],
        )?)
    }

    // ----------------------------------------------------------- operations

    pub fn operation_insert(&self, o: &OperationRecord) -> StoreResult<()> {
        self.conn().execute(
            &format!(
                "INSERT INTO operations({OP_COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"
            ),
            params![
                o.id,
                o.plan_id,
                enum_str(&o.kind),
                o.title,
                enum_str(&o.status),
                o.started_at,
                o.finished_at,
                o.undo_of,
                o.detail
            ],
        )?;
        Ok(())
    }

    pub fn operation_finish(
        &self,
        id: &str,
        status: OperationStatus,
        detail: &str,
    ) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE operations SET status = ?2, detail = ?3, finished_at = ?4 WHERE id = ?1",
            params![id, enum_str(&status), detail, fp_core::time::now()],
        )?;
        Ok(())
    }

    /// Set status only (e.g. `undone` after a successful undo).
    pub fn operation_set_status(&self, id: &str, status: OperationStatus) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE operations SET status = ?2 WHERE id = ?1",
            params![id, enum_str(&status)],
        )?;
        Ok(())
    }

    pub fn operation_get(&self, id: &str) -> StoreResult<Option<OperationRecord>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {OP_COLS} FROM operations WHERE id = ?1"),
                params![id],
                op_from_row,
            )
            .optional()?)
    }

    /// File-changing operations, newest first (scans aren't listed).
    pub fn operations_list(
        &self,
        page: &PageRequest,
    ) -> StoreResult<Result<OpPage, fp_core::AppError>> {
        self.operations_filtered(&HistoryListRequest {
            page: page.clone(),
            ..Default::default()
        })
    }

    /// `operations_list` with History's filters (all optional, combined).
    pub fn operations_filtered(
        &self,
        req: &HistoryListRequest,
    ) -> StoreResult<Result<OpPage, fp_core::AppError>> {
        let page = &req.page;
        let offset = match parse_cursor(page.cursor.as_deref()) {
            Ok(o) => o,
            Err(e) => return Ok(Err(e)),
        };
        for t in [&req.from, &req.to].into_iter().flatten() {
            if fp_core::time::parse(t).is_none() {
                return Ok(Err(fp_core::AppError::invalid_input(
                    "Dates must look like 2026-03-01T00:00:00Z.",
                )));
            }
        }
        let limit = page.limit.unwrap_or(50).clamp(1, 500);
        let mut cond = vec!["kind != 'scan'".to_string()];
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        let mut arg = |sql: &str, v: String, cond: &mut Vec<String>| {
            args.push(v.into());
            cond.push(sql.replace('?', &format!("?{}", args.len())));
        };
        if let Some(k) = &req.kind {
            arg("kind = ?", enum_str(k), &mut cond);
        }
        if let Some(st) = &req.status {
            arg("status = ?", enum_str(st), &mut cond);
        }
        // Timestamps are all UTC RFC 3339 with whole seconds, so text order
        // is time order; normalise the bounds the same way.
        let norm = |t: &str| fp_core::time::parse(t).map(fp_core::time::to_rfc3339);
        if let Some(t) = req.from.as_deref().and_then(norm) {
            arg("started_at >= ?", t, &mut cond);
        }
        if let Some(t) = req.to.as_deref().and_then(norm) {
            arg("started_at < ?", t, &mut cond);
        }
        if let Some(q) = req
            .query
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
        {
            arg(
                "title LIKE ? ESCAPE '\\'",
                format!("%{}%", like_escape(q)),
                &mut cond,
            );
        }
        args.push((limit as i64 + 1).into());
        args.push((offset as i64).into());
        let n = args.len();
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {OP_COLS} FROM operations WHERE {}
             ORDER BY started_at DESC, rowid DESC LIMIT ?{} OFFSET ?{}",
            cond.join(" AND "),
            n - 1,
            n
        ))?;
        let mut items = stmt
            .query_map(rusqlite::params_from_iter(args), op_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        let next_cursor = (items.len() > limit as usize).then(|| {
            items.truncate(limit as usize);
            format!("o{}", offset + limit)
        });
        Ok(Ok((items, next_cursor)))
    }

    // -------------------------------------------------------------- journal

    /// Record a change before making it (status `pending`).
    pub fn journal_begin(&self, op: &str, row: &JournalRow) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO journal(operation_id, seq, action, src_path, dst_path, size_bytes, mtime, status, error_code)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                op,
                row.seq,
                enum_str(&row.action),
                row.src,
                row.dst,
                row.size as i64,
                row.mtime,
                enum_str(&row.status),
                row.error_code
            ],
        )?;
        Ok(())
    }

    /// Record the outcome (and the final destination, which may differ from
    /// the planned one after a Keep both rename).
    pub fn journal_end(
        &self,
        op: &str,
        seq: u32,
        status: ItemOutcome,
        dst: Option<&str>,
        mtime: Option<&str>,
        error_code: Option<&str>,
    ) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE journal SET status = ?3, dst_path = COALESCE(?4, dst_path),
               mtime = COALESCE(?5, mtime), error_code = ?6
             WHERE operation_id = ?1 AND seq = ?2",
            params![op, seq, enum_str(&status), dst, mtime, error_code],
        )?;
        Ok(())
    }

    /// Record a row's final size (an archive's zip is only known once
    /// written).
    pub fn journal_set_size(&self, op: &str, seq: u32, size: u64) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE journal SET size_bytes = ?3 WHERE operation_id = ?1 AND seq = ?2",
            params![op, seq, size as i64],
        )?;
        Ok(())
    }

    /// One journal row by `seq`.
    pub fn journal_row(&self, op: &str, seq: u32) -> StoreResult<Option<JournalRow>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT seq, action, src_path, dst_path, size_bytes, mtime, status, error_code
                 FROM journal WHERE operation_id = ?1 AND seq = ?2",
                params![op, seq],
                journal_from_row,
            )
            .optional()?)
    }

    pub fn journal_rows(&self, op: &str) -> StoreResult<Vec<JournalRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT seq, action, src_path, dst_path, size_bytes, mtime, status, error_code
             FROM journal WHERE operation_id = ?1 ORDER BY seq",
        )?;
        let rows = stmt
            .query_map(params![op], journal_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// One page of an operation's journal, in order.
    pub fn journal_page(&self, op: &str, offset: u32, limit: u32) -> StoreResult<Vec<JournalRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT seq, action, src_path, dst_path, size_bytes, mtime, status, error_code
             FROM journal WHERE operation_id = ?1 ORDER BY seq LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt
            .query_map(params![op, limit, offset], journal_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Counts for an operation's summary, without loading its rows. A
    /// pruned operation answers from the counts it kept.
    pub fn journal_counts(&self, op: &str) -> StoreResult<JournalCounts> {
        if let Some(t) = self.pruned_totals(op)? {
            return Ok(t.counts);
        }
        journal_counts_for(&self.conn(), op)
    }

    fn pruned_totals(&self, op: &str) -> StoreResult<Option<PrunedTotals>> {
        let raw: Option<String> = self
            .conn()
            .query_row(
                "SELECT pruned_totals FROM operations WHERE id = ?1 AND pruned_at IS NOT NULL",
                params![op],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(raw.map(|r| serde_json::from_str(&r).unwrap_or_default()))
    }

    /// Whether History clean-up removed this operation's journal.
    pub fn operation_pruned(&self, op: &str) -> StoreResult<bool> {
        Ok(self
            .conn()
            .query_row(
                "SELECT pruned_at IS NOT NULL FROM operations WHERE id = ?1",
                params![op],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// Mark these rows of an operation `undone` (they were put back).
    pub fn journal_mark_undone(&self, op: &str, seqs: &[u32]) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE journal SET status = 'undone' WHERE operation_id = ?1 AND seq = ?2 AND status = 'done'",
            )?;
            for s in seqs {
                stmt.execute(params![op, s])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Remove the journal of finished operations that started before
    /// `cutoff`, keeping their counts. Undo of those is no longer possible.
    /// Returns how many operations were pruned.
    pub fn history_prune(&self, cutoff: &str) -> StoreResult<u32> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT id FROM operations WHERE pruned_at IS NULL AND kind != 'scan'
                   AND status != 'running' AND started_at < ?1",
            )?;
            let rows = stmt
                .query_map(params![cutoff], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        let now = fp_core::time::now();
        for id in &ids {
            let mut counts = journal_counts_for(&tx, &id)?;
            counts.done_rows = 0;
            let (dups, organised): (i64, i64) =
                tx.query_row(&lifetime_sql("o.id = ?1"), params![id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            let kept = PrunedTotals {
                counts,
                duplicates_removed: dups.clamp(0, u32::MAX as i64) as u32,
                files_organised: organised.clamp(0, u32::MAX as i64) as u32,
            };
            tx.execute(
                "UPDATE operations SET pruned_at = ?2, pruned_totals = ?3 WHERE id = ?1",
                params![id, now, serde_json::to_string(&kept).unwrap_or_default()],
            )?;
            tx.execute("DELETE FROM journal WHERE operation_id = ?1", params![id])?;
        }
        tx.commit()?;
        drop(conn);
        if !ids.is_empty() {
            self.compact();
        }
        Ok(ids.len() as u32)
    }

    /// Reclaimed bytes are reported only when operation-attributable data is
    /// available; the current journal doesn't record such a measurement.
    pub fn lifetime_totals(&self) -> StoreResult<LifetimeTotals> {
        let conn = self.conn();
        let (dups, organised): (i64, i64) =
            conn.query_row(&lifetime_sql("o.pruned_at IS NULL"), [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let mut t = LifetimeTotals {
            // The current journal has no operation-attributable reclaimed-byte
            // measurement. In particular, Trash row sizes are not free space.
            bytes_freed: None,
            duplicates_removed: dups.clamp(0, u32::MAX as i64) as u32,
            files_organised: organised.clamp(0, u32::MAX as i64) as u32,
        };
        let mut stmt = conn.prepare(
            "SELECT pruned_totals FROM operations WHERE pruned_at IS NOT NULL
               AND kind NOT IN ('undo', 'scan') AND pruned_totals IS NOT NULL",
        )?;
        let kept = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for raw in kept {
            let p: PrunedTotals = serde_json::from_str(&raw).unwrap_or_default();
            t.duplicates_removed = t.duplicates_removed.saturating_add(p.duplicates_removed);
            t.files_organised = t.files_organised.saturating_add(p.files_organised);
        }
        Ok(t)
    }

    /// Operations left `running` by a crash or forced quit, with their
    /// journal rows still `pending`.
    pub fn operations_interrupted(&self) -> StoreResult<Vec<OperationRecord>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {OP_COLS} FROM operations WHERE status = 'running' AND kind != 'scan'"
        ))?;
        let rows = stmt
            .query_map([], op_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(id: &str, at: &str) -> OperationRecord {
        OperationRecord {
            id: id.into(),
            plan_id: None,
            kind: OperationKind::Categorize,
            title: "Organize".into(),
            status: OperationStatus::Running,
            started_at: at.into(),
            finished_at: None,
            undo_of: None,
            detail: String::new(),
        }
    }

    #[test]
    fn plans_ops_and_journal_round_trip() {
        let s = Store::open_in_memory().unwrap();
        let plan = PlanRecord {
            id: "plan-1".into(),
            kind: PlanKind::Categorize,
            created_at: "2026-01-01T00:00:00Z".into(),
            expires_at: "2026-01-01T00:30:00Z".into(),
            status: "open".into(),
            payload: "{}".into(),
        };
        s.plan_insert(&plan).unwrap();
        assert!(s.plan_take("plan-1").unwrap());
        assert!(!s.plan_take("plan-1").unwrap(), "a plan applies once");

        s.operation_insert(&op("op-a", "2026-01-01T00:00:00Z"))
            .unwrap();
        s.operation_insert(&op("op-b", "2026-01-01T00:00:00Z"))
            .unwrap();
        let row = JournalRow {
            seq: 0,
            action: ActionKind::Move,
            src: "/a/x".into(),
            dst: Some("/a/Documents/x".into()),
            size: 5,
            mtime: None,
            status: ItemOutcome::Pending,
            error_code: None,
        };
        s.journal_begin("op-a", &row).unwrap();
        assert_eq!(s.operations_interrupted().unwrap().len(), 2);
        s.journal_end(
            "op-a",
            0,
            ItemOutcome::Done,
            Some("/a/Documents/x (2)"),
            Some("t"),
            None,
        )
        .unwrap();
        let rows = s.journal_rows("op-a").unwrap();
        assert_eq!(rows[0].status, ItemOutcome::Done);
        assert_eq!(rows[0].dst.as_deref(), Some("/a/Documents/x (2)"));

        s.operation_finish("op-a", OperationStatus::Completed, "1 moved.")
            .unwrap();
        let list = s.operations_list(&PageRequest::default()).unwrap().unwrap();
        assert_eq!(list.0[0].id, "op-b", "same second: newest insert first");
        assert_eq!(s.operation_get("op-a").unwrap().unwrap().detail, "1 moved.");
    }

    fn row(seq: u32, action: ActionKind, src: &str, dst: Option<&str>, size: u64) -> JournalRow {
        JournalRow {
            seq,
            action,
            src: src.into(),
            dst: dst.map(Into::into),
            size,
            mtime: None,
            status: ItemOutcome::Done,
            error_code: None,
        }
    }

    #[test]
    fn filters_prune_and_lifetime_totals() {
        let s = Store::open_in_memory().unwrap();
        let mut a = op("op-old", "2026-01-01T00:00:00Z");
        a.title = "Organize Downloads".into();
        a.status = OperationStatus::Completed;
        s.operation_insert(&a).unwrap();
        // Move, then a Replace (move + trash of what was there).
        s.journal_begin(
            "op-old",
            &row(0, ActionKind::Move, "/d/a", Some("/d/Documents/a"), 10),
        )
        .unwrap();
        s.journal_begin(
            "op-old",
            &row(1, ActionKind::Move, "/d/b", Some("/d/Documents/b"), 20),
        )
        .unwrap();
        s.journal_begin(
            "op-old",
            &row(2, ActionKind::Trash, "/d/Documents/b", None, 7),
        )
        .unwrap();
        let mut d = op("op-dup", "2026-02-01T00:00:00Z");
        d.kind = OperationKind::Duplicates;
        d.title = "Remove 2 duplicates (50%_off)".into();
        d.status = OperationStatus::Completed;
        s.operation_insert(&d).unwrap();
        s.journal_begin(
            "op-dup",
            &row(0, ActionKind::Trash, "/d/x copy", Some("/T/x"), 100),
        )
        .unwrap();
        s.journal_begin(
            "op-dup",
            &row(1, ActionKind::Trash, "/d/y copy", Some("/T/y"), 50),
        )
        .unwrap();
        s.journal_mark_undone("op-dup", &[1]).unwrap();

        let filtered = |req: HistoryListRequest| {
            s.operations_filtered(&req)
                .unwrap()
                .unwrap()
                .0
                .into_iter()
                .map(|o| o.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            filtered(HistoryListRequest {
                kind: Some(OperationKind::Duplicates),
                ..Default::default()
            }),
            ["op-dup"]
        );
        assert_eq!(
            filtered(HistoryListRequest {
                query: Some("downloads".into()),
                ..Default::default()
            }),
            ["op-old"],
            "case-insensitive title search"
        );
        assert_eq!(
            filtered(HistoryListRequest {
                query: Some("50%_".into()),
                ..Default::default()
            }),
            ["op-dup"],
            "% and _ are literal"
        );
        assert_eq!(
            filtered(HistoryListRequest {
                from: Some("2026-01-15T00:00:00Z".into()),
                to: Some("2026-03-01T00:00:00+01:00".into()),
                status: Some(OperationStatus::Completed),
                ..Default::default()
            }),
            ["op-dup"]
        );
        assert!(s
            .operations_filtered(&HistoryListRequest {
                from: Some("yesterday".into()),
                ..Default::default()
            })
            .unwrap()
            .is_err());

        let before = s.lifetime_totals().unwrap();
        assert_eq!(
            before,
            LifetimeTotals {
                bytes_freed: None,
                duplicates_removed: 1,
                files_organised: 2,
            },
            "journal sizes are not evidence of reclaimed bytes"
        );
        let counts = s.journal_counts("op-old").unwrap();
        assert_eq!(
            (counts.items, counts.succeeded, counts.done_rows),
            (2, 2, 3)
        );

        assert_eq!(s.history_prune("2026-01-15T00:00:00Z").unwrap(), 1);
        assert!(s.operation_pruned("op-old").unwrap());
        assert!(!s.operation_pruned("op-dup").unwrap());
        assert!(s.journal_rows("op-old").unwrap().is_empty());
        let kept = s.journal_counts("op-old").unwrap();
        assert_eq!((kept.items, kept.succeeded, kept.done_rows), (2, 2, 0));
        assert_eq!(
            s.lifetime_totals().unwrap(),
            before,
            "pruning keeps the totals"
        );
        s.conn()
            .execute(
                "UPDATE operations SET pruned_totals = ?2 WHERE id = ?1",
                params![
                    "op-old",
                    serde_json::json!({
                        "counts": kept,
                        "bytesFreed": 107,
                        "duplicatesRemoved": 0,
                        "filesOrganised": 0
                    })
                    .to_string()
                ],
            )
            .unwrap();
        assert_eq!(
            s.lifetime_totals().unwrap().bytes_freed,
            None,
            "legacy Trash-size estimates are not reported as freed bytes"
        );
        assert_eq!(s.history_prune("2026-01-15T00:00:00Z").unwrap(), 0);
    }

    #[test]
    fn counts_trash_only_ops_and_skip_replace_trash() {
        let s = Store::open_in_memory().unwrap();
        let row = |seq, action, src: &str, dst: Option<&str>, status| JournalRow {
            seq,
            action,
            src: src.into(),
            dst: dst.map(Into::into),
            size: 1,
            mtime: None,
            status,
            error_code: None,
        };
        // Duplicates sent to the Trash: every row is an item.
        let mut trash_op = op("op-t", "2026-01-01T00:00:00Z");
        trash_op.status = OperationStatus::Completed;
        s.operation_insert(&trash_op).unwrap();
        for (i, st) in [ItemOutcome::Done, ItemOutcome::Done, ItemOutcome::Failed]
            .into_iter()
            .enumerate()
        {
            s.journal_begin(
                "op-t",
                &row(i as u32, ActionKind::Trash, &format!("/d/{i}"), None, st),
            )
            .unwrap();
        }
        let c = s.journal_counts("op-t").unwrap();
        assert_eq!((c.items, c.succeeded, c.failed), (3, 2, 1));

        // A Replace: the trash row that cleared the destination isn't an item,
        // but a later unrelated trash row is.
        let mut replace_op = op("op-r", "2026-01-01T00:00:00Z");
        replace_op.status = OperationStatus::Completed;
        s.operation_insert(&replace_op).unwrap();
        let rows = [
            row(0, ActionKind::Move, "/a/x", Some("/b/x"), ItemOutcome::Done),
            row(1, ActionKind::Trash, "/b/x", None, ItemOutcome::Done),
            row(2, ActionKind::Trash, "/a/y", None, ItemOutcome::Done),
            row(
                3,
                ActionKind::Archive,
                "/a/z",
                Some("/a/z.zip"),
                ItemOutcome::Done,
            ),
        ];
        for r in &rows {
            s.journal_begin("op-r", r).unwrap();
        }
        let c = s.journal_counts("op-r").unwrap();
        assert_eq!((c.items, c.succeeded, c.done_rows), (2, 2, 4));
        let items: Vec<_> = (0..rows.len())
            .filter(|&i| JournalRow::is_item(&rows, i))
            .collect();
        assert_eq!(items, [0, 2], "Rust rule matches the SQL one");

        assert_eq!(s.history_prune("2026-01-02T00:00:00Z").unwrap(), 2);
        assert_eq!(
            s.journal_counts("op-t").unwrap(),
            JournalCounts {
                items: 3,
                succeeded: 2,
                failed: 1,
                skipped: 0,
                done_rows: 0,
            },
            "pruning preserves standalone Trash rows in History counts"
        );
        assert_eq!(
            s.journal_counts("op-r").unwrap(),
            JournalCounts {
                items: 2,
                succeeded: 2,
                failed: 0,
                skipped: 0,
                done_rows: 0,
            },
            "pruning excludes Replace Trash and archive rows just like live counts"
        );
    }
}
