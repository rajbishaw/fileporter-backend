//! Assistant suggestions: bounded, paged queries over one scan's files, and
//! dismissals stored by stable suggestion ID.

use std::collections::HashSet;
use std::path::PathBuf;

use fp_core::dto::SuggestionKind;
use fp_fs::scan::rel_to_path;
use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection, ToSql};

use crate::files::KEEP_ORDER;
use crate::{Store, StoreResult};

/// Extensions of temporary and incomplete-download files. Must match the
/// partial index `files_scan_temp` (migration 0011) word for word.
const TEMP_EXTS: &str = "('tmp', 'temp', 'part', 'crdownload', 'download', 'fporter-part')";

pub fn kind_str(k: SuggestionKind) -> &'static str {
    match k {
        SuggestionKind::Large => "large",
        SuggestionKind::Temporary => "temporary",
        SuggestionKind::Installer => "installer",
        SuggestionKind::Duplicates => "duplicates",
        SuggestionKind::Old => "old",
    }
}

/// Stable suggestion ID: `sg-` + 32 hex digits of BLAKE3 over kind, folder,
/// relative path, size and modified time. Also registered as the SQL
/// function `fp_sid` so dismissed rows are filtered in the query.
pub fn suggestion_id(
    kind: &str,
    folder_id: &str,
    rel_path: &str,
    size: i64,
    mtime: Option<&str>,
) -> String {
    let mut h = blake3::Hasher::new();
    for part in [kind, folder_id, rel_path] {
        h.update(part.as_bytes());
        h.update(&[0]);
    }
    h.update(&size.to_le_bytes());
    h.update(mtime.unwrap_or("").as_bytes());
    let hex = h.finalize().to_hex();
    format!("sg-{}", &hex[..32])
}

/// Register `fp_sid(kind, folder_id, rel_path, size, mtime)`.
pub(crate) fn register(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_scalar_function(
        "fp_sid",
        5,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let kind: String = ctx.get(0)?;
            let folder: String = ctx.get(1)?;
            let rel: String = ctx.get(2)?;
            let size: i64 = ctx.get(3)?;
            let mtime: Option<String> = ctx.get(4)?;
            Ok(suggestion_id(&kind, &folder, &rel, size, mtime.as_deref()))
        },
    )
}

/// What a query selects for: thresholds and cut-off times (RFC 3339).
#[derive(Debug, Clone)]
pub struct SuggestionQuery {
    pub scan_id: String,
    pub large_bytes: u64,
    /// `old`: modified before this.
    pub old_before: String,
    /// `temporary`: `.fporter-part` files modified before this.
    pub part_before: String,
}

/// One suggestion row.
#[derive(Debug, Clone)]
pub struct SuggestionRow {
    pub suggestion_id: String,
    pub file_id: String,
    pub name: String,
    pub rel_path: String,
    pub root: PathBuf,
    pub size: u64,
    pub modified_at: Option<String>,
    pub extension: Option<String>,
    /// `duplicates`: the copy that is kept, and the group's size.
    pub keep_id: Option<String>,
    pub keep_name: Option<String>,
    pub copies: Option<u32>,
}

impl SuggestionRow {
    pub fn abs_path(&self) -> PathBuf {
        rel_to_path(&self.root, &self.rel_path)
    }
}

