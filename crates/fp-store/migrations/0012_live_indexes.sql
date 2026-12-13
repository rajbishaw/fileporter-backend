-- Indexes for the screens' hot queries, re-measured on a real 194K-file scan
-- (SQLite 3.46, EXPLAIN QUERY PLAN; see `files_list`).
--
-- Every files index below is partial (live rows only) and ends with
-- `removed_at`: always NULL in the index, but having the column lets a count
-- or total that filters on it be answered from the index alone.

-- Name sort and search. Search counts (`name_key LIKE '%…%'`) now read the
-- index instead of every row: 200 ms -> 16 ms.
DROP INDEX IF EXISTS files_scan_name_key;
CREATE INDEX files_live_name ON files(scan_id, name_key, removed_at)
    WHERE removed_at IS NULL;

-- Size sort, size filters, large-file suggestions and the duplicate check's
-- size pass (covering: 216 ms -> 14 ms); `file_kind` lets a category tab
-- sorted by size find its page in the index. Replaces files_scan_hash, whose
-- `content_hash` was rewritten on every hash result and is already served
-- for live rows by files_scan_dupes.
DROP INDEX IF EXISTS files_scan_hash;
CREATE INDEX files_live_size
    ON files(scan_id, size_bytes, file_kind, is_symlink, is_placeholder, removed_at)
    WHERE removed_at IS NULL;

-- Modified sort and old-file suggestions; `file_kind` as above.
DROP INDEX IF EXISTS files_scan_modified;
CREATE INDEX files_live_modified ON files(scan_id, modified_at, file_kind, removed_at)
    WHERE removed_at IS NULL;

-- Category tabs sorted by name and the Kind sort (a rare category no longer
-- walks the whole scan in name order: 160 ms -> <1 ms; Kind sort 64 ms ->
-- <1 ms), and category totals and counts from the index alone. Replaces
-- files_scan_kind (scan_id, file_kind, size_bytes), so a scan still writes
-- the same number of indexes.
DROP INDEX IF EXISTS files_scan_kind;
CREATE INDEX files_live_kind ON files(scan_id, file_kind, name_key, size_bytes, removed_at)
    WHERE removed_at IS NULL;

-- Duplicate groups in page order without sorting the set (6 ms -> <1 ms per
-- page), next to dup_groups_page for filtered pages.
CREATE INDEX dup_groups_rank ON dup_groups(set_key, rank, kept, context, size_bytes);
-- Duplicate totals from the index alone (50 ms -> 11 ms).
CREATE INDEX dup_groups_totals
    ON dup_groups(set_key, context, kept, size_bytes, file_count, recoverable);

-- Planner statistics, fixed rather than measured. Without any, SQLite
-- assumes an equality on an index's first column matches ~10 rows, so for
-- `scan_id = ?` (really the whole scan) it often picked an index that
-- can't order the page and sorted every row, or skipped the tiny partial
-- index of temporary files for one that reads the whole scan. A real
-- ANALYZE was measured too: it fixes some plans and breaks others, and
-- would differ from one computer to the next. These describe the shape of
-- the data instead (a scan is large; names are nearly unique; there are a
-- handful of kinds; few temporary files), so plans are the same on every
-- database, tests included. Never run ANALYZE or `PRAGMA optimize`, which
-- would replace them. A migration adding an index on these tables adds
-- its row here too.
ANALYZE sqlite_schema;
DELETE FROM sqlite_stat1 WHERE tbl IN ('files', 'dup_groups', 'dup_members');
INSERT INTO sqlite_stat1(tbl, idx, stat) VALUES
    ('files', 'sqlite_autoindex_files_1', '200000 1'),
    ('files', 'files_scan_path', '200000 50000 1'),
    ('files', 'files_live_name', '200000 50000 2 2'),
    ('files', 'files_live_size', '200000 50000 10 5 5 5 5'),
    ('files', 'files_live_modified', '200000 50000 3 2 2'),
    ('files', 'files_live_kind', '200000 50000 10000 1 1 1'),
    ('files', 'files_scan_dupes', '100000 25000 4 2'),
    ('files', 'files_scan_temp', '100 25 2'),
    ('dup_groups', 'dup_groups', '30000 10000 1'),
    ('dup_groups', 'dup_groups_page', '30000 10000 8000 3000 1 1'),
    ('dup_groups', 'dup_groups_rank', '30000 10000 1 1 1 1'),
    ('dup_groups', 'dup_groups_totals', '30000 10000 3000 3000 4 4 4'),
    ('dup_groups', 'dup_groups_content', '30000 1 1'),
    ('dup_members', 'dup_members', '100000 30000 3 1'),
    ('dup_members', 'dup_members_file', '100000 1 1');
-- Load them on this connection now (others load them when they open).
ANALYZE sqlite_schema;
