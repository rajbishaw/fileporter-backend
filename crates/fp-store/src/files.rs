//! Scanned file rows: batch insert during a scan, then filtered, sorted,
//! paged listing for the file browser.

use std::path::PathBuf;

use fp_core::dto::{FileItem, FileKind, FileListRequest, FileSortKey, Page, SortDirection};
use fp_core::{ids, AppError};
use fp_fs::scan::{rel_to_path, ScannedFile};
use rusqlite::{params, OptionalExtension, Row, ToSql};

use crate::{Store, StoreResult};

pub const DEFAULT_PAGE: u32 = 50;
pub const MAX_PAGE: u32 = 500;

/// A file row joined with its scan root, so callers can build the real path.
#[derive(Debug, Clone)]
pub struct FileRecord {
    pub item: FileItem,
    pub rel_path: String,
    pub folder_id: String,
    pub root: PathBuf,
    pub is_hidden: bool,
    pub content_hash: Option<String>,
}

impl FileRecord {
    pub fn abs_path(&self) -> PathBuf {
        rel_to_path(&self.root, &self.rel_path)
    }
}

fn kind_str(k: FileKind) -> &'static str {
    match k {
        FileKind::Document => "document",
        FileKind::Image => "image",
        FileKind::Video => "video",
        FileKind::Audio => "audio",
        FileKind::Archive => "archive",
        FileKind::Code => "code",
        FileKind::Other => "other",
    }
}

fn kind_from(s: &str) -> FileKind {
    match s {
        "document" => FileKind::Document,
        "image" => FileKind::Image,
        "video" => FileKind::Video,
        "audio" => FileKind::Audio,
        "archive" => FileKind::Archive,
        "code" => FileKind::Code,
        _ => FileKind::Other,
    }
}

/// Columns read by [`file_from_row`], in order.
const SELECT: &str =
    "SELECT fl.id, fl.name, fl.rel_path, fl.extension, fl.size_bytes, fl.created_at,
        fl.modified_at, fl.file_kind, fl.is_placeholder, fl.is_symlink, fl.is_hidden,
        fl.content_hash, g.id, g.path
    FROM files fl
    JOIN scans s ON s.id = fl.scan_id
    JOIN granted_folders g ON g.id = s.folder_id";

fn file_from_row(r: &Row<'_>) -> rusqlite::Result<FileRecord> {
    let rel_path: String = r.get(2)?;
    let root = PathBuf::from(r.get::<_, String>(13)?);
    let mut location: Vec<String> = rel_path.split('/').map(str::to_string).collect();
    location.pop(); // the file name itself
    let item = FileItem {
        id: r.get(0)?,
        name: r.get(1)?,
        path: rel_to_path(&root, &rel_path).to_string_lossy().into_owned(),
        location,
        extension: r.get(3)?,
        size_bytes: r.get::<_, i64>(4)? as u64,
        created_at: r.get(5)?,
        modified_at: r.get(6)?,
        file_kind: kind_from(&r.get::<_, String>(7)?),
        is_placeholder: r.get(8)?,
        is_symlink: r.get(9)?,
    };
    Ok(FileRecord {
        item,
        rel_path,
        is_hidden: r.get(10)?,
        content_hash: r.get(11)?,
        folder_id: r.get(12)?,
        root,
    })
}

/// Escape `%`, `_` and `\` for a `LIKE … ESCAPE '\'` pattern.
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

/// Cursors are opaque to the UI; internally `o<offset>`. Scan results don't
/// change after completion, so offsets are stable.
pub(crate) fn parse_cursor(c: Option<&str>) -> Result<u32, AppError> {
    match c {
        None => Ok(0),
        Some(c) => c
            .strip_prefix('o')
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| AppError::invalid_input("Invalid page cursor.")),
    }
}

