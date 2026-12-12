-- Case- and Unicode-normalised name (NFC + lowercase) for search and sort,
-- so a decomposed macOS name matches what the user types.
ALTER TABLE files ADD COLUMN name_key TEXT NOT NULL DEFAULT '';
CREATE INDEX files_scan_name_key ON files(scan_id, name_key);
