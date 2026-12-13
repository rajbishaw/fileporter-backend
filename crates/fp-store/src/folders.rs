//! Granted folders: the only places FilePorter reads or changes files.

use std::path::{Path, PathBuf};

use fp_core::dto::GrantedFolder;
use fp_core::ids;
use rusqlite::{params, OptionalExtension, Row};

use crate::{Store, StoreResult};

#[derive(Debug, Clone, PartialEq)]
pub struct FolderRecord {
    pub id: String,
    pub path: PathBuf,
    pub display_name: String,
    pub granted_at: String,
}

impl FolderRecord {
    /// DTO for the UI; `available` reflects whether the folder exists now.
    pub fn to_dto(&self) -> GrantedFolder {
        GrantedFolder {
            id: self.id.clone(),
            display_name: self.display_name.clone(),
            path: self.path.to_string_lossy().into_owned(),
            granted_at: self.granted_at.clone(),
            available: self.path.is_dir(),
        }
    }

    fn from_row(r: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?,
            path: PathBuf::from(r.get::<_, String>(1)?),
            display_name: r.get(2)?,
            granted_at: r.get(3)?,
        })
    }
}

const COLS: &str = "id, path, display_name, granted_at";

impl Store {
    /// Record a grant. Granting a path that is already granted returns the
    /// existing record instead of a duplicate.
    pub fn folder_grant(&self, path: &Path, display_name: &str) -> StoreResult<FolderRecord> {
        // Never store the Windows verbatim form (`\\?\C:\…`) when the plain
        // one means the same folder.
        let path = &fp_fs::paths::simplified(path);
        let path_str = path.to_string_lossy();
        let conn = self.conn();
        if let Some(existing) = conn
            .query_row(
                &format!(
                    "SELECT {COLS} FROM granted_folders WHERE path = ?1 AND revoked_at IS NULL"
                ),
                params![path_str],
                FolderRecord::from_row,
            )
            .optional()?
        {
            return Ok(existing);
        }
        let rec = FolderRecord {
            id: ids::new_id(ids::FOLDER),
            path: path.to_path_buf(),
            display_name: display_name.to_string(),
            granted_at: fp_core::time::now(),
        };
        conn.execute(
            "INSERT INTO granted_folders(id, path, display_name, granted_at) VALUES (?1, ?2, ?3, ?4)",
            params![rec.id, path_str, rec.display_name, rec.granted_at],
        )?;
        Ok(rec)
    }

    /// Active (not revoked) grants, oldest first.
    pub fn folders_list(&self) -> StoreResult<Vec<FolderRecord>> {
        let conn = self.read();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM granted_folders WHERE revoked_at IS NULL ORDER BY granted_at, id"
        ))?;
        let rows = stmt
            .query_map([], FolderRecord::from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn folder_get(&self, id: &str) -> StoreResult<Option<FolderRecord>> {
        Ok(self
            .read()
            .query_row(
                &format!("SELECT {COLS} FROM granted_folders WHERE id = ?1 AND revoked_at IS NULL"),
                params![id],
                FolderRecord::from_row,
            )
            .optional()?)
    }

    /// Revoke a grant. Returns `false` if it wasn't active. Scans of the
    /// folder are kept for history but can no longer be used.
    pub fn folder_revoke(&self, id: &str) -> StoreResult<bool> {
        let n = self.conn().execute(
            "UPDATE granted_folders SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
            params![id, fp_core::time::now()],
        )?;
        Ok(n > 0)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::Store;

    #[test]
    fn grant_is_idempotent_and_revocable() {
        let s = Store::open_in_memory().unwrap();
        let a = s
            .folder_grant(Path::new("/Users/alex/Downloads"), "Downloads")
            .unwrap();
        let again = s
            .folder_grant(Path::new("/Users/alex/Downloads"), "Downloads")
            .unwrap();
        assert_eq!(a, again);
        assert_eq!(s.folders_list().unwrap().len(), 1);

        assert!(s.folder_revoke(&a.id).unwrap());
        assert!(!s.folder_revoke(&a.id).unwrap());
        assert!(s.folder_get(&a.id).unwrap().is_none());
        assert!(s.folders_list().unwrap().is_empty());

        // Re-granting after revoke creates a fresh grant.
        let b = s
            .folder_grant(Path::new("/Users/alex/Downloads"), "Downloads")
            .unwrap();
        assert_ne!(a.id, b.id);
    }
}
