-- FilePorter schema v1. See docs/IMPLEMENTATION_PLAN.md §5.
-- Absolute paths live only here; the UI sees opaque IDs.

CREATE TABLE granted_folders (
    id            TEXT PRIMARY KEY,
    path          TEXT NOT NULL,
    display_name  TEXT NOT NULL,
    granted_at    TEXT NOT NULL,
    revoked_at    TEXT
);
CREATE UNIQUE INDEX granted_folders_active_path
    ON granted_folders(path) WHERE revoked_at IS NULL;

CREATE TABLE scans (
    id              TEXT PRIMARY KEY,
    folder_id       TEXT NOT NULL REFERENCES granted_folders(id),
    operation_id    TEXT NOT NULL,
    include_hidden  INTEGER NOT NULL DEFAULT 0,
    started_at      TEXT NOT NULL,
    finished_at     TEXT,
    status          TEXT NOT NULL,           -- running|completed|cancelled|failed
    files_scanned   INTEGER NOT NULL DEFAULT 0,
    folders_scanned INTEGER NOT NULL DEFAULT 0,
    total_bytes     INTEGER NOT NULL DEFAULT 0,
    skipped_entries INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE files (
    id              TEXT PRIMARY KEY,
    scan_id         TEXT NOT NULL REFERENCES scans(id) ON DELETE CASCADE,
    rel_path        TEXT NOT NULL,
    name            TEXT NOT NULL,
    extension       TEXT,
    size_bytes      INTEGER NOT NULL,
    created_at      TEXT,
    modified_at     TEXT,
    file_kind       TEXT NOT NULL,
    is_hidden       INTEGER NOT NULL DEFAULT 0,
    is_symlink      INTEGER NOT NULL DEFAULT 0,
    is_placeholder  INTEGER NOT NULL DEFAULT 0,
    content_hash    TEXT,
    hashed_at       TEXT
);
CREATE INDEX files_scan_kind ON files(scan_id, file_kind);
CREATE INDEX files_scan_size ON files(scan_id, size_bytes);
CREATE UNIQUE INDEX files_scan_path ON files(scan_id, rel_path);

CREATE TABLE plans (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,               -- categorize|duplicates|rule|undo
    created_at  TEXT NOT NULL,
    expires_at  TEXT NOT NULL,
    status      TEXT NOT NULL,               -- open|applied|expired
    payload     TEXT NOT NULL                -- JSON: exact actions previewed
);

CREATE TABLE operations (
    id          TEXT PRIMARY KEY,
    plan_id     TEXT REFERENCES plans(id),
    kind        TEXT NOT NULL,
    title       TEXT NOT NULL,
    status      TEXT NOT NULL,               -- running|completed|partial|cancelled|failed|undone
    started_at  TEXT NOT NULL,
    finished_at TEXT,
    undo_of     TEXT REFERENCES operations(id),
    detail      TEXT NOT NULL DEFAULT ''
);
CREATE INDEX operations_started ON operations(started_at DESC);

-- Written BEFORE each mutation (status 'pending') and updated after, so a
-- crash leaves a record that startup reconciliation can act on.
CREATE TABLE journal (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    operation_id  TEXT NOT NULL REFERENCES operations(id) ON DELETE CASCADE,
    seq           INTEGER NOT NULL,
    action        TEXT NOT NULL,             -- move|copy|rename|trash
    src_path      TEXT NOT NULL,
    dst_path      TEXT,
    size_bytes    INTEGER NOT NULL,
    mtime         TEXT,
    content_hash  TEXT,
    status        TEXT NOT NULL,             -- pending|done|skipped|failed|undone
    error_code    TEXT,
    UNIQUE(operation_id, seq)
);
CREATE INDEX journal_pending ON journal(status) WHERE status = 'pending';

CREATE TABLE rules (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    enabled     INTEGER NOT NULL DEFAULT 1,
    position    INTEGER NOT NULL DEFAULT 0,
    conditions  TEXT NOT NULL,               -- JSON RuleCondition[]
    action      TEXT NOT NULL,               -- JSON RuleAction
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

CREATE TABLE devices (
    id           TEXT PRIMARY KEY,           -- cert fingerprint
    name         TEXT NOT NULL,
    os           TEXT NOT NULL,
    os_version   TEXT,
    fingerprint  TEXT NOT NULL,
    trusted_at   TEXT,
    last_seen_at TEXT,
    last_address TEXT
);

CREATE TABLE transfers (
    id           TEXT PRIMARY KEY,
    direction    TEXT NOT NULL,              -- sent|received
    device_id    TEXT NOT NULL,
    device_name  TEXT NOT NULL,
    title        TEXT NOT NULL,
    state        TEXT NOT NULL,
    file_count   INTEGER NOT NULL,
    total_bytes  INTEGER NOT NULL,
    verified     INTEGER NOT NULL DEFAULT 0,
    started_at   TEXT NOT NULL,
    finished_at  TEXT,
    error_code   TEXT
);
CREATE INDEX transfers_started ON transfers(started_at DESC);

CREATE TABLE transfer_items (
    id            TEXT PRIMARY KEY,
    transfer_id   TEXT NOT NULL REFERENCES transfers(id) ON DELETE CASCADE,
    rel_path      TEXT NOT NULL,
    size_bytes    INTEGER NOT NULL,
    content_hash  TEXT,
    state         TEXT NOT NULL
);

CREATE TABLE settings (
    key    TEXT PRIMARY KEY,
    value  TEXT NOT NULL                     -- JSON
);
