//! Resume data for interrupted transfers (see fp-net). One row per transfer
//! that can still continue, plus the receiver's list of finished files.

use rusqlite::{params, OptionalExtension, Row};

use crate::{Store, StoreResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeRole {
    Sender,
    Receiver,
}

impl ResumeRole {
    fn as_str(self) -> &'static str {
        match self {
            ResumeRole::Sender => "sender",
            ResumeRole::Receiver => "receiver",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResumeRecord {
    pub transfer_id: String,
    pub role: ResumeRole,
    /// JSON owned by fp-net (file list, destination, choices).
    pub manifest: String,
    /// Receiver: the file whose partial data is kept.
    pub current_file: Option<u32>,
    /// Receiver: bytes of that file known to be on disk.
    pub current_offset: u64,
    /// Receiver: when the user last approved this transfer.
    pub approved_at: Option<String>,
    pub updated_at: String,
}

const COLS: &str =
    "transfer_id, role, manifest, current_file, current_offset, approved_at, updated_at";

fn from_row(r: &Row<'_>) -> rusqlite::Result<ResumeRecord> {
    Ok(ResumeRecord {
        transfer_id: r.get(0)?,
        role: if r.get::<_, String>(1)? == "sender" {
            ResumeRole::Sender
        } else {
            ResumeRole::Receiver
        },
        manifest: r.get(2)?,
        current_file: r.get(3)?,
        current_offset: r.get::<_, i64>(4)?.max(0) as u64,
        approved_at: r.get(5)?,
        updated_at: r.get(6)?,
    })
}

impl Store {
    /// Insert or replace a transfer's resume data (finished files are kept).
    pub fn resume_put(&self, r: &ResumeRecord) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO transfer_resume(transfer_id, role, manifest, current_file, current_offset,
               approved_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(transfer_id) DO UPDATE SET role = excluded.role,
               manifest = excluded.manifest, current_file = excluded.current_file,
               current_offset = excluded.current_offset, approved_at = excluded.approved_at,
               updated_at = excluded.updated_at",
            params![
                r.transfer_id,
                r.role.as_str(),
                r.manifest,
                r.current_file,
                r.current_offset as i64,
                r.approved_at,
                r.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn resume_get(&self, transfer_id: &str) -> StoreResult<Option<ResumeRecord>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {COLS} FROM transfer_resume WHERE transfer_id = ?1"),
                params![transfer_id],
                from_row,
            )
            .optional()?)
    }

    /// Receiver: how far the kept partial file got.
    pub fn resume_set_current(
        &self,
        transfer_id: &str,
        file: Option<u32>,
        offset: u64,
    ) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE transfer_resume SET current_file = ?2, current_offset = ?3, updated_at = ?4
             WHERE transfer_id = ?1",
            params![transfer_id, file, offset as i64, fp_core::time::now()],
        )?;
        Ok(())
    }

    /// Receiver: the user approved (again) now.
    pub fn resume_set_approved(&self, transfer_id: &str, at: &str) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE transfer_resume SET approved_at = ?2 WHERE transfer_id = ?1",
            params![transfer_id, at],
        )?;
        Ok(())
    }

    /// Touch `updated_at` (the 7-day clock restarts from the last activity).
    pub fn resume_touch(&self, transfer_id: &str) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE transfer_resume SET updated_at = ?2 WHERE transfer_id = ?1",
            params![transfer_id, fp_core::time::now()],
        )?;
        Ok(())
    }

    /// Receiver: these files are in place under their real names.
    pub fn resume_add_done(&self, transfer_id: &str, files: &[u32]) -> StoreResult<()> {
        if files.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO transfer_resume_done(transfer_id, file_id)
                 SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM transfer_resume WHERE transfer_id = ?1)",
            )?;
            for f in files {
                stmt.execute(params![transfer_id, f])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn resume_done(&self, transfer_id: &str) -> StoreResult<Vec<u32>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT file_id FROM transfer_resume_done WHERE transfer_id = ?1 ORDER BY file_id",
        )?;
        let out = stmt
            .query_map(params![transfer_id], |r| r.get(0))?
            .collect::<Result<Vec<u32>, _>>()?;
        Ok(out)
    }

    pub fn resume_delete(&self, transfer_id: &str) -> StoreResult<()> {
        self.conn().execute(
            "DELETE FROM transfer_resume WHERE transfer_id = ?1",
            params![transfer_id],
        )?;
        Ok(())
    }

    /// Resume data not touched since `cutoff` (RFC 3339), oldest first.
    pub fn resume_older_than(&self, cutoff: &str) -> StoreResult<Vec<ResumeRecord>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM transfer_resume WHERE updated_at < ?1 ORDER BY updated_at"
        ))?;
        let out = stmt
            .query_map(params![cutoff], from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fp_core::dto::{TransferDirection, TransferState, TransferSummary};

    fn transfer(s: &Store, id: &str) {
        s.transfer_insert(&TransferSummary {
            transfer_id: id.into(),
            direction: TransferDirection::Received,
            device_id: "d".into(),
            device_name: "PC".into(),
            title: "t".into(),
            file_count: 3,
            total_bytes: 10,
            state: TransferState::Transferring,
            verified: false,
            started_at: "2026-01-01T00:00:00Z".into(),
            finished_at: None,
            error: None,
            reason: None,
        })
        .unwrap();
    }

    fn rec(id: &str, at: &str) -> ResumeRecord {
        ResumeRecord {
            transfer_id: id.into(),
            role: ResumeRole::Receiver,
            manifest: r#"{"x":1}"#.into(),
            current_file: None,
            current_offset: 0,
            approved_at: Some(at.into()),
            updated_at: at.into(),
        }
    }

    #[test]
    fn put_progress_done_expire_delete() {
        let s = Store::open_in_memory().unwrap();
        transfer(&s, "tx-a");
        transfer(&s, "tx-b");
        s.resume_put(&rec("tx-a", "2026-01-01T00:00:00Z")).unwrap();
        s.resume_put(&rec("tx-b", "2026-03-01T00:00:00Z")).unwrap();

        s.resume_add_done("tx-a", &[2, 0, 2]).unwrap();
        s.resume_set_current("tx-a", Some(1), 5_000_000_000)
            .unwrap();
        let a = s.resume_get("tx-a").unwrap().unwrap();
        assert_eq!(a.current_file, Some(1));
        assert_eq!(a.current_offset, 5_000_000_000);
        assert_eq!(s.resume_done("tx-a").unwrap(), [0, 2]);
        // Updating the record keeps the finished files.
        s.resume_put(&ResumeRecord {
            approved_at: Some("2026-01-02T00:00:00Z".into()),
            ..a.clone()
        })
        .unwrap();
        assert_eq!(s.resume_done("tx-a").unwrap(), [0, 2]);

        let old = s.resume_older_than("2026-02-01T00:00:00Z").unwrap();
        assert_eq!(old.len(), 0, "touched just now by set_current");
        let old = s.resume_older_than("9999-01-01T00:00:00Z").unwrap();
        assert_eq!(old.len(), 2);

        s.resume_delete("tx-a").unwrap();
        assert!(s.resume_get("tx-a").unwrap().is_none());
        assert!(s.resume_done("tx-a").unwrap().is_empty());
        // Done files for a transfer without resume data are ignored.
        s.resume_add_done("tx-a", &[1]).unwrap();
        assert!(s.resume_done("tx-a").unwrap().is_empty());
    }
}
