ALTER TABLE files ADD COLUMN private_bytes INTEGER;
ALTER TABLE files ADD COLUMN clone_identity TEXT;
ALTER TABLE scans ADD COLUMN private_bytes INTEGER;
CREATE INDEX files_scan_clone_identity ON files(scan_id, clone_identity)
    WHERE clone_identity IS NOT NULL;
