ALTER TABLE scans ADD COLUMN allocated_bytes INTEGER;
ALTER TABLE files ADD COLUMN allocated_bytes INTEGER;
ALTER TABLE files ADD COLUMN file_identity TEXT;
ALTER TABLE files ADD COLUMN hard_link_count INTEGER;
CREATE INDEX files_scan_identity ON files(scan_id, file_identity)
    WHERE file_identity IS NOT NULL;
