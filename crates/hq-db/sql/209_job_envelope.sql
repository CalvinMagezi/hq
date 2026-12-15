-- Job envelopes (docs/security/JOB_ENVELOPES.md): a job card may carry a dollar cap, and every
-- action it covered, left to the owner or halted is appended to a log nobody can rewrite.
-- Nothing here is sent anywhere (docs/security/ADOPTION_DATA.md).
ALTER TABLE job_cards ADD COLUMN spend_cap_cents INTEGER;

CREATE TABLE IF NOT EXISTS envelope_audit (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    card_id    TEXT NOT NULL,
    at         INTEGER NOT NULL,
    session_id TEXT,
    -- `hq_core::envelope::kind`, the verdict word of `Cover::verdict`, and a target that names a
    -- repository, branch, host or grant kind but never a secret or a path under one.
    kind       TEXT NOT NULL,
    subject    TEXT NOT NULL,
    verdict    TEXT NOT NULL,
    why        TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_envelope_audit_card ON envelope_audit (card_id, id);

-- Append-only: a row is never changed, and a row is removed only once it is 90 days old (the
-- housekeeping `envelope_audit::prune`), so a helper or a bug cannot cover its tracks.
CREATE TRIGGER IF NOT EXISTS envelope_audit_no_update
BEFORE UPDATE ON envelope_audit
BEGIN
    SELECT RAISE(ABORT, 'envelope_audit is append-only');
END;
CREATE TRIGGER IF NOT EXISTS envelope_audit_no_recent_delete
BEFORE DELETE ON envelope_audit
WHEN OLD.at > CAST(strftime('%s', 'now') AS INTEGER) - 90 * 86400
BEGIN
    SELECT RAISE(ABORT, 'envelope_audit rows are kept 90 days');
END;
