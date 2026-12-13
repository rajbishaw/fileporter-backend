-- Resumable transfers: what each side needs to continue after a drop.
ALTER TABLE transfers ADD COLUMN interrupt_reason TEXT;

CREATE TABLE transfer_resume (
    transfer_id    TEXT PRIMARY KEY REFERENCES transfers(id) ON DELETE CASCADE,
    role           TEXT NOT NULL,              -- sender|receiver
    manifest       TEXT NOT NULL,              -- JSON, owned by fp-net
    current_file   INTEGER,                    -- receiver: file whose part is kept
    current_offset INTEGER NOT NULL DEFAULT 0, -- bytes of that part known to be on disk
    approved_at    TEXT,                       -- receiver: when the user accepted
    updated_at     TEXT NOT NULL
);

-- Receiver: files already placed under their real name.
CREATE TABLE transfer_resume_done (
    transfer_id TEXT NOT NULL REFERENCES transfer_resume(transfer_id) ON DELETE CASCADE,
    file_id     INTEGER NOT NULL,
    PRIMARY KEY (transfer_id, file_id)
) WITHOUT ROWID;
