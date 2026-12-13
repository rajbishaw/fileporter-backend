-- Project-aware duplicates. Groups are derived from the hashed files once
-- (at duplicates_find, or when the inputs changed) so each page of
-- duplicates_list is a few index reads, whatever the filters.

-- One row per derived set: a scan's groups (set_key = scan id), the
-- cross-folder groups ('all') or a scan's folder duplicates
-- ('folders:' || scan id). `fingerprint` covers the inputs (scans, their
-- duplicate check, exclusions); `stale` is set when files change.
CREATE TABLE dup_sets (
    set_key      TEXT PRIMARY KEY,
    fingerprint  TEXT NOT NULL,
    stale        INTEGER NOT NULL DEFAULT 0,
    built_at     TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE dup_groups (
    set_key       TEXT NOT NULL,
    group_id      TEXT NOT NULL,
    size_bytes    INTEGER NOT NULL,
    content_hash  TEXT NOT NULL,
    file_count    INTEGER NOT NULL,
    recoverable   INTEGER NOT NULL,
    context       TEXT NOT NULL,             -- user|project|dependency
    confidence    TEXT NOT NULL,             -- safe|review|keep
    reason        TEXT NOT NULL,
    kept          INTEGER NOT NULL DEFAULT 0,
    rank          INTEGER NOT NULL,          -- page order: most space first
    PRIMARY KEY (set_key, group_id)
) WITHOUT ROWID;
-- Pages: filter by kept/context, order by rank, size checked from the index.
CREATE INDEX dup_groups_page ON dup_groups(set_key, kept, context, rank, size_bytes);
CREATE INDEX dup_groups_content ON dup_groups(content_hash, size_bytes);

-- Files of each group (excluded files left out).
CREATE TABLE dup_members (
    set_key   TEXT NOT NULL,
    group_id  TEXT NOT NULL,
    file_id   TEXT NOT NULL,
    context   TEXT NOT NULL,
    PRIMARY KEY (set_key, group_id, file_id)
) WITHOUT ROWID;
CREATE INDEX dup_members_file ON dup_members(file_id, set_key);

-- Groups the user chose to keep, by content, so they stay kept after a
-- rescan.
CREATE TABLE dup_kept (
    content_hash  TEXT NOT NULL,
    size_bytes    INTEGER NOT NULL,
    kept_at       TEXT NOT NULL,
    PRIMARY KEY (content_hash, size_bytes)
) WITHOUT ROWID;

-- Scans compared by the last cross-folder check ('all' scope).
CREATE TABLE dup_checks (
    set_key     TEXT PRIMARY KEY,
    scan_ids    TEXT NOT NULL,
    checked_at  TEXT NOT NULL
) WITHOUT ROWID;

-- Whole-folder duplicates of a scan, nested matches already collapsed.
CREATE TABLE dup_folder_sets (
    set_key      TEXT NOT NULL,
    set_id       TEXT NOT NULL,
    rank         INTEGER NOT NULL,
    size_bytes   INTEGER NOT NULL,
    file_count   INTEGER NOT NULL,
    copies       INTEGER NOT NULL,
    recoverable  INTEGER NOT NULL,
    PRIMARY KEY (set_key, set_id)
) WITHOUT ROWID;
CREATE INDEX dup_folder_sets_rank ON dup_folder_sets(set_key, rank);

CREATE TABLE dup_folder_members (
    set_key   TEXT NOT NULL,
    set_id    TEXT NOT NULL,
    rel_path  TEXT NOT NULL,
    context   TEXT NOT NULL,
    PRIMARY KEY (set_key, set_id, rel_path)
) WITHOUT ROWID;
