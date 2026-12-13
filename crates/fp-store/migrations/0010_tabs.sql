-- Overview, Scan, Organise, Rules and History additions (contract 0.7.0).

-- Folder watching: the latest scan of a folder is marked stale when its
-- files change, with a best-effort count of changed paths.
ALTER TABLE scans ADD COLUMN stale_at TEXT;
ALTER TABLE scans ADD COLUMN changed_since_scan INTEGER NOT NULL DEFAULT 0;

-- Rules: "all" or "any" of the conditions, and what starts a preview
-- (JSON RuleTrigger: manual, onChange or daily).
ALTER TABLE rules ADD COLUMN match_mode TEXT NOT NULL DEFAULT 'all';
ALTER TABLE rules ADD COLUMN trigger_spec TEXT NOT NULL DEFAULT '{"type":"manual"}';

-- The latest automatic preview of a triggered rule, per folder. The plan
-- itself is a normal stored plan; nothing is applied until the user does.
CREATE TABLE rule_suggestions (
    rule_id       TEXT NOT NULL REFERENCES rules(id) ON DELETE CASCADE,
    folder_id     TEXT NOT NULL,
    plan_id       TEXT NOT NULL,
    action_count  INTEGER NOT NULL,
    created_at    TEXT NOT NULL,
    PRIMARY KEY (rule_id, folder_id)
);

-- History clean-up removes an operation's journal rows but keeps its
-- counts (JSON), so History and the lifetime totals stay right.
ALTER TABLE operations ADD COLUMN pruned_at TEXT;
ALTER TABLE operations ADD COLUMN pruned_totals TEXT;
CREATE INDEX operations_kind_started ON operations(kind, started_at DESC);
