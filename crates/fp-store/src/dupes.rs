//! Derived duplicate data: groups with their context and confidence, their
//! files, kept groups, cross-folder checks and whole-folder duplicates. The
//! rows are written by `fp-organize` and only read here, so every
//! `duplicates_list` page is a few index reads.

use std::collections::HashSet;

use fp_core::dto::FileKind;
use rusqlite::{params, params_from_iter, OptionalExtension, ToSql};

use crate::files::{file_from_row, kind_from, like_escape, FileRecord, SELECT};
use crate::{Store, StoreResult};

/// The set key of the cross-folder groups.
pub const ALL_SET: &str = "all";

/// The set key of a scan's folder duplicates.
pub fn folder_set_key(scan_id: &str) -> String {
    format!("folders:{scan_id}")
}

/// A file in a duplicate group, as loaded for building the groups.
#[derive(Debug, Clone)]
pub struct DupFileRow {
    pub file_id: String,
    pub scan_id: String,
    pub rel_path: String,
    pub name: String,
    pub kind: FileKind,
    pub size: u64,
    pub hash: String,
}

/// One derived group.
#[derive(Debug, Clone, PartialEq)]
pub struct DupGroupRow {
    pub group_id: String,
    pub size: u64,
    pub hash: String,
    pub file_count: u32,
    pub recoverable: u64,
    pub context: String,
    pub confidence: String,
    pub reason: String,
    pub kept: bool,
    pub rank: u32,
}

/// A group member to store: `(group id, file id, context)`.
pub type DupMember = (String, String, &'static str);

/// Totals of a set's groups for one (context, kept, big) combination.
#[derive(Debug, Clone, Copy, Default)]
pub struct DupSummaryRow {
    pub kept: bool,
    pub big: bool,
    pub groups: u32,
    pub files: u32,
    pub bytes: u64,
}

/// A whole-folder duplicate set to store.
#[derive(Debug, Clone, PartialEq)]
pub struct FolderSetRow {
    pub set_id: String,
    pub rank: u32,
    pub size: u64,
    pub file_count: u32,
    pub copies: u32,
    pub recoverable: u64,
}

/// A scan's file for tree work.
#[derive(Debug, Clone)]
pub struct TreeRow {
    pub rel_path: String,
    pub size: u64,
    pub hash: Option<String>,
    /// Not a symlink or cloud placeholder.
    pub plain: bool,
}

/// Which copy to put first.
#[derive(Debug, Clone, Copy)]
pub enum KeepOrder<'a> {
    Oldest,
    Newest,
    ShortestPath,
    /// Copies of scan `scan_id` under `rel` first (`""`: the whole scan).
    InFolder {
        scan_id: &'a str,
        rel: &'a str,
    },
}

fn placeholders(n: usize) -> String {
    vec!["?"; n.max(1)].join(",")
}

const MEMBER_SELECT: &str = "SELECT fl.id, fl.scan_id, fl.rel_path, fl.name, fl.file_kind,
        fl.size_bytes, fl.content_hash
    FROM files fl";

const GROUP_COLS: &str = "SELECT group_id, size_bytes, content_hash, file_count, recoverable,
        context, confidence, reason, kept, rank FROM dup_groups";