impl Store {
    /// Insert scanned files for `scan_id` in one transaction.
    pub fn files_insert(&self, scan_id: &str, files: &[ScannedFile]) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO files(id, scan_id, rel_path, name, name_key, extension, size_bytes,
                    created_at, modified_at, file_kind, is_hidden, is_symlink, is_placeholder)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )?;
            for f in files {
                stmt.execute(params![
                    ids::new_id(ids::FILE),
                    scan_id,
                    f.rel_path,
                    f.name,
                    fp_core::text::name_key(&f.name),
                    f.extension,
                    f.size_bytes as i64,
                    f.created.map(fp_core::time::to_rfc3339),
                    f.modified.map(fp_core::time::to_rfc3339),
                    kind_str(f.kind),
                    f.is_hidden,
                    f.is_symlink,
                    f.is_placeholder,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// One page of a scan's files. Returns `Ok(Err(..))` for bad input so the
    /// caller can tell validation errors from database errors.
    pub fn files_list(
        &self,
        req: &FileListRequest,
    ) -> StoreResult<Result<Page<FileItem>, AppError>> {
        let offset = match parse_cursor(req.page.cursor.as_deref()) {
            Ok(o) => o,
            Err(e) => return Ok(Err(e)),
        };
        let limit = req.page.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);

        let mut sql = format!("{SELECT} WHERE fl.scan_id = ?");
        let mut args: Vec<Box<dyn ToSql>> = vec![Box::new(req.scan_id.clone())];
        if let Some(kind) = req.kind {
            sql.push_str(" AND fl.file_kind = ?");
            args.push(Box::new(kind_str(kind)));
        }
        if let Some(q) = req
            .query
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
        {
            sql.push_str(" AND fl.name_key LIKE ? ESCAPE '\\'");
            args.push(Box::new(format!(
                "%{}%",
                like_escape(&fp_core::text::name_key(q))
            )));
        }
        let dir = match req.direction.unwrap_or(SortDirection::Asc) {
            SortDirection::Asc => "ASC",
            SortDirection::Desc => "DESC",
        };
        let order = match req.sort.unwrap_or(FileSortKey::Name) {
            FileSortKey::Name => format!("fl.name_key {dir}"),
            FileSortKey::Kind => format!("fl.file_kind {dir}, fl.name_key ASC"),
            FileSortKey::Size => format!("fl.size_bytes {dir}, fl.name_key ASC"),
            // Files without a timestamp sort last either way.
            FileSortKey::Modified => {
                format!("fl.modified_at IS NULL, fl.modified_at {dir}, fl.name_key ASC")
            }
            FileSortKey::Location => format!("fl.rel_path {dir}"),
        };
        // Fetch one extra row to know whether there is a next page.
        sql.push_str(&format!(" ORDER BY {order}, fl.id ASC LIMIT ? OFFSET ?"));
        args.push(Box::new(limit + 1));
        args.push(Box::new(offset));

        let conn = self.conn();
        let mut stmt = conn.prepare(&sql)?;
        let refs: Vec<&dyn ToSql> = args.iter().map(|a| a.as_ref()).collect();
        let mut items: Vec<FileItem> = stmt
            .query_map(refs.as_slice(), file_from_row)?
            .map(|r| r.map(|f| f.item))
            .collect::<Result<_, _>>()?;
        let next_cursor = (items.len() > limit as usize).then(|| {
            items.truncate(limit as usize);
            format!("o{}", offset + limit)
        });
        Ok(Ok(Page { items, next_cursor }))
    }

    /// A file by ID, only if its folder is still granted.
    /// Every file in a scan, by relative path.
    pub fn files_for_scan(&self, scan_id: &str) -> StoreResult<Vec<FileRecord>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "{SELECT} WHERE fl.scan_id = ?1 ORDER BY fl.rel_path"
        ))?;
        let rows = stmt
            .query_map(params![scan_id], file_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// A file was moved inside its scanned folder: keep the result current.
    pub fn file_relocate(&self, file_id: &str, new_rel: &str) -> StoreResult<()> {
        let name = new_rel.rsplit('/').next().unwrap_or(new_rel);
        self.conn().execute(
            "UPDATE files SET rel_path = ?2, name = ?3, name_key = ?4 WHERE id = ?1",
            params![file_id, new_rel, name, fp_core::text::name_key(name)],
        )?;
        Ok(())
    }

    /// A file left its scanned folder.
    pub fn file_remove(&self, file_id: &str) -> StoreResult<()> {
        self.conn()
            .execute("DELETE FROM files WHERE id = ?1", params![file_id])?;
        Ok(())
    }

    /// File count and bytes per kind for a scan.
    pub fn kind_totals(&self, scan_id: &str) -> StoreResult<Vec<(FileKind, u32, u64)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT file_kind, COUNT(*), COALESCE(SUM(size_bytes), 0) FROM files WHERE scan_id = ?1 GROUP BY file_kind",
        )?;
        let rows = stmt
            .query_map(params![scan_id], |r| {
                Ok((
                    kind_from(&r.get::<_, String>(0)?),
                    r.get::<_, u32>(1)?,
                    r.get::<_, i64>(2)? as u64,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn file_get(&self, file_id: &str) -> StoreResult<Option<FileRecord>> {
        Ok(self
            .conn()
            .query_row(
                &format!("{SELECT} WHERE fl.id = ?1 AND g.revoked_at IS NULL"),
                params![file_id],
                file_from_row,
            )
            .optional()?)
    }

    pub fn files_count(&self, scan_id: &str) -> StoreResult<u32> {
        Ok(self.conn().query_row(
            "SELECT COUNT(*) FROM files WHERE scan_id = ?1",
            params![scan_id],
            |r| r.get(0),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::{Duration, UNIX_EPOCH};

    use fp_core::dto::{FileKind, FileListRequest, FileSortKey, PageRequest, SortDirection};
    use fp_fs::scan::ScannedFile;

    use crate::scans::{ScanCounts, ScanStatus};
    use crate::Store;

    fn file(rel: &str, size: u64, kind: FileKind, mtime: Option<u64>) -> ScannedFile {
        let name = rel.rsplit('/').next().unwrap().to_string();
        ScannedFile {
            rel_path: rel.into(),
            extension: name.rsplit_once('.').map(|(_, e)| e.to_lowercase()),
            name,
            size_bytes: size,
            created: None,
            modified: mtime.map(|s| UNIX_EPOCH + Duration::from_secs(s)),
            kind,
            is_hidden: false,
            is_symlink: false,
            is_placeholder: false,
        }
    }

    fn setup() -> (Store, String) {
        let s = Store::open_in_memory().unwrap();
        let f = s
            .folder_grant(Path::new("/Users/alex/Downloads"), "Downloads")
            .unwrap();
        s.scan_create("scan-1", "op-1", &f.id, false).unwrap();
        s.files_insert(
            "scan-1",
            &[
                file(
                    "Work/Q3 Board Deck.pptx",
                    8_400_000,
                    FileKind::Document,
                    Some(300),
                ),
                file("IMG_4021.heic", 3_100_000, FileKind::Image, Some(100)),
                file(
                    "Re\u{301}sume\u{301}.pdf",
                    180_000,
                    FileKind::Document,
                    None,
                ),
                file("100%_done.txt", 10, FileKind::Document, Some(200)),
                file("notes.txt", 20, FileKind::Document, Some(50)),
            ],
        )
        .unwrap();
        s.scan_complete(
            "scan-1",
            ScanCounts {
                files: 5,
                folders: 1,
                bytes: 11_680_030,
                skipped: 0,
            },
        )
        .unwrap();
        (s, f.id)
    }

    fn req(f: impl FnOnce(&mut FileListRequest)) -> FileListRequest {
        let mut r = FileListRequest {
            scan_id: "scan-1".into(),
            kind: None,
            query: None,
            sort: None,
            direction: None,
            page: PageRequest::default(),
        };
        f(&mut r);
        r
    }

    fn names(s: &Store, r: FileListRequest) -> Vec<String> {
        s.files_list(&r)
            .unwrap()
            .unwrap()
            .items
            .into_iter()
            .map(|i| i.name)
            .collect()
    }

    #[test]
    fn default_sort_is_name_case_insensitive() {
        let (s, _) = setup();
        assert_eq!(
            names(&s, req(|_| {})),
            vec![
                "100%_done.txt",
                "IMG_4021.heic",
                "notes.txt",
                "Q3 Board Deck.pptx",
                "Re\u{301}sume\u{301}.pdf"
            ]
        );
    }

    #[test]
    fn sort_by_size_desc_and_modified_nulls_last() {
        let (s, _) = setup();
        let by_size = names(
            &s,
            req(|r| {
                r.sort = Some(FileSortKey::Size);
                r.direction = Some(SortDirection::Desc);
            }),
        );
        assert_eq!(by_size[0], "Q3 Board Deck.pptx");
        let by_mod = names(
            &s,
            req(|r| {
                r.sort = Some(FileSortKey::Modified);
                r.direction = Some(SortDirection::Desc);
            }),
        );
        assert_eq!(by_mod.first().unwrap(), "Q3 Board Deck.pptx");
        assert_eq!(by_mod.last().unwrap(), "Re\u{301}sume\u{301}.pdf");
    }

    #[test]
    fn filter_and_unicode_insensitive_search() {
        let (s, _) = setup();
        assert_eq!(
            names(&s, req(|r| r.kind = Some(FileKind::Image))),
            vec!["IMG_4021.heic"]
        );
        // NFC query matches the NFD-stored name.
        assert_eq!(names(&s, req(|r| r.query = Some("RÉSUMÉ".into()))).len(), 1);
        // LIKE wildcards in the query are literal.
        assert_eq!(
            names(&s, req(|r| r.query = Some("%_".into()))),
            vec!["100%_done.txt"]
        );
        assert!(names(&s, req(|r| r.query = Some("zzz".into()))).is_empty());
    }

    #[test]
    fn paging_with_cursor() {
        let (s, _) = setup();
        let p1 = s
            .files_list(&req(|r| r.page.limit = Some(2)))
            .unwrap()
            .unwrap();
        assert_eq!(p1.items.len(), 2);
        let c = p1.next_cursor.clone().unwrap();
        let p2 = s
            .files_list(&req(|r| {
                r.page.limit = Some(2);
                r.page.cursor = Some(c);
            }))
            .unwrap()
            .unwrap();
        let p3 = s
            .files_list(&req(|r| {
                r.page.limit = Some(2);
                r.page.cursor = p2.next_cursor.clone();
            }))
            .unwrap()
            .unwrap();
        assert_eq!(p3.items.len(), 1);
        assert!(p3.next_cursor.is_none());
        let bad = s
            .files_list(&req(|r| r.page.cursor = Some("nope".into())))
            .unwrap();
        assert!(bad.is_err());
    }

    #[test]
    fn items_have_paths_and_locations() {
        let (s, _) = setup();
        let page = s
            .files_list(&req(|r| r.query = Some("deck".into())))
            .unwrap()
            .unwrap();
        let deck = &page.items[0];
        assert_eq!(deck.location, vec!["Work"]);
        assert_eq!(
            Path::new(&deck.path),
            Path::new("/Users/alex/Downloads/Work/Q3 Board Deck.pptx")
        );
        assert_eq!(deck.modified_at.as_deref(), Some("1970-01-01T00:05:00Z"));
        let rec = s.file_get(&deck.id).unwrap().unwrap();
        assert_eq!(rec.rel_path, "Work/Q3 Board Deck.pptx");
    }

    #[test]
    fn new_scan_replaces_old_and_abort_cleans_up() {
        let (s, folder) = setup();
        assert_eq!(s.scan_latest().unwrap().unwrap().scan_id, "scan-1");

        s.scan_create("scan-2", "op-2", &folder, false).unwrap();
        s.files_insert("scan-2", &[file("a.txt", 1, FileKind::Document, None)])
            .unwrap();
        s.scan_abort("scan-2", ScanStatus::Cancelled).unwrap();
        assert_eq!(s.files_count("scan-2").unwrap(), 0);
        assert_eq!(
            s.scan_latest().unwrap().unwrap().scan_id,
            "scan-1",
            "cancelled scan keeps the old results"
        );

        s.scan_create("scan-3", "op-3", &folder, false).unwrap();
        s.files_insert("scan-3", &[file("b.txt", 1, FileKind::Document, None)])
            .unwrap();
        s.scan_complete(
            "scan-3",
            ScanCounts {
                files: 1,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(s.scan_latest().unwrap().unwrap().scan_id, "scan-3");
        assert_eq!(
            s.files_count("scan-1").unwrap(),
            0,
            "older scan's rows are removed"
        );
        assert!(s.scan_get("scan-1").unwrap().is_none());
    }

    #[test]
    fn interrupted_scans_are_reconciled() {
        let (s, folder) = setup();
        s.scan_create("scan-9", "op-9", &folder, false).unwrap();
        s.files_insert("scan-9", &[file("x.txt", 1, FileKind::Document, None)])
            .unwrap();
        assert_eq!(s.scans_reconcile_interrupted().unwrap(), 1);
        assert_eq!(s.files_count("scan-9").unwrap(), 0);
        assert_eq!(s.scan_get("scan-9").unwrap().unwrap().status, "failed");
    }

    #[test]
    fn revoked_folder_hides_files() {
        let (s, folder) = setup();
        let id = s.files_list(&req(|_| {})).unwrap().unwrap().items[0]
            .id
            .clone();
        assert!(s.file_get(&id).unwrap().is_some());
        s.folder_revoke(&folder).unwrap();
        assert!(s.file_get(&id).unwrap().is_none());
        assert!(s.scan_latest().unwrap().is_none());
    }
}
