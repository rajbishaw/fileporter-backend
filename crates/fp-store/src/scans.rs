//! Scan records. Only the latest completed scan of each folder keeps its file
//! rows; older ones are deleted when a new scan completes.

use fp_core::dto::{ScanSummary, SkippedProtectedPath};
use rusqlite::{params, types::Type, OptionalExtension};

use crate::folders::FolderRecord;
use crate::{Store, StoreResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanStatus {
    Running,
    Completed,
    Cancelled,
    Failed,
}

impl ScanStatus {
    fn as_str(self) -> &'static str {
        match self {
            ScanStatus::Running => "running",
            ScanStatus::Completed => "completed",
            ScanStatus::Cancelled => "cancelled",
            ScanStatus::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanCounts {
    pub files: u32,
    pub folders: u32,
    pub bytes: u64,
    pub skipped: u32,
    pub skipped_protected: Vec<SkippedProtectedPath>,
    pub skipped_protected_count: u32,
}

/// A scan joined with its folder, for commands that need the root path.
#[derive(Debug, Clone)]
pub struct ScanRecord {
    pub id: String,
    pub status: String,
    pub folder: FolderRecord,
}

impl Store {
    pub fn scan_create(
        &self,
        scan_id: &str,
        operation_id: &str,
        folder_id: &str,
        include_hidden: bool,
    ) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO scans(id, folder_id, operation_id, include_hidden, started_at, status)
             VALUES (?1, ?2, ?3, ?4, ?5, 'running')",
            params![
                scan_id,
                folder_id,
                operation_id,
                include_hidden,
                fp_core::time::now()
            ],
        )?;
        Ok(())
    }

    /// Mark a scan completed and drop file rows of the folder's older scans.
    pub fn scan_complete(&self, scan_id: &str, counts: ScanCounts) -> StoreResult<()> {
        let skipped_protected_json = serde_json::to_string(&counts.skipped_protected)?;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        // Clone IDs identify data streams, not all independently allocated
        // metadata or xattrs. Only hard-link deduplication preserves an upper bound.
        let (allocated_bytes, private_bytes) = tx.query_row(
            "SELECT CASE
                WHEN COUNT(*) = COUNT(allocated_bytes)
                 AND COUNT(*) = COUNT(hard_link_count)
                 AND NOT EXISTS (
                    SELECT 1 FROM files
                    WHERE scan_id = ?1 AND hard_link_count > 1 AND file_identity IS NULL
                 )
                THEN (
                     COALESCE((
                         SELECT SUM(allocated_bytes) FROM (
                             SELECT MAX(allocated_bytes) AS allocated_bytes
                             FROM files WHERE scan_id = ?1
                             GROUP BY COALESCE('h:' || file_identity, 'f:' || id)
                         )
                     ), 0)
                )
                ELSE NULL
             END,
             CASE
                WHEN COUNT(*) = COUNT(private_bytes)
                 AND COUNT(*) = COUNT(hard_link_count)
                 AND NOT EXISTS (
                    SELECT 1 FROM files f
                    WHERE f.scan_id = ?1 AND f.hard_link_count > 1
                      AND (f.file_identity IS NULL OR f.hard_link_count > (
                          SELECT COUNT(*) FROM files linked
                          WHERE linked.scan_id = f.scan_id
                            AND linked.file_identity = f.file_identity
                      ))
                 )
                THEN (
                    SELECT COALESCE(SUM(private_bytes), 0) FROM (
                        SELECT MAX(private_bytes) AS private_bytes
                        FROM files WHERE scan_id = ?1
                        GROUP BY COALESCE('h:' || file_identity, 'f:' || id)
                    )
                )
                ELSE NULL
             END
             FROM files WHERE scan_id = ?1",
            params![scan_id],
            |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?)),
        )?;
        tx.execute(
            "UPDATE scans SET status = 'completed', finished_at = ?2, files_scanned = ?3,
                    folders_scanned = ?4, total_bytes = ?5, skipped_entries = ?6,
                    skipped_protected_json = ?7, skipped_protected_count = ?8,
                    allocated_bytes = ?9, private_bytes = ?10
             WHERE id = ?1",
            params![
                scan_id,
                fp_core::time::now(),
                counts.files,
                counts.folders,
                counts.bytes as i64,
                counts.skipped,
                skipped_protected_json,
                counts.skipped_protected_count,
                allocated_bytes,
                private_bytes
            ],
        )?;
        // Incremental hashing: a file at the same path with the same size and
        // modified time as in the previous scan keeps its content hash, so
        // the next duplicate check doesn't read it again. (The check still
        // confirms size and modified time on disk before trusting it.)
        tx.execute(
            "UPDATE files AS n SET content_hash = o.content_hash, hashed_at = o.hashed_at,
                    partial_hash = o.partial_hash
             FROM (SELECT f.rel_path, f.size_bytes, f.modified_at, f.content_hash, f.hashed_at, f.partial_hash
                   FROM files f JOIN scans s ON s.id = f.scan_id
                   WHERE s.folder_id = (SELECT folder_id FROM scans WHERE id = ?1) AND s.id <> ?1
                     AND (f.content_hash IS NOT NULL OR f.partial_hash IS NOT NULL)
                     AND f.removed_at IS NULL) AS o
             WHERE n.scan_id = ?1 AND n.rel_path = o.rel_path AND n.size_bytes = o.size_bytes
               AND n.modified_at = o.modified_at AND n.removed_at IS NULL",
            params![scan_id],
        )?;
        tx.execute(
            "DELETE FROM scans WHERE folder_id = (SELECT folder_id FROM scans WHERE id = ?1) AND id <> ?1",
            params![scan_id],
        )?;
        tx.commit()?;
        drop(conn);
        self.compact();
        Ok(())
    }

    /// Mark a scan cancelled or failed and delete its partial file rows.
    pub fn scan_abort(&self, scan_id: &str, status: ScanStatus) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM files WHERE scan_id = ?1", params![scan_id])?;
        tx.execute(
            "UPDATE scans SET status = ?2, finished_at = ?3 WHERE id = ?1",
            params![scan_id, status.as_str(), fp_core::time::now()],
        )?;
        tx.commit()?;
        drop(conn);
        self.compact();
        Ok(())
    }

    /// Operation ID of a scan of this folder that is still running, if any.
    pub fn scan_running_for(&self, folder_id: &str) -> StoreResult<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT operation_id FROM scans WHERE folder_id = ?1 AND status = 'running' LIMIT 1",
                params![folder_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// At startup: scans left `running` by a crash become `failed`.
    pub fn scans_reconcile_interrupted(&self) -> StoreResult<usize> {
        let ids: Vec<String> = {
            let conn = self.conn();
            let mut stmt = conn.prepare("SELECT id FROM scans WHERE status = 'running'")?;
            let rows = stmt
                .query_map([], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        for id in &ids {
            self.scan_abort(id, ScanStatus::Failed)?;
        }
        Ok(ids.len())
    }

    /// Scans may have missed filesystem changes while the application was
    /// closed, so completed results must not be presented as current at startup.
    pub fn scans_mark_stale_after_restart(&self) -> StoreResult<usize> {
        Ok(self.conn().execute(
            "UPDATE scans SET stale_at = COALESCE(stale_at, ?1)
             WHERE status = 'completed' AND stale_at IS NULL",
            params![fp_core::time::now()],
        )?)
    }

    /// A scan with its (active) folder. `None` if unknown or the folder was revoked.
    pub fn scan_get(&self, scan_id: &str) -> StoreResult<Option<ScanRecord>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT s.id, s.status, f.id, f.path, f.display_name, f.granted_at
                 FROM scans s JOIN granted_folders f ON f.id = s.folder_id
                 WHERE s.id = ?1 AND f.revoked_at IS NULL",
                params![scan_id],
                |r| {
                    Ok(ScanRecord {
                        id: r.get(0)?,
                        status: r.get(1)?,
                        folder: FolderRecord {
                            id: r.get(2)?,
                            path: r.get::<_, String>(3)?.into(),
                            display_name: r.get(4)?,
                            granted_at: r.get(5)?,
                        },
                    })
                },
            )
            .optional()?)
    }

    pub fn scan_summary(&self, scan_id: &str) -> StoreResult<Option<ScanSummary>> {
        self.summary_where("s.id = ?1", params![scan_id])
    }

    /// Most recent completed scan of any active folder (Overview screen).
    pub fn scan_latest(&self) -> StoreResult<Option<ScanSummary>> {
        self.summary_where("1 = 1", params![])
    }

    /// Most recent completed scan of one folder.
    pub fn scan_latest_for(&self, folder_id: &str) -> StoreResult<Option<ScanSummary>> {
        self.summary_where("s.folder_id = ?1", params![folder_id])
    }

    /// The watcher saw `count` changed paths in this folder: mark its
    /// completed and running scans stale. A scan that is still running
    /// may have walked past the change, so it is marked too.
    pub fn scans_mark_changed(&self, folder_id: &str, count: u32) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE scans SET stale_at = COALESCE(stale_at, ?2),
                    changed_since_scan = changed_since_scan + ?3
             WHERE folder_id = ?1 AND status IN ('completed', 'running')",
            params![folder_id, fp_core::time::now(), count],
        )?;
        Ok(())
    }

    /// Monitoring was interrupted or unavailable; no change count is known.
    pub fn scans_mark_unverified(&self, folder_id: &str) -> StoreResult<()> {
        self.scans_mark_changed(folder_id, 0)
    }

    fn summary_where(
        &self,
        cond: &str,
        p: impl rusqlite::Params,
    ) -> StoreResult<Option<ScanSummary>> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT s.id, s.folder_id, f.display_name, s.files_scanned, s.folders_scanned,
                            s.total_bytes, s.finished_at, s.stale_at IS NOT NULL,
                            s.changed_since_scan, s.skipped_protected_json,
                            s.skipped_protected_count, s.allocated_bytes, s.private_bytes
                     FROM scans s JOIN granted_folders f ON f.id = s.folder_id
                     WHERE s.status = 'completed' AND f.revoked_at IS NULL AND {cond}
                     ORDER BY s.finished_at DESC, s.rowid DESC LIMIT 1"
                ),
                p,
                |r| {
                    let skipped_protected_json: String = r.get(9)?;
                    let skipped_protected =
                        serde_json::from_str(&skipped_protected_json).map_err(|e| {
                            rusqlite::Error::FromSqlConversionFailure(9, Type::Text, Box::new(e))
                        })?;
                    Ok(ScanSummary {
                        scan_id: r.get(0)?,
                        folder_id: r.get(1)?,
                        folder_name: r.get(2)?,
                        files_scanned: r.get(3)?,
                        folders_scanned: r.get(4)?,
                        total_bytes: r.get::<_, i64>(5)? as u64,
                        allocated_bytes: r
                            .get::<_, Option<i64>>(11)?
                            .map(|bytes| bytes.max(0) as u64),
                        private_bytes: r
                            .get::<_, Option<i64>>(12)?
                            .map(|bytes| bytes.max(0) as u64),
                        finished_at: r.get(6)?,
                        stale: r.get(7)?,
                        changed_since_scan: r.get::<_, i64>(8)?.clamp(0, u32::MAX as i64) as u32,
                        skipped_protected,
                        skipped_protected_count: r.get::<_, i64>(10)?.clamp(0, u32::MAX as i64)
                            as u32,
                    })
                },
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fp_core::dto::{ProtectedFolderSkipReason, SkippedProtectedPath};

    #[test]
    fn protected_path_details_survive_scan_completion() {
        let s = Store::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder = s.folder_grant(dir.path(), "Home").unwrap();
        s.scan_create("scan-protected", "op", &folder.id, false)
            .unwrap();
        s.scan_complete(
            "scan-protected",
            ScanCounts {
                skipped_protected: vec![SkippedProtectedPath {
                    path: "Documents".into(),
                    reason: ProtectedFolderSkipReason::Tcc,
                }],
                skipped_protected_count: 2,
                ..Default::default()
            },
        )
        .unwrap();

        let summary = s.scan_latest().unwrap().unwrap();
        assert_eq!(
            summary.skipped_protected,
            vec![SkippedProtectedPath {
                path: "Documents".into(),
                reason: ProtectedFolderSkipReason::Tcc,
            }]
        );
        assert_eq!(summary.skipped_protected_count, 2);
    }

    #[test]
    fn changes_mark_the_latest_scan_stale() {
        let s = Store::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder = s.folder_grant(dir.path(), "Docs").unwrap();
        s.scan_create("scan-1", "op-1", &folder.id, false).unwrap();
        s.scan_complete("scan-1", ScanCounts::default()).unwrap();
        let first = s.scan_latest_for(&folder.id).unwrap().unwrap();
        assert!(!first.stale);
        assert_eq!(first.changed_since_scan, 0);
        s.scans_mark_changed(&folder.id, 3).unwrap();
        s.scans_mark_changed(&folder.id, 2).unwrap();
        let stale = s.scan_latest().unwrap().unwrap();
        assert!(stale.stale);
        assert_eq!(stale.changed_since_scan, 5);
        // A new scan starts fresh.
        s.scan_create("scan-2", "op-2", &folder.id, false).unwrap();
        s.scan_complete("scan-2", ScanCounts::default()).unwrap();
        let fresh = s.scan_latest_for(&folder.id).unwrap().unwrap();
        assert_eq!(fresh.scan_id, "scan-2");
        assert!(!fresh.stale);
        assert!(s.scan_latest_for("folder-x").unwrap().is_none());
    }

    #[test]
    fn completed_scans_are_stale_after_restart_without_fabricating_changes() {
        let s = Store::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder = s.folder_grant(dir.path(), "Docs").unwrap();
        s.scan_create("scan-1", "op-1", &folder.id, false).unwrap();
        s.scan_complete("scan-1", ScanCounts::default()).unwrap();

        assert_eq!(s.scans_mark_stale_after_restart().unwrap(), 1);
        let stale = s.scan_latest_for(&folder.id).unwrap().unwrap();
        assert!(stale.stale);
        assert_eq!(stale.changed_since_scan, 0);

        // Reopening repeatedly preserves the first invalidation and does not
        // claim that unknown downtime changes were observed by the watcher.
        assert_eq!(s.scans_mark_stale_after_restart().unwrap(), 0);
        assert_eq!(
            s.scan_latest_for(&folder.id)
                .unwrap()
                .unwrap()
                .changed_since_scan,
            0
        );
    }
}
