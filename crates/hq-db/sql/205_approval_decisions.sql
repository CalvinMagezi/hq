-- Local record of every owner approval decision (Workstream W2 of docs/plans/unattended-work.md).
-- Written only from the owner's answer paths and on expiry; never written or read by a model or
-- tool, and never sent off the device (docs/security/ADOPTION_DATA.md).
-- Stores only tool, command shape (program and leading subcommand words only, never argument
-- values, paths, flag values or message text), folder class, taint source if any, verdict,
-- how it settled, and seconds waited.

ALTER TABLE owner_approvals ADD COLUMN taint_source TEXT;

CREATE TABLE IF NOT EXISTS approval_decisions (
    item_id        TEXT PRIMARY KEY,
    tool           TEXT NOT NULL,
    shape          TEXT NOT NULL DEFAULT '',
    folder_class   TEXT NOT NULL DEFAULT 'none',
    taint_source   TEXT,
    verdict        TEXT NOT NULL CHECK (verdict IN ('approved', 'declined', 'expired')),
    how            TEXT NOT NULL DEFAULT '',
    seconds_waited INTEGER NOT NULL DEFAULT 0 CHECK (seconds_waited >= 0),
    asked_at       TEXT NOT NULL,
    decided_at     TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_approval_decisions_decided_at
    ON approval_decisions (decided_at);
CREATE INDEX IF NOT EXISTS idx_approval_decisions_shape
    ON approval_decisions (tool, shape);
