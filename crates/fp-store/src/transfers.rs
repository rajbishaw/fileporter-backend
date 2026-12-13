//! Transfer history (Transfers & Inbox), both directions.

use fp_core::dto::{
    InterruptReason, Page, PageRequest, TransferDirection, TransferState, TransferSummary,
};
use fp_core::{AppError, ErrorCode};
use rusqlite::{params, OptionalExtension, Row};

use crate::files::parse_cursor;
use crate::{Store, StoreResult};

pub(crate) fn enum_str<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub(crate) fn enum_parse<T: serde::de::DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(s.to_owned())).ok()
}

pub fn is_terminal(s: TransferState) -> bool {
    matches!(
        s,
        TransferState::Completed
            | TransferState::Failed
            | TransferState::Cancelled
            | TransferState::Declined
    )
}

const COLS: &str = "id, direction, device_id, device_name, title, state, file_count, total_bytes,
                    verified, started_at, finished_at, error_code, error_message, interrupt_reason";

fn from_row(r: &Row<'_>) -> rusqlite::Result<TransferSummary> {
    let code: Option<String> = r.get(11)?;
    let message: Option<String> = r.get(12)?;
    let error = code.and_then(|c| enum_parse::<ErrorCode>(&c)).map(|code| {
        AppError::new(
            code,
            message.unwrap_or_else(|| "The transfer didn't finish.".into()),
        )
    });
    Ok(TransferSummary {
        transfer_id: r.get(0)?,
        direction: enum_parse(&r.get::<_, String>(1)?).unwrap_or(TransferDirection::Sent),
        device_id: r.get(2)?,
        device_name: r.get(3)?,
        title: r.get(4)?,
        state: enum_parse(&r.get::<_, String>(5)?).unwrap_or(TransferState::Failed),
        file_count: r.get(6)?,
        total_bytes: r.get::<_, i64>(7)? as u64,
        verified: r.get(8)?,
        started_at: r.get(9)?,
        finished_at: r.get(10)?,
        error,
        reason: r
            .get::<_, Option<String>>(13)?
            .and_then(|s| enum_parse::<InterruptReason>(&s)),
    })
}