/// `(FROM … WHERE …, ORDER BY …, args)` for one kind. Every kind leaves out
/// symlinks, cloud placeholders and removed rows. Columns available:
/// `fl.*`, `g.id`, `g.path`, and for duplicates `d.keep_id`, `d.keep_name`,
/// `d.n`.
fn kind_sql(
    kind: SuggestionKind,
    q: &SuggestionQuery,
) -> (String, &'static str, Vec<Box<dyn ToSql>>) {
    let base = "FROM files fl JOIN scans s ON s.id = fl.scan_id
        JOIN granted_folders g ON g.id = s.folder_id";
    let live =
        "fl.scan_id = ?1 AND fl.removed_at IS NULL AND fl.is_symlink = 0 AND fl.is_placeholder = 0";
    // Not hidden, not inside a hidden or dependency folder: a large or old
    // file under `.git` or `node_modules` isn't the user's to clean up.
    let visible = "fl.is_hidden = 0
        AND ('/' || fl.rel_path) NOT LIKE '%/.%'
        AND ('/' || fl.rel_path) NOT LIKE '%/node\\_modules/%' ESCAPE '\\'";
    let scan: Box<dyn ToSql> = Box::new(q.scan_id.clone());
    match kind {
        SuggestionKind::Large => (
            format!("{base} WHERE {live} AND {visible} AND fl.size_bytes >= ?2"),
            "fl.size_bytes DESC, fl.rel_path",
            vec![scan, Box::new(q.large_bytes.min(i64::MAX as u64) as i64)],
        ),
        SuggestionKind::Temporary => (
            format!(
                "{base} WHERE {live} AND fl.extension IN {TEMP_EXTS}
                   AND (fl.extension <> 'fporter-part' OR fl.modified_at < ?2)"
            ),
            "fl.size_bytes DESC, fl.rel_path",
            vec![scan, Box::new(q.part_before.clone())],
        ),
        SuggestionKind::Installer => (
            format!(
                "{base} WHERE {live} AND {visible} AND fl.modified_at < ?2
                 AND (('/' || lower(fl.rel_path)) LIKE '%/downloads/%'
                   OR ('/' || lower(fl.rel_path)) LIKE '%/desktop/%'
                   OR lower(replace(rtrim(g.path, '/\\'), '\\', '/')) LIKE '%/downloads'
                   OR lower(replace(rtrim(g.path, '/\\'), '\\', '/')) LIKE '%/desktop')
                 AND (lower(fl.extension) IN ('dmg', 'pkg', 'mpkg', 'iso', 'xip', 'msi')
                   OR ({} AND lower(fl.extension) = 'exe'
                     AND (lower(fl.name) LIKE '%setup%' OR lower(fl.name) LIKE '%installer%')))",
                if cfg!(windows) { "1" } else { "0" }
            ),
            "fl.size_bytes DESC, fl.rel_path",
            vec![scan, Box::new(q.part_before.clone())],
        ),
        SuggestionKind::Old => (
            // Visible files that aren't temporary (their own kind).
            format!(
                "{base} WHERE {live} AND {visible} AND fl.modified_at < ?2
                   AND (fl.extension IS NULL OR fl.extension NOT IN {TEMP_EXTS})"
            ),
            "fl.modified_at ASC, fl.rel_path",
            vec![scan, Box::new(q.old_before.clone())],
        ),
        SuggestionKind::Duplicates => (
            // Every copy except the one `duplicates_list` suggests keeping
            // (the same KEEP_ORDER), so the last copy is never suggested.
            format!(
                "FROM (SELECT id AS file_id, n, keep_id, keep_name, rn FROM (
                    SELECT f.id,
                      COUNT(*) OVER w AS n,
                      FIRST_VALUE(f.id) OVER (w ORDER BY {keep}) AS keep_id,
                      FIRST_VALUE(f.name) OVER (w ORDER BY {keep}) AS keep_name,
                      ROW_NUMBER() OVER (w ORDER BY {keep}) AS rn
                    FROM files f
                    WHERE f.scan_id = ?1 AND f.removed_at IS NULL AND f.content_hash IS NOT NULL
                    WINDOW w AS (PARTITION BY f.size_bytes, f.content_hash))
                  WHERE n > 1 AND rn > 1) d
                JOIN files fl ON fl.id = d.file_id
                JOIN scans s ON s.id = fl.scan_id
                JOIN granted_folders g ON g.id = s.folder_id
                WHERE {live}",
                keep = KEEP_ORDER.replace("fl.", "f.")
            ),
            "fl.size_bytes DESC, fl.content_hash, fl.rel_path",
            vec![scan],
        ),
    }
}

/// `AND <id> NOT IN dismissed`, only when something was dismissed (computing
/// IDs for every candidate row isn't free).
fn not_dismissed(kind: SuggestionKind) -> String {
    format!(
        " AND fp_sid('{}', g.id, fl.rel_path, fl.size_bytes, fl.modified_at)
           NOT IN (SELECT id FROM suggestion_dismissals)",
        kind_str(kind)
    )
}

impl Store {
    fn any_dismissed(&self) -> StoreResult<bool> {
        Ok(self.read().query_row(
            "SELECT EXISTS(SELECT 1 FROM suggestion_dismissals)",
            [],
            |r| r.get(0),
        )?)
    }

