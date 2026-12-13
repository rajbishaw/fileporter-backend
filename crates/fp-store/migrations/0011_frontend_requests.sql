-- Assistant suggestions the user dismissed, by stable suggestion ID (a hash
-- of kind, folder, relative path, size and modified time). A changed file
-- gets a new ID, so it comes back.
CREATE TABLE suggestion_dismissals (
    id            TEXT PRIMARY KEY,
    dismissed_at  TEXT NOT NULL
) WITHOUT ROWID;

-- Temporary-file suggestions without reading the whole scan. Partial: only
-- rows with these extensions are indexed, so it stays tiny and costs scans
-- almost nothing.
CREATE INDEX files_scan_temp ON files(scan_id, size_bytes)
    WHERE removed_at IS NULL
      AND extension IN ('tmp', 'temp', 'part', 'crdownload', 'download', 'fporter-part');

-- Where each transferred file is on this computer, for item previews:
-- the source file (sent) or the saved file (received). `base_dir` is the
-- folder the transfer's relative paths start from; `seq` is the item's
-- position (the n of `item-<n>`), for listing in order. Rows are keyed
-- `<transferId>/<itemId>`.
ALTER TABLE transfer_items ADD COLUMN local_path TEXT;
ALTER TABLE transfer_items ADD COLUMN base_dir TEXT;
ALTER TABLE transfer_items ADD COLUMN seq INTEGER NOT NULL DEFAULT 0;
CREATE INDEX transfer_items_transfer ON transfer_items(transfer_id, seq);
