//! Local SQLite database for FilePorter.
//!
//! One file in the app data directory. Migrations are embedded SQL scripts
//! applied in order and tracked with `PRAGMA user_version`. Access is
//! synchronous; callers in async code should use `spawn_blocking`.

pub mod devices;
pub mod dupes;
pub mod files;
pub mod folders;
mod migrations;
pub mod ops;
pub mod resume;
pub mod rules;
pub mod scans;
pub mod settings;
pub mod suggestions;
pub mod transfers;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use fp_core::AppError;
use rusqlite::Connection;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("stored JSON is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("database schema version {found} is newer than this app supports ({supported})")]
    TooNew { found: i64, supported: i64 },
}

impl From<StoreError> for AppError {
    fn from(e: StoreError) -> Self {
        tracing::error!(error = %e, "store error");
        AppError::internal("FilePorter couldn't read or update its local database.")
    }
}

pub type StoreResult<T> = Result<T, StoreError>;

/// Handle to the database. Cheap to share behind an `Arc`.
/// Largest WAL file kept between checkpoints.
const JOURNAL_LIMIT: i64 = 8 * 1024 * 1024;

pub struct Store {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
}

impl Store {
    /// Open (creating if needed) the database at `path` and migrate it.
    pub fn open(path: &Path) -> StoreResult<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn, Some(path.to_path_buf()))
    }

    /// In-memory database, for tests.
    pub fn open_in_memory() -> StoreResult<Self> {
        Self::init(Connection::open_in_memory()?, None)
    }

    /// Benchmarks only: read a database file without writing to it (opened
    /// with `immutable=1`), as if it were migrated to the current schema.
    /// Each of its tables is shown through a temporary view over an empty,
    /// migrated in-memory database; columns it lacks read as their default.
    /// `plans` stays a real (empty) table so previews can be saved.
    #[doc(hidden)]
    pub fn open_snapshot(path: &Path) -> StoreResult<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self::init(conn, None)?;
        {
            let conn = store.conn();
            let uri = format!("file:{}?immutable=1", path.display());
            conn.execute("ATTACH DATABASE ?1 AS snap", rusqlite::params![uri])?;
            let tables: Vec<String> = {
                let mut st = conn.prepare(
                    "SELECT name FROM snap.sqlite_master WHERE type = 'table'
                       AND name NOT LIKE 'sqlite_%' AND name <> 'plans'",
                )?;
                let rows = st
                    .query_map([], |r| r.get(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            let cols = |schema: &str, t: &str| -> StoreResult<Vec<(String, Option<String>)>> {
                let mut st = conn.prepare(&format!("PRAGMA {schema}.table_info(\"{t}\")"))?;
                let rows = st
                    .query_map([], |r| {
                        Ok((r.get::<_, String>(1)?, r.get::<_, Option<String>>(4)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            };
            for t in tables {
                let have: Vec<String> = cols("snap", &t)?.into_iter().map(|c| c.0).collect();
                let want = cols("main", &t)?;
                if want.is_empty() {
                    continue;
                }
                let select: Vec<String> = want
                    .iter()
                    .map(|(c, dflt)| {
                        if have.contains(c) {
                            format!("\"{c}\"")
                        } else {
                            format!("{} AS \"{c}\"", dflt.as_deref().unwrap_or("NULL"))
                        }
                    })
                    .collect();
                // Queries order by `rowid`: keep it (every table has one).
                conn.execute_batch(&format!(
                    "CREATE TEMP VIEW \"{t}\" AS SELECT rowid AS rowid, {} FROM snap.\"{t}\"",
                    select.join(", ")
                ))?;
            }
        }
        Ok(store)
    }

    /// Wrap a connection as is: no pragmas, no migration. For read-only
    /// benches against a copy-free real database.
    #[cfg(test)]
    pub(crate) fn from_connection_unmigrated(conn: Connection) -> Self {
        Self {
            conn: Mutex::new(conn),
            path: None,
        }
    }

    fn init(mut conn: Connection, path: Option<PathBuf>) -> StoreResult<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let mut convert = false;
        if path.is_some() {
            // Give space back as scans are replaced (a new database picks this
            // up before its first table; an older one is converted below).
            let auto_vacuum: i64 = conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
            if auto_vacuum != 2 {
                conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
                let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
                convert = version > 0;
            }
            // WAL keeps readers unblocked while the executor writes journal rows.
            conn.pragma_update(None, "journal_mode", "WAL")?;
            conn.pragma_update(None, "synchronous", "NORMAL")?;
            // Truncate the WAL file after checkpoints instead of keeping its
            // largest size forever.
            conn.pragma_update(None, "journal_size_limit", JOURNAL_LIMIT)?;
            conn.pragma_update(None, "temp_store", "MEMORY")?;
        }
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        suggestions::register(&conn)?;
        if let Some(p) = &path {
            backup_before_migrating(&conn, p)?;
        }
        migrations::run(&mut conn)?;
        if convert {
            // One-off rewrite of a database created before auto-vacuum.
            // The rebuilt copy goes to a temporary file, not memory: with
            // temp_store=MEMORY a 200 MB database peaked the app at ~230 MB.
            conn.execute_batch("PRAGMA temp_store = FILE; VACUUM; PRAGMA temp_store = MEMORY;")?;
            tracing::info!("database compacted and switched to incremental auto-vacuum");
        }
        let store = Self {
            conn: Mutex::new(conn),
            path,
        };
        store.compact();
        Ok(store)
    }

    /// Return free pages to the OS and shrink the WAL. Cheap; called after
    /// large deletes (a scan replacing the previous one, an aborted scan).
    pub fn compact(&self) {
        if self.path.is_none() {
            return;
        }
        let conn = self.conn();
        // incremental_vacuum frees pages as it is stepped: run it to the end.
        let res = conn
            .prepare("PRAGMA incremental_vacuum")
            .and_then(|mut st| {
                let mut rows = st.query([])?;
                while rows.next()?.is_some() {}
                Ok(())
            })
            .and_then(|_| conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())));
        if let Err(e) = res {
            tracing::debug!(error = %e, "compact skipped");
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn schema_version(&self) -> StoreResult<i64> {
        Ok(self
            .conn()
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    /// Lock the connection. Keep the guard short-lived.
    pub(crate) fn conn(&self) -> MutexGuard<'_, Connection> {
        // A poisoned lock means a panic mid-query; the connection itself is
        // still valid (SQLite rolls back the open transaction).
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Backups of the database taken before a schema upgrade that are kept.
const BACKUPS_KEPT: usize = 2;

/// Before upgrading an existing database, copy it to
/// `<file>.pre-<new version>.bak` next to it (keeping the newest
/// [`BACKUPS_KEPT`]). Each migration also runs in its own transaction, so a
/// failed one leaves the database at the previous version; the copy is for
/// a migration that succeeds but turns out wrong. Restore by quitting the
/// app and copying the backup over the database file.
fn backup_before_migrating(conn: &Connection, path: &Path) -> StoreResult<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version == 0 || version >= migrations::LATEST {
        return Ok(());
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "fileporter.db".into());
    let backup = path.with_file_name(format!("{name}.pre-{}.bak", migrations::LATEST));
    let _ = std::fs::remove_file(&backup);
    // VACUUM INTO writes a consistent, compact copy (WAL contents included).
    match conn.execute("VACUUM INTO ?1", [backup.to_string_lossy()]) {
        Ok(_) => tracing::info!(
            from = version,
            to = migrations::LATEST,
            "database backed up before upgrade"
        ),
        Err(e) => {
            tracing::warn!(error = %e, "database backup before upgrade failed; upgrading anyway");
            return Ok(());
        }
    }
    prune_backups(path, &name);
    Ok(())
}

/// Keep only the newest [`BACKUPS_KEPT`] `<name>.pre-*.bak` files.
fn prune_backups(path: &Path, name: &str) {
    let Some(dir) = path.parent() else { return };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let prefix = format!("{name}.pre-");
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with(&prefix) && n.ends_with(".bak")
        })
        .map(|e| {
            let at = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            (at, e.path())
        })
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    for (_, old) in found.into_iter().skip(BACKUPS_KEPT) {
        let _ = std::fs::remove_file(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An older database is copied before it's upgraded, and only the newest
    /// two copies are kept.
    #[test]
    fn upgrade_backs_up_the_old_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fileporter.db");
        {
            let mut conn = Connection::open(&path).unwrap();
            migrations::run_with(&mut conn, &migrations::MIGRATIONS[..3]).unwrap();
            conn.execute("INSERT INTO settings(key, value) VALUES ('k', '1')", [])
                .unwrap();
        }
        for (i, stale) in ["fileporter.db.pre-1.bak", "fileporter.db.pre-2.bak"]
            .iter()
            .enumerate()
        {
            let p = dir.path().join(stale);
            std::fs::write(&p, b"old").unwrap();
            let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000 + i as u64);
            std::fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), migrations::LATEST);
        let backup = dir
            .path()
            .join(format!("fileporter.db.pre-{}.bak", migrations::LATEST));
        let copy = Connection::open(&backup).unwrap();
        let v: i64 = copy
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, 3, "the copy is the database before the upgrade");
        let kept: String = copy
            .query_row("SELECT value FROM settings WHERE key = 'k'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(kept, "1");
        assert!(!dir.path().join("fileporter.db.pre-1.bak").exists());
        assert!(dir.path().join("fileporter.db.pre-2.bak").exists());
        // Opening an up-to-date database takes no copy. (Close both
        // connections first: Windows won't delete an open file.)
        drop(copy);
        drop(store);
        std::fs::remove_file(&backup).unwrap();
        Store::open(&path).unwrap();
        assert!(!backup.exists());
    }

    /// A migration that fails part-way is rolled back whole: the database
    /// stays at the previous version, usable, and opens again later.
    #[test]
    fn failed_migration_leaves_the_database_usable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fileporter.db");
        let mut conn = Connection::open(&path).unwrap();
        migrations::run_with(&mut conn, &migrations::MIGRATIONS[..2]).unwrap();
        conn.execute("INSERT INTO settings(key, value) VALUES ('k', '1')", [])
            .unwrap();
        let broken = [
            migrations::MIGRATIONS[0],
            migrations::MIGRATIONS[1],
            "CREATE TABLE half_done(x); ALTER TABLE files ADD COLUMN y TEXT; SELEC oops;",
        ];
        assert!(migrations::run_with(&mut conn, &broken).is_err());
        let v: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, 2);
        let half: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'half_done'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(half, 0, "nothing from the failed migration remains");
        drop(conn);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), migrations::LATEST);
        let kept: String = store
            .conn()
            .query_row("SELECT value FROM settings WHERE key = 'k'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(kept, "1");
    }

    #[test]
    fn opens_and_migrates_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("fileporter.db");
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), migrations::LATEST);

        // Reopening is a no-op migration.
        drop(store);
        let again = Store::open(&path).unwrap();
        assert_eq!(again.schema_version().unwrap(), migrations::LATEST);
    }

    #[test]
    fn creates_all_tables() {
        let store = Store::open_in_memory().unwrap();
        let conn = store.conn();
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .unwrap();
        let names: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        for t in [
            "devices",
            "files",
            "granted_folders",
            "journal",
            "operations",
            "plans",
            "rules",
            "scans",
            "settings",
            "transfer_items",
            "transfer_resume",
            "transfer_resume_done",
            "transfers",
        ] {
            assert!(names.iter().any(|n| n == t), "missing table {t}");
        }
    }
}
