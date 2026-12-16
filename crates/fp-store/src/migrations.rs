use rusqlite::Connection;

use crate::{StoreError, StoreResult};

/// Ordered migrations. Never edit a released script; append a new one.
pub(crate) const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_init.sql"),
    include_str!("../migrations/0002_file_name_key.sql"),
    include_str!("../migrations/0003_transfer_error_message.sql"),
    include_str!("../migrations/0004_organise_extras.sql"),
    include_str!("../migrations/0005_slim_indexes.sql"),
    include_str!("../migrations/0006_query_indexes.sql"),
    include_str!("../migrations/0007_duplicate_groups.sql"),
    include_str!("../migrations/0008_transfer_resume.sql"),
    include_str!("../migrations/0009_project_aware_duplicates.sql"),
    include_str!("../migrations/0010_tabs.sql"),
    include_str!("../migrations/0011_frontend_requests.sql"),
    include_str!("../migrations/0012_scan_protected_paths.sql"),
    include_str!("../migrations/0013_file_allocations.sql"),
    include_str!("../migrations/0014_apfs_clone_accounting.sql"),
];

pub const LATEST: i64 = MIGRATIONS.len() as i64;

pub fn run(conn: &mut Connection) -> StoreResult<()> {
    run_with(conn, MIGRATIONS)
}

/// Apply `migrations` past the current version, each in its own
/// transaction: a failing script is rolled back whole and leaves the
/// database at the previous version.
pub(crate) fn run_with(conn: &mut Connection, migrations: &[&str]) -> StoreResult<()> {
    let latest = migrations.len() as i64;
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current > latest {
        return Err(StoreError::TooNew {
            found: current,
            supported: latest,
        });
    }
    for (i, sql) in migrations.iter().enumerate().skip(current as usize) {
        let version = i as i64 + 1;
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
        tracing::info!(version, "applied database migration");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_newer_schema() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", LATEST + 1)
            .unwrap();
        assert!(matches!(run(&mut conn), Err(StoreError::TooNew { .. })));
    }
}