impl Store {
    pub fn transfer_insert(&self, t: &TransferSummary) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO transfers(id, direction, device_id, device_name, title, state, file_count,
               total_bytes, verified, started_at, finished_at, error_code, error_message)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                t.transfer_id,
                enum_str(&t.direction),
                t.device_id,
                t.device_name,
                t.title,
                enum_str(&t.state),
                t.file_count,
                t.total_bytes as i64,
                t.verified,
                t.started_at,
                t.finished_at,
                t.error.as_ref().map(|e| e.code.as_str()),
                t.error.as_ref().map(|e| e.message.clone()),
            ],
        )?;
        Ok(())
    }

    /// Move a transfer to a new state. Terminal states also set `finished_at`.
    pub fn transfer_set_state(
        &self,
        id: &str,
        state: TransferState,
        verified: bool,
        error: Option<&AppError>,
    ) -> StoreResult<()> {
        let finished = is_terminal(state).then(fp_core::time::now);
        self.conn().execute(
            "UPDATE transfers SET state = ?2, verified = ?3, finished_at = COALESCE(?4, finished_at),
               error_code = ?5, error_message = ?6, interrupt_reason = NULL WHERE id = ?1",
            params![
                id,
                enum_str(&state),
                verified,
                finished,
                error.map(|e| e.code.as_str()),
                error.map(|e| e.message.clone()),
            ],
        )?;
        Ok(())
    }

    /// Mark a transfer interrupted (resumable), with why.
    pub fn transfer_set_interrupted(
        &self,
        id: &str,
        reason: InterruptReason,
        error: Option<&AppError>,
    ) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE transfers SET state = 'interrupted', verified = 0, interrupt_reason = ?2,
               error_code = ?3, error_message = ?4 WHERE id = ?1",
            params![
                id,
                enum_str(&reason),
                error.map(|e| e.code.as_str()),
                error.map(|e| e.message.clone()),
            ],
        )?;
        Ok(())
    }

    /// Remember what a sent transfer was built from (for Retry after restart).
    pub fn transfer_set_source(&self, id: &str, paths: &[std::path::PathBuf]) -> StoreResult<()> {
        let json = serde_json::to_string(
            &paths
                .iter()
                .map(|p| p.to_string_lossy())
                .collect::<Vec<_>>(),
        )
        .unwrap_or_else(|_| "[]".into());
        self.conn().execute(
            "UPDATE transfers SET source_paths = ?2 WHERE id = ?1",
            params![id, json],
        )?;
        Ok(())
    }

    pub fn transfer_source(&self, id: &str) -> StoreResult<Option<Vec<std::path::PathBuf>>> {
        let json: Option<String> = self
            .read()
            .query_row(
                "SELECT source_paths FROM transfers WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(json
            .and_then(|j| serde_json::from_str::<Vec<String>>(&j).ok())
            .map(|v| v.into_iter().map(std::path::PathBuf::from).collect()))
    }

    pub fn transfer_get(&self, id: &str) -> StoreResult<Option<TransferSummary>> {
        Ok(self
            .read()
            .query_row(
                &format!("SELECT {COLS} FROM transfers WHERE id = ?1"),
                params![id],
                from_row,
            )
            .optional()?)
    }

    /// Newest first.
    pub fn transfers_list(
        &self,
        page: &PageRequest,
    ) -> StoreResult<Result<Page<TransferSummary>, AppError>> {
        let offset = match parse_cursor(page.cursor.as_deref()) {
            Ok(o) => o,
            Err(e) => return Ok(Err(e)),
        };
        let limit = page.limit.unwrap_or(50).clamp(1, 500);
        let conn = self.read();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM transfers ORDER BY started_at DESC, rowid DESC LIMIT ?1 OFFSET ?2"
        ))?;
        let mut items = stmt
            .query_map(params![limit + 1, offset], from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        let next_cursor = (items.len() > limit as usize).then(|| {
            items.truncate(limit as usize);
            format!("o{}", offset + limit)
        });
        Ok(Ok(Page {
            items,
            next_cursor,
            total: None,
        }))
    }

    /// At startup: transfers that were running when the app quit. Those with
    /// resume data become `interrupted` (reason `appClosed`); the rest can't
    /// continue, so they're marked failed. Returns how many were changed.
    pub fn transfers_reconcile_interrupted(&self) -> StoreResult<usize> {
        let conn = self.conn();
        let resumable = conn.execute(
            "UPDATE transfers SET state = 'interrupted', interrupt_reason = 'appClosed',
               error_code = 'E_PEER_DISCONNECTED',
               error_message = 'FilePorter was closed before the transfer finished. It can be resumed.'
             WHERE state IN ('transferring', 'verifying', 'resuming')
               AND id IN (SELECT transfer_id FROM transfer_resume)",
            [],
        )?;
        let failed = conn.execute(
            "UPDATE transfers SET state = 'failed', finished_at = ?1, error_code = 'E_PEER_DISCONNECTED',
               error_message = 'FilePorter was closed before the transfer finished.', interrupt_reason = NULL
             WHERE state NOT IN ('completed', 'failed', 'cancelled', 'declined', 'interrupted')
                OR (state = 'interrupted' AND id NOT IN (SELECT transfer_id FROM transfer_resume))",
            params![fp_core::time::now()],
        )?;
        Ok(resumable + failed)
    }
}

/// One recorded file of a transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferItemRow {
    /// `item-<n>`.
    pub item_id: String,
    pub seq: u32,
    pub rel_path: String,
    pub size: u64,
    /// The source file (sent) or the saved file (received), when recorded.
    pub local_path: Option<std::path::PathBuf>,
    /// Folder `rel_path` starts from on this computer, when recorded.
    pub base_dir: Option<std::path::PathBuf>,
}

fn item_from_row(r: &Row<'_>) -> rusqlite::Result<TransferItemRow> {
    let key: String = r.get(0)?;
    Ok(TransferItemRow {
        item_id: key
            .rsplit_once('/')
            .map_or(key.clone(), |(_, i)| i.to_string()),
        seq: r.get(1)?,
        rel_path: r.get(2)?,
        size: r.get::<_, i64>(3)? as u64,
        local_path: r.get::<_, Option<String>>(4)?.map(Into::into),
        base_dir: r.get::<_, Option<String>>(5)?.map(Into::into),
    })
}

const ITEM_COLS: &str = "id, seq, rel_path, size_bytes, local_path, base_dir";

impl Store {
    /// Record (or update) one file of a transfer. Called by sharing when a
    /// send starts (source path) and after a received file is committed
    /// (final path).
    pub fn transfer_item_record(
        &self,
        transfer_id: &str,
        item: &TransferItemRow,
        state: &str,
    ) -> StoreResult<()> {
        let path =
            |p: &Option<std::path::PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
        self.conn().execute(
            "INSERT INTO transfer_items(id, transfer_id, seq, rel_path, size_bytes, state, local_path, base_dir)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET rel_path = excluded.rel_path, size_bytes = excluded.size_bytes,
               state = excluded.state,
               local_path = COALESCE(excluded.local_path, local_path),
               base_dir = COALESCE(excluded.base_dir, base_dir)",
            params![
                format!("{transfer_id}/{}", item.item_id),
                transfer_id,
                item.seq,
                item.rel_path,
                item.size as i64,
                state,
                path(&item.local_path),
                path(&item.base_dir),
            ],
        )?;
        Ok(())
    }

