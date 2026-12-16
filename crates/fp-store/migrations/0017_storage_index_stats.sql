-- Keep the fixed planner statistics used by production migration 0012
-- complete for the partial indexes introduced by storage accounting.
DELETE FROM sqlite_stat1 WHERE idx IN ('files_scan_identity', 'files_scan_clone_identity');
INSERT INTO sqlite_stat1(tbl, idx, stat) VALUES
    ('files', 'files_scan_identity', '100000 25000 2'),
    ('files', 'files_scan_clone_identity', '100000 25000 2');
ANALYZE sqlite_schema;