impl Store {
    /// `(fingerprint, stale)` of a derived set, if built.
    pub fn dup_set_state(&self, key: &str) -> StoreResult<Option<(String, bool)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT fingerprint, stale FROM dup_sets WHERE set_key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Files of `scan_id` changed: rebuild its derived sets before next read.
    pub fn dup_sets_mark_stale(&self, scan_id: &str) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE dup_sets SET stale = 1 WHERE set_key IN (?1, ?2, ?3)",
            params![scan_id, ALL_SET, folder_set_key(scan_id)],
        )?;
        Ok(())
    }

    /// Replace a set's groups and members in one transaction.
    pub fn dup_set_replace_groups(
        &self,
        key: &str,
        fingerprint: &str,
        groups: &[DupGroupRow],
        members: &[DupMember],
    ) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        prune(&tx)?;
        tx.execute("DELETE FROM dup_groups WHERE set_key = ?1", params![key])?;
        tx.execute("DELETE FROM dup_members WHERE set_key = ?1", params![key])?;
        {
            let mut g = tx.prepare_cached(
                "INSERT INTO dup_groups(set_key, group_id, size_bytes, content_hash, file_count,
                    recoverable, context, confidence, reason, kept, rank)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?;
            for r in groups {
                g.execute(params![
                    key,
                    r.group_id,
                    r.size as i64,
                    r.hash,
                    r.file_count,
                    r.recoverable as i64,
                    r.context,
                    r.confidence,
                    r.reason,
                    r.kept,
                    r.rank
                ])?;
            }
            let mut m = tx.prepare_cached(
                "INSERT OR IGNORE INTO dup_members(set_key, group_id, file_id, context)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (group, file, ctx) in members {
                m.execute(params![key, group, file, ctx])?;
            }
        }
        set_state(&tx, key, fingerprint)?;
        tx.commit()?;
        Ok(())
    }

    /// Replace a scan's folder duplicate sets in one transaction.
    pub fn dup_set_replace_folders(
        &self,
        key: &str,
        fingerprint: &str,
        sets: &[FolderSetRow],
        members: &[(String, String, &'static str)],
    ) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        prune(&tx)?;
        tx.execute(
            "DELETE FROM dup_folder_sets WHERE set_key = ?1",
            params![key],
        )?;
        tx.execute(
            "DELETE FROM dup_folder_members WHERE set_key = ?1",
            params![key],
        )?;
        {
            let mut s = tx.prepare_cached(
                "INSERT INTO dup_folder_sets(set_key, set_id, rank, size_bytes, file_count, copies, recoverable)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for r in sets {
                s.execute(params![
                    key,
                    r.set_id,
                    r.rank,
                    r.size as i64,
                    r.file_count,
                    r.copies,
                    r.recoverable as i64
                ])?;
            }
            let mut m = tx.prepare_cached(
                "INSERT OR IGNORE INTO dup_folder_members(set_key, set_id, rel_path, context)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (set, rel, ctx) in members {
                m.execute(params![key, set, rel, ctx])?;
            }
        }
        set_state(&tx, key, fingerprint)?;
        tx.commit()?;
        Ok(())
    }

    /// Live files of `scan_ids` sharing size and full hash with another.
    pub fn dup_file_rows(&self, scan_ids: &[String]) -> StoreResult<Vec<DupFileRow>> {
        if scan_ids.is_empty() {
            return Ok(vec![]);
        }
        let ins = placeholders(scan_ids.len());
        let sql = format!(
            "{MEMBER_SELECT}
             JOIN (SELECT size_bytes, content_hash FROM files
                   WHERE scan_id IN ({ins}) AND removed_at IS NULL AND content_hash IS NOT NULL
                   GROUP BY size_bytes, content_hash HAVING COUNT(*) > 1) k
               ON k.size_bytes = fl.size_bytes AND k.content_hash = fl.content_hash
             WHERE fl.scan_id IN ({ins}) AND fl.removed_at IS NULL
             ORDER BY fl.size_bytes, fl.content_hash"
        );
        let conn = self.conn();
        let mut stmt = conn.prepare(&sql)?;
        let args = scan_ids.iter().chain(scan_ids.iter());
        let rows = stmt
            .query_map(params_from_iter(args), |r| {
                Ok(DupFileRow {
                    file_id: r.get(0)?,
                    scan_id: r.get(1)?,
                    rel_path: r.get(2)?,
                    name: r.get(3)?,
                    kind: kind_from(&r.get::<_, String>(4)?),
                    size: r.get::<_, i64>(5)? as u64,
                    hash: r.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Paths that can mark a project folder: files named in `names`, with an
    /// extension in `exts`, or under a folder named in `dirs`.
    pub fn files_marker_paths(
        &self,
        scan_id: &str,
        names: &[&str],
        exts: &[&str],
        dirs: &[&str],
    ) -> StoreResult<Vec<String>> {
        let mut sql = format!(
            "SELECT rel_path FROM files WHERE scan_id = ? AND removed_at IS NULL
               AND (name IN ({}) OR extension IN ({})",
            placeholders(names.len()),
            placeholders(exts.len())
        );
        for _ in dirs {
            sql.push_str(" OR instr(rel_path, ?) > 0");
        }
        sql.push(')');
        let mut args: Vec<String> = vec![scan_id.to_string()];
        for v in [names, exts] {
            if v.is_empty() {
                args.push(String::new());
            }
            args.extend(v.iter().map(|s| s.to_string()));
        }
        args.extend(dirs.iter().map(|d| format!("{d}/")));
        let conn = self.conn();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params_from_iter(args.iter()), |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(rows)
    }

    /// Every live file of a scan with its size and full hash.
    pub fn files_tree(&self, scan_id: &str) -> StoreResult<Vec<TreeRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT rel_path, size_bytes, content_hash, is_symlink = 0 AND is_placeholder = 0
             FROM files WHERE scan_id = ?1 AND removed_at IS NULL",
        )?;
        let rows = stmt
            .query_map(params![scan_id], |r| {
                Ok(TreeRow {
                    rel_path: r.get(0)?,
                    size: r.get::<_, i64>(1)? as u64,
                    hash: r.get(2)?,
                    plain: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// When the scan's last duplicate check finished, if one did.
    pub fn scan_dupes_checked_at(&self, scan_id: &str) -> StoreResult<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT dupes_checked_at FROM scans WHERE id = ?1",
                params![scan_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// The completed scan of every granted folder, by id.
    pub fn scans_completed_ids(&self) -> StoreResult<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT s.id FROM scans s JOIN granted_folders f ON f.id = s.folder_id
             WHERE s.status = 'completed' AND f.revoked_at IS NULL ORDER BY s.id",
        )?;
        let rows = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(rows)
    }

    /// Like `dup_sizes`, over several scans.
    pub fn dup_sizes_in(&self, scan_ids: &[String]) -> StoreResult<Vec<(u64, u32)>> {
        let sql = format!(
            "SELECT size_bytes, COUNT(*) FROM files WHERE scan_id IN ({}) AND removed_at IS NULL
               AND size_bytes > 0 AND is_symlink = 0 AND is_placeholder = 0
             GROUP BY size_bytes HAVING COUNT(*) > 1 ORDER BY size_bytes",
            placeholders(scan_ids.len())
        );
        let conn = self.conn();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params_from_iter(scan_ids.iter()), |r| {
                Ok((r.get::<_, i64>(0)? as u64, r.get(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Like `dup_candidates_between`, over several scans.
    pub fn dup_candidates_between_in(
        &self,
        scan_ids: &[String],
        lo: u64,
        hi: u64,
    ) -> StoreResult<Vec<FileRecord>> {
        let sql = format!(
            "{SELECT} WHERE fl.scan_id IN ({}) AND fl.removed_at IS NULL
               AND fl.size_bytes BETWEEN ? AND ?
               AND fl.is_symlink = 0 AND fl.is_placeholder = 0
             ORDER BY fl.size_bytes, g.path, fl.rel_path",
            placeholders(scan_ids.len())
        );
        let mut args: Vec<Box<dyn ToSql>> = scan_ids
            .iter()
            .map(|s| Box::new(s.clone()) as Box<dyn ToSql>)
            .collect();
        args.push(Box::new(lo as i64));
        args.push(Box::new(hi as i64));
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(&sql)?;
        let refs: Vec<&dyn ToSql> = args.iter().map(|a| a.as_ref()).collect();
        let rows = stmt
            .query_map(refs.as_slice(), file_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Record which scans the last cross-folder check compared.
    pub fn dup_check_set(&self, key: &str, scan_ids: &str) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO dup_checks(set_key, scan_ids, checked_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(set_key) DO UPDATE SET scan_ids = excluded.scan_ids,
                checked_at = excluded.checked_at",
            params![key, scan_ids, fp_core::time::now()],
        )?;
        Ok(())
    }

    /// `(scan ids, checked at)` of the last cross-folder check.
    pub fn dup_check_get(&self, key: &str) -> StoreResult<Option<(String, String)>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT scan_ids, checked_at FROM dup_checks WHERE set_key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Every kept group as `(content hash, size)`.
    pub fn dup_kept_all(&self) -> StoreResult<HashSet<(String, u64)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT content_hash, size_bytes FROM dup_kept")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)))?
            .collect::<Result<HashSet<_>, _>>()?;
        Ok(rows)
    }

    /// Keep (or stop keeping) every copy of this content, in every set.
    pub fn dup_kept_set(&self, hash: &str, size: u64, kept: bool) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if kept {
            tx.execute(
                "INSERT OR IGNORE INTO dup_kept(content_hash, size_bytes, kept_at) VALUES (?1, ?2, ?3)",
                params![hash, size as i64, fp_core::time::now()],
            )?;
        } else {
            tx.execute(
                "DELETE FROM dup_kept WHERE content_hash = ?1 AND size_bytes = ?2",
                params![hash, size as i64],
            )?;
        }
        tx.execute(
            "UPDATE dup_groups SET kept = ?3 WHERE content_hash = ?1 AND size_bytes = ?2",
            params![hash, size as i64, kept],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// One derived group.
    pub fn dup_group_get(&self, key: &str, group_id: &str) -> StoreResult<Option<DupGroupRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("{GROUP_COLS} WHERE set_key = ?1 AND group_id = ?2"),
                params![key, group_id],
                group_from_row,
            )
            .optional()?)
    }

    /// A page of a set's groups in rank order (most space first).
    pub fn dup_group_rows(
        &self,
        key: &str,
        contexts: &[&str],
        min_size: u64,
        include_kept: bool,
        offset: u32,
        limit: u32,
    ) -> StoreResult<Vec<DupGroupRow>> {
        if contexts.is_empty() {
            return Ok(vec![]);
        }
        let sql = format!(
            "{GROUP_COLS} WHERE set_key = ? AND kept IN ({}) AND context IN ({})
               AND size_bytes >= ? ORDER BY rank LIMIT ? OFFSET ?",
            if include_kept { "0, 1" } else { "0" },
            placeholders(contexts.len())
        );
        let mut args: Vec<Box<dyn ToSql>> = vec![Box::new(key.to_string())];
        for c in contexts {
            args.push(Box::new(c.to_string()));
        }
        args.push(Box::new(min_size as i64));
        args.push(Box::new(limit));
        args.push(Box::new(offset));
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(&sql)?;
        let refs: Vec<&dyn ToSql> = args.iter().map(|a| a.as_ref()).collect();
        let rows = stmt
            .query_map(refs.as_slice(), group_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// A set's group totals per (context, kept, size >= `min_size`).
    pub fn dup_group_summary(
        &self,
        key: &str,
        min_size: u64,
    ) -> StoreResult<Vec<(String, DupSummaryRow)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT context, kept, size_bytes >= ?2, COUNT(*), COALESCE(SUM(file_count), 0),
                    COALESCE(SUM(recoverable), 0)
             FROM dup_groups WHERE set_key = ?1 GROUP BY 1, 2, 3",
        )?;
        let rows = stmt
            .query_map(params![key, min_size as i64], |r| {
                Ok((
                    r.get(0)?,
                    DupSummaryRow {
                        kept: r.get(1)?,
                        big: r.get(2)?,
                        groups: r.get(3)?,
                        files: r.get(4)?,
                        bytes: r.get::<_, i64>(5)? as u64,
                    },
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Files of one group: the copy `order` puts first, then the rest by
    /// folder and path, at most `limit` in all (`None`: every file).
    pub fn dup_group_members(
        &self,
        key: &str,
        group_id: &str,
        order: KeepOrder<'_>,
        limit: Option<u32>,
    ) -> StoreResult<Vec<FileRecord>> {
        let base = format!(
            "{SELECT} JOIN dup_members m ON m.file_id = fl.id
             WHERE m.set_key = ?1 AND m.group_id = ?2 AND fl.removed_at IS NULL"
        );
        const OLDEST: &str =
            "fl.modified_at IS NULL, fl.modified_at, length(fl.rel_path), fl.rel_path";
        let (order_sql, extra): (String, Vec<String>) = match order {
            KeepOrder::Oldest => (OLDEST.into(), vec![]),
            KeepOrder::Newest => (
                "fl.modified_at IS NULL, fl.modified_at DESC, length(fl.rel_path), fl.rel_path"
                    .into(),
                vec![],
            ),
            KeepOrder::ShortestPath => ("length(fl.rel_path), fl.rel_path".into(), vec![]),
            KeepOrder::InFolder { scan_id, rel } => (
                format!(
                    "CASE WHEN fl.scan_id = ?3 AND (?4 = '' OR fl.rel_path LIKE ?5 ESCAPE '\\')
                     THEN 0 ELSE 1 END, {OLDEST}"
                ),
                vec![
                    scan_id.to_string(),
                    rel.to_string(),
                    format!("{}/%", like_escape(rel)),
                ],
            ),
        };
        let conn = self.conn();
        let mut keep = conn.prepare_cached(&format!("{base} ORDER BY {order_sql} LIMIT 1"))?;
        let mut args: Vec<&dyn ToSql> = vec![&key, &group_id];
        for e in &extra {
            args.push(e);
        }
        let Some(first) = keep.query_row(args.as_slice(), file_from_row).optional()? else {
            return Ok(vec![]);
        };
        let rest_limit = limit.map_or(-1, |l| i64::from(l.saturating_sub(1)));
        let mut rest = conn.prepare_cached(&format!(
            "{base} AND fl.id <> ?3 ORDER BY g.path, fl.rel_path LIMIT ?4"
        ))?;
        let id = first.item.id.clone();
        let mut files = vec![first];
        for r in rest.query_map(params![key, group_id, id, rest_limit], file_from_row)? {
            files.push(r?);
        }
        Ok(files)
    }

    /// Groups of a set holding any of `file_ids`.
    pub fn dup_groups_of_files(&self, key: &str, file_ids: &[String]) -> StoreResult<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT group_id FROM dup_members WHERE file_id = ?1 AND set_key = ?2",
        )?;
        let mut out = Vec::new();
        for id in file_ids {
            if let Some(g) = stmt
                .query_row(params![id, key], |r| r.get::<_, String>(0))
                .optional()?
            {
                out.push(g);
            }
        }
        out.sort();
        out.dedup();
        Ok(out)
    }

    /// A page of a scan's folder duplicate sets, most space first.
    pub fn folder_set_rows(
        &self,
        key: &str,
        offset: u32,
        limit: u32,
    ) -> StoreResult<Vec<FolderSetRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT set_id, rank, size_bytes, file_count, copies, recoverable
             FROM dup_folder_sets WHERE set_key = ?1 ORDER BY rank LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt
            .query_map(params![key, limit, offset], folder_set_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// `(sets, recoverable bytes)` of a scan's folder duplicates.
    pub fn folder_set_totals(&self, key: &str) -> StoreResult<(u32, u64)> {
        Ok(self.conn().query_row(
            "SELECT COUNT(*), COALESCE(SUM(recoverable), 0) FROM dup_folder_sets WHERE set_key = ?1",
            params![key],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)),
        )?)
    }

    /// Members of a folder set as `(relative path, context)`, by path.
    pub fn folder_set_members(
        &self,
        key: &str,
        set_id: &str,
    ) -> StoreResult<Vec<(String, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT rel_path, context FROM dup_folder_members WHERE set_key = ?1 AND set_id = ?2
             ORDER BY rel_path",
        )?;
        let rows = stmt
            .query_map(params![key, set_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The set of a folder listed as a folder duplicate.
    pub fn folder_set_of(&self, key: &str, rel: &str) -> StoreResult<Option<FolderSetRow>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT s.set_id, s.rank, s.size_bytes, s.file_count, s.copies, s.recoverable
                 FROM dup_folder_members m JOIN dup_folder_sets s
                   ON s.set_key = m.set_key AND s.set_id = m.set_id
                 WHERE m.set_key = ?1 AND m.rel_path = ?2",
                params![key, rel],
                folder_set_from_row,
            )
            .optional()?)
    }

    /// Mark every live file under folder `rel` removed.
    pub fn files_set_removed_under(&self, scan_id: &str, rel: &str) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE files SET removed_at = ?3
             WHERE scan_id = ?1 AND rel_path LIKE ?2 ESCAPE '\\' AND removed_at IS NULL",
            params![
                scan_id,
                format!("{}/%", like_escape(rel)),
                fp_core::time::now()
            ],
        )?;
        Ok(())
    }

    /// Relative paths of removed files under folder `rel`.
    pub fn files_removed_under(&self, scan_id: &str, rel: &str) -> StoreResult<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT rel_path FROM files
             WHERE scan_id = ?1 AND rel_path LIKE ?2 ESCAPE '\\' AND removed_at IS NOT NULL",
        )?;
        let rows = stmt
            .query_map(params![scan_id, format!("{}/%", like_escape(rel))], |r| {
                r.get(0)
            })?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(rows)
    }
}

impl Store {
    /// For benches: copy the folders, scans and files of another database,
    /// opened read-only, into this one. Nothing is written to that file.
    #[doc(hidden)]
    pub fn import_scans_read_only(&self, path: &std::path::Path) -> StoreResult<()> {
        let conn = self.conn();
        // immutable: never touch the file, not even its WAL/shm.
        let uri = format!("file:{}?mode=ro&immutable=1", path.to_string_lossy());
        conn.execute("ATTACH DATABASE ?1 AS src", params![uri])?;
        conn.execute_batch(
            "INSERT INTO main.granted_folders(id, path, display_name, granted_at, revoked_at)
               SELECT id, path, display_name, granted_at, revoked_at FROM src.granted_folders;
             INSERT INTO main.scans(id, folder_id, operation_id, include_hidden, started_at,
                 finished_at, status, files_scanned, folders_scanned, total_bytes, skipped_entries,
                 dupes_checked_at)
               SELECT id, folder_id, operation_id, include_hidden, started_at, finished_at, status,
                 files_scanned, folders_scanned, total_bytes, skipped_entries, dupes_checked_at
               FROM src.scans;
             INSERT INTO main.files(id, scan_id, rel_path, name, name_key, extension, size_bytes,
                 created_at, modified_at, file_kind, is_hidden, is_symlink, is_placeholder,
                 content_hash, hashed_at, partial_hash, removed_at)
               SELECT id, scan_id, rel_path, name, name_key, extension, size_bytes, created_at,
                 modified_at, file_kind, is_hidden, is_symlink, is_placeholder, content_hash,
                 hashed_at, partial_hash, removed_at FROM src.files;
             DETACH DATABASE src;",
        )?;
        Ok(())
    }
}

fn group_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DupGroupRow> {
    Ok(DupGroupRow {
        group_id: r.get(0)?,
        size: r.get::<_, i64>(1)? as u64,
        hash: r.get(2)?,
        file_count: r.get(3)?,
        recoverable: r.get::<_, i64>(4)? as u64,
        context: r.get(5)?,
        confidence: r.get(6)?,
        reason: r.get(7)?,
        kept: r.get(8)?,
        rank: r.get(9)?,
    })
}

fn folder_set_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<FolderSetRow> {
    Ok(FolderSetRow {
        set_id: r.get(0)?,
        rank: r.get(1)?,
        size: r.get::<_, i64>(2)? as u64,
        file_count: r.get(3)?,
        copies: r.get(4)?,
        recoverable: r.get::<_, i64>(5)? as u64,
    })
}

fn set_state(tx: &rusqlite::Transaction<'_>, key: &str, fingerprint: &str) -> StoreResult<()> {
    tx.execute(
        "INSERT INTO dup_sets(set_key, fingerprint, stale, built_at) VALUES (?1, ?2, 0, ?3)
         ON CONFLICT(set_key) DO UPDATE SET fingerprint = excluded.fingerprint, stale = 0,
            built_at = excluded.built_at",
        params![key, fingerprint, fp_core::time::now()],
    )?;
    Ok(())
}

/// Drop derived rows of scans that were replaced or removed.
fn prune(tx: &rusqlite::Transaction<'_>) -> StoreResult<()> {
    tx.execute_batch(
        "DELETE FROM dup_sets WHERE set_key <> 'all'
           AND (CASE WHEN set_key LIKE 'folders:%' THEN substr(set_key, 9) ELSE set_key END)
               NOT IN (SELECT id FROM scans);
         DELETE FROM dup_groups WHERE set_key <> 'all' AND set_key NOT IN (SELECT id FROM scans);
         DELETE FROM dup_members WHERE set_key <> 'all' AND set_key NOT IN (SELECT id FROM scans);
         DELETE FROM dup_folder_sets WHERE substr(set_key, 9) NOT IN (SELECT id FROM scans);
         DELETE FROM dup_folder_members WHERE substr(set_key, 9) NOT IN (SELECT id FROM scans);",
    )?;
    Ok(())
}