    /// Count and bytes of one kind's suggestions, dismissed ones left out.
    pub fn suggestion_totals(
        &self,
        kind: SuggestionKind,
        q: &SuggestionQuery,
    ) -> StoreResult<(u32, u64)> {
        let dismissed = self.any_dismissed()?;
        if kind == SuggestionKind::Duplicates && !dismissed {
            // Every copy but one per group: the Duplicates screen's totals
            // (indexed; ~20 ms on a 194K-file scan instead of ~2 s).
            let (groups, files, bytes) = self.dup_totals(&q.scan_id)?;
            return Ok((files.saturating_sub(groups), bytes));
        }
        let (mut from, _, args) = kind_sql(kind, q);
        if dismissed {
            from.push_str(&not_dismissed(kind));
        }
        let sql = format!("SELECT COUNT(*), COALESCE(SUM(fl.size_bytes), 0) {from}");
        let conn = self.read();
        let refs: Vec<&dyn ToSql> = args.iter().map(|a| a.as_ref()).collect();
        Ok(conn.query_row(&sql, refs.as_slice(), |r| {
            Ok((r.get(0)?, r.get::<_, i64>(1)? as u64))
        })?)
    }

    /// One page of a kind's suggestions, dismissed ones left out.
    pub fn suggestion_rows(
        &self,
        kind: SuggestionKind,
        q: &SuggestionQuery,
        offset: u32,
        limit: u32,
    ) -> StoreResult<Vec<SuggestionRow>> {
        if kind == SuggestionKind::Duplicates {
            return self.dup_suggestion_rows(q, offset, limit);
        }
        let (mut from, order, mut args) = kind_sql(kind, q);
        if self.any_dismissed()? {
            from.push_str(&not_dismissed(kind));
        }
        let dup = kind == SuggestionKind::Duplicates;
        let extra = if dup {
            "d.keep_id, d.keep_name, d.n"
        } else {
            "NULL, NULL, NULL"
        };
        let n = args.len();
        let sql = format!(
            "SELECT g.id, fl.id, fl.name, fl.rel_path, g.path, fl.size_bytes, fl.modified_at,
                fl.extension, {extra}
             {from} ORDER BY {order}, fl.id LIMIT ?{} OFFSET ?{}",
            n + 1,
            n + 2
        );
        args.push(Box::new(limit));
        args.push(Box::new(offset));
        let conn = self.read();
        let mut stmt = conn.prepare(&sql)?;
        let refs: Vec<&dyn ToSql> = args.iter().map(|a| a.as_ref()).collect();
        let kind = kind_str(kind);
        let rows = stmt
            .query_map(refs.as_slice(), |r| {
                let folder: String = r.get(0)?;
                let rel_path: String = r.get(3)?;
                let size: i64 = r.get(5)?;
                let modified_at: Option<String> = r.get(6)?;
                Ok(SuggestionRow {
                    suggestion_id: suggestion_id(
                        kind,
                        &folder,
                        &rel_path,
                        size,
                        modified_at.as_deref(),
                    ),
                    file_id: r.get(1)?,
                    name: r.get(2)?,
                    root: PathBuf::from(r.get::<_, String>(4)?),
                    rel_path,
                    size: size as u64,
                    modified_at,
                    extension: r.get(7)?,
                    keep_id: r.get(8)?,
                    keep_name: r.get(9)?,
                    copies: r.get(10)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Duplicate suggestions in the Duplicates screen's group order (most
    /// space to free first): every copy of each group except the one
    /// suggested to keep. Walks group keys (indexed) and loads only the groups
    /// that reach the requested page, so a page costs a few small queries
    /// instead of a window over every hashed file.
    fn dup_suggestion_rows(
        &self,
        q: &SuggestionQuery,
        offset: u32,
        limit: u32,
    ) -> StoreResult<Vec<SuggestionRow>> {
        const KEYS_CHUNK: u32 = 5000;
        let dismissed: HashSet<String> = if self.any_dismissed()? {
            let conn = self.read();
            let mut stmt = conn.prepare("SELECT id FROM suggestion_dismissals")?;
            let ids = stmt
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            ids
        } else {
            HashSet::new()
        };
        let mut skip = offset;
        let mut out = Vec::new();
        let mut key_offset = 0u32;
        loop {
            let keys = self.dup_group_keys(&q.scan_id, key_offset, KEYS_CHUNK)?;
            if keys.is_empty() {
                return Ok(out);
            }
            key_offset += keys.len() as u32;
            for (size, hash, n) in keys {
                let extra = n.saturating_sub(1);
                // Without dismissals a whole group can be skipped by count.
                if dismissed.is_empty() && skip >= extra {
                    skip -= extra;
                    continue;
                }
                let files = self.dup_group_files(&q.scan_id, size, &hash, None)?;
                let Some((keep, rest)) = files.split_first() else {
                    continue;
                };
                for f in rest {
                    if f.item.is_symlink || f.item.is_placeholder {
                        continue;
                    }
                    let id = suggestion_id(
                        "duplicates",
                        &f.folder_id,
                        &f.rel_path,
                        f.item.size_bytes as i64,
                        f.item.modified_at.as_deref(),
                    );
                    if dismissed.contains(&id) {
                        continue;
                    }
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    out.push(SuggestionRow {
                        suggestion_id: id,
                        file_id: f.item.id.clone(),
                        name: f.item.name.clone(),
                        rel_path: f.rel_path.clone(),
                        root: f.root.clone(),
                        size: f.item.size_bytes,
                        modified_at: f.item.modified_at.clone(),
                        extension: f.item.extension.clone(),
                        keep_id: Some(keep.item.id.clone()),
                        keep_name: Some(keep.item.name.clone()),
                        copies: Some(n),
                    });
                    if out.len() as u32 >= limit {
                        return Ok(out);
                    }
                }
            }
        }
    }

    /// Store dismissals; returns how many were new.
    pub fn suggestions_dismiss(&self, ids: &[String]) -> StoreResult<u32> {
        let now = fp_core::time::now();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let mut n = 0;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR IGNORE INTO suggestion_dismissals(id, dismissed_at) VALUES (?1, ?2)",
            )?;
            for id in ids {
                n += stmt.execute(params![id, now])? as u32;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    /// Remove dismissals (`None`: all of them); returns how many.
    pub fn suggestions_restore(&self, ids: Option<&[String]>) -> StoreResult<u32> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let n = match ids {
            None => tx.execute("DELETE FROM suggestion_dismissals", [])? as u32,
            Some(ids) => {
                let mut n = 0;
                let mut stmt =
                    tx.prepare_cached("DELETE FROM suggestion_dismissals WHERE id = ?1")?;
                for id in ids {
                    n += stmt.execute(params![id])? as u32;
                }
                drop(stmt);
                n
            }
        };
        tx.commit()?;
        Ok(n)
    }

    pub fn suggestions_dismissed_count(&self) -> StoreResult<u32> {
        Ok(self
            .read()
            .query_row("SELECT COUNT(*) FROM suggestion_dismissals", [], |r| {
                r.get(0)
            })?)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::{Duration, UNIX_EPOCH};

    use fp_core::dto::{FileKind, SuggestionKind};
    use fp_fs::scan::ScannedFile;

    use super::*;
    use crate::scans::ScanCounts;

    fn file(rel: &str, size: u64, mtime_s: u64) -> ScannedFile {
        let name = rel.rsplit('/').next().unwrap().to_string();
        ScannedFile {
            rel_path: rel.into(),
            extension: name.rsplit_once('.').map(|(_, e)| e.to_lowercase()),
            name,
            size_bytes: size,
            allocated_bytes: None,
            file_identity: None,
            hard_link_count: None,
            private_bytes: None,
            clone_identity: None,
            created: None,
            modified: Some(UNIX_EPOCH + Duration::from_secs(mtime_s)),
            kind: FileKind::Other,
            is_hidden: false,
            is_symlink: false,
            is_placeholder: false,
        }
    }

    fn query(scan: &str) -> SuggestionQuery {
        SuggestionQuery {
            scan_id: scan.into(),
            large_bytes: 1000,
            old_before: "1970-01-02T00:00:00Z".into(),
            part_before: "1970-01-03T00:00:00Z".into(),
        }
    }

    #[test]
    fn kinds_paging_and_dismissals() {
        let s = Store::open_in_memory().unwrap();
        let f = s.folder_grant(Path::new("/x"), "x").unwrap();
        s.scan_create("scan-1", "op", &f.id, false).unwrap();
        let day = 86_400;
        let mut hidden = file("a/.secret.bin", 5000, 10);
        hidden.is_hidden = true;
        let mut link = file("link.bin", 9000, 10);
        link.is_symlink = true;
        s.files_insert(
            "scan-1",
            &[
                file("big.mov", 5000, 10 * day),
                file("bigger.mov", 7000, 10 * day),
                file("dl.crdownload", 1, 10 * day),
                file("stale.zip.fporter-part", 2, day),
                file("fresh.zip.fporter-part", 2, 10 * day),
                file("ancient.txt", 3, 10),
                file(".git/objects/x", 3, 10),
                file("node_modules/p/index.js", 3, 10),
                hidden,
                link,
            ],
        )
        .unwrap();
        s.scan_complete("scan-1", ScanCounts::default()).unwrap();
        let q = query("scan-1");
        let names = |k| -> Vec<String> {
            s.suggestion_rows(k, &q, 0, 50)
                .unwrap()
                .into_iter()
                .map(|r| r.name)
                .collect()
        };
        assert_eq!(names(SuggestionKind::Large), ["bigger.mov", "big.mov"]);
        assert_eq!(
            names(SuggestionKind::Temporary),
            ["stale.zip.fporter-part", "dl.crdownload"]
        );
        assert_eq!(names(SuggestionKind::Old), ["ancient.txt"]);
        assert_eq!(
            s.suggestion_totals(SuggestionKind::Large, &q).unwrap(),
            (2, 12_000)
        );
        let page2 = s.suggestion_rows(SuggestionKind::Large, &q, 1, 1).unwrap();
        assert_eq!(page2[0].name, "big.mov");

        // Dismiss one; it's left out of rows and totals, and comes back when
        // restored.
        let id = page2[0].suggestion_id.clone();
        assert_eq!(s.suggestions_dismiss(&[id.clone(), id.clone()]).unwrap(), 1);
        assert_eq!(names(SuggestionKind::Large), ["bigger.mov"]);
        assert_eq!(
            s.suggestion_totals(SuggestionKind::Large, &q).unwrap(),
            (1, 7000)
        );
        // Another kind isn't affected by a large-file dismissal.
        assert_eq!(names(SuggestionKind::Temporary).len(), 2);
        assert_eq!(s.suggestions_restore(Some(&[id])).unwrap(), 1);
        assert_eq!(names(SuggestionKind::Large).len(), 2);
        assert_eq!(s.suggestions_restore(None).unwrap(), 0);
    }

    #[test]
    fn ids_change_with_size_or_mtime() {
        let a = suggestion_id("large", "fld-1", "a/b.mov", 10, Some("t1"));
        assert_eq!(
            a,
            suggestion_id("large", "fld-1", "a/b.mov", 10, Some("t1"))
        );
        assert_eq!(a.len(), 35);
        assert_ne!(
            a,
            suggestion_id("large", "fld-1", "a/b.mov", 11, Some("t1"))
        );
        assert_ne!(
            a,
            suggestion_id("large", "fld-1", "a/b.mov", 10, Some("t2"))
        );
        assert_ne!(a, suggestion_id("old", "fld-1", "a/b.mov", 10, Some("t1")));
    }

    #[test]
    fn installers_are_old_visible_downloads_and_support_dismissal() {
        let s = Store::open_in_memory().unwrap();
        let f = s.folder_grant(Path::new("/x"), "x").unwrap();
        s.scan_create("scan-installers", "op", &f.id, false)
            .unwrap();
        let mut link = file("Downloads/link.pkg", 20, 1);
        link.is_symlink = true;
        let mut cloud = file("Desktop/cloud.dmg", 20, 1);
        cloud.is_placeholder = true;
        s.files_insert(
            "scan-installers",
            &[
                file("Downloads/old.DMG", 30, 1),
                file("Desktop/sub/install.pkg", 20, 1),
                file("Downloads/new.iso", 40, 10 * 86_400),
                file("Documents/not-download.dmg", 50, 1),
                file("Downloads/.private/secret.dmg", 50, 1),
                file("Downloads/readme.zip", 50, 1),
                link,
                cloud,
            ],
        )
        .unwrap();
        let q = query("scan-installers");
        assert_eq!(
            s.suggestion_totals(SuggestionKind::Installer, &q).unwrap(),
            (2, 50)
        );
        let page = s
            .suggestion_rows(SuggestionKind::Installer, &q, 1, 1)
            .unwrap();
        assert_eq!(page[0].name, "install.pkg");
        s.suggestions_dismiss(&[page[0].suggestion_id.clone()])
            .unwrap();
        assert_eq!(
            s.suggestion_totals(SuggestionKind::Installer, &q).unwrap(),
            (1, 30)
        );
        s.suggestions_restore(None).unwrap();
        assert_eq!(
            s.suggestion_totals(SuggestionKind::Installer, &q).unwrap(),
            (2, 50)
        );

        let downloads = s
            .folder_grant(Path::new("/y/Downloads"), "Downloads")
            .unwrap();
        s.scan_create("scan-root-downloads", "op", &downloads.id, false)
            .unwrap();
        s.files_insert("scan-root-downloads", &[file("archive.xip", 10, 1)])
            .unwrap();
        let root_query = query("scan-root-downloads");
        assert_eq!(
            s.suggestion_totals(SuggestionKind::Installer, &root_query)
                .unwrap(),
            (1, 10)
        );
    }
    /// Timing on a real database, opened read-only and immutable (never
    /// migrated or written; the dismissals table lives in TEMP). Without
    /// migration 0011 the `temporary` kind runs without its partial index,
    /// so its time is a worst case.
    /// `FILEPORTER_BENCH_DB=/path/bench.db cargo test --release -p fp-store bench_suggestions -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_suggestions() {
        use rusqlite::OpenFlags;
        let Some(db) = std::env::var_os("FILEPORTER_BENCH_DB") else {
            eprintln!("set FILEPORTER_BENCH_DB");
            return;
        };
        let uri = format!("file:{}?mode=ro&immutable=1", Path::new(&db).display());
        let conn = rusqlite::Connection::open_with_flags(
            uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .unwrap();
        conn.execute_batch(
            "CREATE TEMP TABLE suggestion_dismissals (id TEXT PRIMARY KEY, dismissed_at TEXT NOT NULL)",
        )
        .unwrap();
        register(&conn).unwrap();
        let s = Store::from_connection_unmigrated(conn);
        let scan: String = s
            .conn()
            .query_row(
                "SELECT s.id FROM scans s WHERE s.status = 'completed'
                 ORDER BY (SELECT COUNT(*) FROM files f WHERE f.scan_id = s.id) DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let files: u32 = s
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM files WHERE scan_id = ?1",
                [&scan],
                |r| r.get(0),
            )
            .unwrap();
        let now = std::time::SystemTime::now();
        let q = SuggestionQuery {
            scan_id: scan,
            large_bytes: 500_000_000,
            old_before: fp_core::time::to_rfc3339(now - Duration::from_secs(365 * 86_400)),
            part_before: fp_core::time::to_rfc3339(now - Duration::from_secs(7 * 86_400)),
        };
        println!("scan with {files} files");
        for k in [
            SuggestionKind::Large,
            SuggestionKind::Temporary,
            SuggestionKind::Duplicates,
            SuggestionKind::Old,
        ] {
            let t = std::time::Instant::now();
            let (n, bytes) = s.suggestion_totals(k, &q).unwrap();
            let t_tot = t.elapsed();
            let t = std::time::Instant::now();
            let rows = s.suggestion_rows(k, &q, 0, 50).unwrap();
            let t_page = t.elapsed();
            let t = std::time::Instant::now();
            let deep = s.suggestion_rows(k, &q, n.saturating_sub(50), 50).unwrap();
            let t_deep = t.elapsed();
            println!(
                "{:<10} {n:>7} files {bytes:>15} bytes | totals {t_tot:>10.2?} | first page ({}) {t_page:>10.2?} | last page ({}) {t_deep:>10.2?}",
                kind_str(k),
                rows.len(),
                deep.len()
            );
        }
    }
    #[test]
    fn temporary_kind_uses_its_partial_index() {
        let s = Store::open_in_memory().unwrap();
        let (from, order, _) = kind_sql(SuggestionKind::Temporary, &query("scan-1"));
        let plan: Vec<String> = s
            .conn()
            .prepare(&format!(
                "EXPLAIN QUERY PLAN SELECT fl.id {from} ORDER BY {order}"
            ))
            .unwrap()
            .query_map(params!["scan-1", "x"], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plan.iter().any(|l| l.contains("files_scan_temp")),
            "{plan:?}"
        );
    }
}
