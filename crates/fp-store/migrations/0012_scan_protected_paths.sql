ALTER TABLE scans ADD COLUMN skipped_protected_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE scans ADD COLUMN skipped_protected_count INTEGER NOT NULL DEFAULT 0;