    /// Record (or update) many files of a transfer in one transaction, as
    /// [`Store::transfer_item_record`] does for one. Sharing batches its
    /// per-file rows through this.
    pub fn transfer_items_record_many(
        &self,
        transfer_id: &str,
        items: &[TransferItemRow],
        state: &str,
    ) -> StoreResult<()> {
        if items.is_empty() {
            return Ok(());
        }
        let path =
            |p: &Option<std::path::PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO transfer_items(id, transfer_id, seq, rel_path, size_bytes, state, local_path, base_dir)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(id) DO UPDATE SET rel_path = excluded.rel_path, size_bytes = excluded.size_bytes,
                   state = excluded.state,
                   local_path = COALESCE(excluded.local_path, local_path),
                   base_dir = COALESCE(excluded.base_dir, base_dir)",
            )?;
            for item in items {
                stmt.execute(params![
                    format!("{transfer_id}/{}", item.item_id),
                    transfer_id,
                    item.seq,
                    item.rel_path,
                    item.size as i64,
                    state,
                    path(&item.local_path),
                    path(&item.base_dir),
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// One page of a transfer's recorded files, in item order, and the total.
    pub fn transfer_items_page(
        &self,
        transfer_id: &str,
        offset: u32,
        limit: u32,
    ) -> StoreResult<(Vec<TransferItemRow>, u32)> {
        let conn = self.read();
        let total: u32 = conn.query_row(
            "SELECT COUNT(*) FROM transfer_items WHERE transfer_id = ?1",
            params![transfer_id],
            |r| r.get(0),
        )?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {ITEM_COLS} FROM transfer_items WHERE transfer_id = ?1
             ORDER BY seq, id LIMIT ?2 OFFSET ?3"
        ))?;
        let rows = stmt
            .query_map(params![transfer_id, limit, offset], item_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok((rows, total))
    }

    pub fn transfer_item_get(
        &self,
        transfer_id: &str,
        item_id: &str,
    ) -> StoreResult<Option<TransferItemRow>> {
        Ok(self
            .read()
            .query_row(
                &format!(
                    "SELECT {ITEM_COLS} FROM transfer_items WHERE id = ?1 AND transfer_id = ?2"
                ),
                params![format!("{transfer_id}/{item_id}"), transfer_id],
                item_from_row,
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str, at: &str) -> TransferSummary {
        TransferSummary {
            transfer_id: id.into(),
            direction: TransferDirection::Received,
            device_id: "d".into(),
            device_name: "Desk PC".into(),
            title: "notes.txt".into(),
            file_count: 1,
            total_bytes: 5_000_000_000,
            state: TransferState::AwaitingApproval,
            verified: false,
            started_at: at.into(),
            finished_at: None,
            error: None,
            reason: None,
        }
    }

    #[test]
    fn insert_state_list_reconcile() {
        let s = Store::open_in_memory().unwrap();
        s.transfer_insert(&t("a", "2026-01-01T00:00:00Z")).unwrap();
        s.transfer_insert(&t("b", "2026-01-02T00:00:00Z")).unwrap();
        s.transfer_insert(&t("c", "2026-01-03T00:00:00Z")).unwrap();

        let err = AppError::new(ErrorCode::IntegrityFailed, "1 file was damaged.");
        s.transfer_set_state("a", TransferState::Failed, false, Some(&err))
            .unwrap();
        let a = s.transfer_get("a").unwrap().unwrap();
        assert_eq!(a.state, TransferState::Failed);
        assert_eq!(a.error.unwrap().message, "1 file was damaged.");
        assert!(a.finished_at.is_some());
        assert_eq!(a.total_bytes, 5_000_000_000);

        s.transfer_set_state("b", TransferState::Completed, true, None)
            .unwrap();
        assert!(s.transfer_get("b").unwrap().unwrap().verified);

        let p1 = s
            .transfers_list(&PageRequest {
                cursor: None,
                limit: Some(2),
            })
            .unwrap()
            .unwrap();
        assert_eq!(
            p1.items
                .iter()
                .map(|t| t.transfer_id.as_str())
                .collect::<Vec<_>>(),
            ["c", "b"]
        );
        let p2 = s
            .transfers_list(&PageRequest {
                cursor: p1.next_cursor,
                limit: Some(2),
            })
            .unwrap()
            .unwrap();
        assert_eq!(p2.items[0].transfer_id, "a");
        assert!(p2.next_cursor.is_none());

        assert_eq!(s.transfers_reconcile_interrupted().unwrap(), 1);
        let c = s.transfer_get("c").unwrap().unwrap();
        assert_eq!(c.state, TransferState::Failed);
        assert_eq!(c.error.unwrap().code, ErrorCode::PeerDisconnected);
    }
    #[test]
    fn items_record_page_and_get() {
        let s = Store::open_in_memory().unwrap();
        s.transfer_insert(&t("a", "2026-01-01T00:00:00Z")).unwrap();
        for n in [10u32, 2, 1] {
            let it = TransferItemRow {
                item_id: format!("item-{n}"),
                seq: n,
                rel_path: format!("Photos/{n}.jpg"),
                size: u64::from(n),
                local_path: None,
                base_dir: None,
            };
            s.transfer_item_record("a", &it, "pending").unwrap();
        }
        // Receive commit fills in the saved path; a later update without a
        // path keeps it.
        let mut it = s.transfer_item_get("a", "item-2").unwrap().unwrap();
        it.local_path = Some("/r/Photos/2.jpg".into());
        s.transfer_item_record("a", &it, "done").unwrap();
        it.local_path = None;
        s.transfer_item_record("a", &it, "done").unwrap();
        let got = s.transfer_item_get("a", "item-2").unwrap().unwrap();
        assert_eq!(
            got.local_path.as_deref(),
            Some(std::path::Path::new("/r/Photos/2.jpg"))
        );
        let (rows, total) = s.transfer_items_page("a", 0, 2).unwrap();
        assert_eq!(total, 3);
        assert_eq!(
            rows.iter().map(|r| r.item_id.as_str()).collect::<Vec<_>>(),
            ["item-1", "item-2"],
            "numeric order, not text order"
        );
        assert_eq!(
            s.transfer_items_page("a", 2, 2).unwrap().0[0].item_id,
            "item-10"
        );
        assert!(s.transfer_item_get("b", "item-2").unwrap().is_none());
    }

    #[test]
    fn many_items_in_one_transaction() {
        let s = Store::open_in_memory().unwrap();
        s.transfer_insert(&t("m", "2026-01-01T00:00:00Z")).unwrap();
        let rows: Vec<TransferItemRow> = (0..1000u32)
            .map(|n| TransferItemRow {
                item_id: format!("item-{n}"),
                seq: n,
                rel_path: format!("d/{n}.txt"),
                size: 1,
                local_path: None,
                base_dir: Some("/r".into()),
            })
            .collect();
        s.transfer_items_record_many("m", &rows, "pending").unwrap();
        s.transfer_items_record_many("m", &[], "done").unwrap();
        // Updating keeps the earlier path, as one at a time does.
        let mut later = rows[5].clone();
        later.base_dir = None;
        later.local_path = Some("/r/d/5.txt".into());
        s.transfer_items_record_many("m", &[later], "done").unwrap();
        let (_, total) = s.transfer_items_page("m", 0, 1).unwrap();
        assert_eq!(total, 1000);
        let got = s.transfer_item_get("m", "item-5").unwrap().unwrap();
        assert_eq!(got.base_dir.as_deref(), Some(std::path::Path::new("/r")));
        assert_eq!(
            got.local_path.as_deref(),
            Some(std::path::Path::new("/r/d/5.txt"))
        );
    }

    #[test]
    fn interrupted_with_resume_data_survives_a_restart() {
        use crate::resume::{ResumeRecord, ResumeRole};
        let s = Store::open_in_memory().unwrap();
        s.transfer_insert(&t("r", "2026-01-01T00:00:00Z")).unwrap();
        s.transfer_insert(&t("x", "2026-01-02T00:00:00Z")).unwrap();
        for id in ["r", "x"] {
            s.transfer_set_state(id, TransferState::Transferring, false, None)
                .unwrap();
        }
        s.resume_put(&ResumeRecord {
            transfer_id: "r".into(),
            role: ResumeRole::Receiver,
            manifest: "{}".into(),
            current_file: None,
            current_offset: 0,
            approved_at: None,
            updated_at: "2026-01-01T00:00:00Z".into(),
        })
        .unwrap();
        assert_eq!(s.transfers_reconcile_interrupted().unwrap(), 2);
        let r = s.transfer_get("r").unwrap().unwrap();
        assert_eq!(r.state, TransferState::Interrupted);
        assert_eq!(r.reason, Some(InterruptReason::AppClosed));
        assert_eq!(
            s.transfer_get("x").unwrap().unwrap().state,
            TransferState::Failed
        );
        // Back to a normal state clears the reason.
        s.transfer_set_state("r", TransferState::Resuming, false, None)
            .unwrap();
        assert_eq!(s.transfer_get("r").unwrap().unwrap().reason, None);
        s.transfer_set_interrupted("r", InterruptReason::Slept, None)
            .unwrap();
        assert_eq!(
            s.transfer_get("r").unwrap().unwrap().reason,
            Some(InterruptReason::Slept)
        );
    }
}
