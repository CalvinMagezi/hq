-- The agent ledger: one append-only row for every write an outside caller makes through the MCP
-- gateway, and for every task or note it opens, so "what did this agent do" is one query.
--
-- Rows are only ever added. A trigger refuses UPDATE and DELETE, so a bug or a confused agent with
-- database reach cannot rewrite the record; a later migration adds the one controlled way to prune
-- by age. The record is tamper-evident to a person reading it, not tamper-proof (no hash chain: HQ
-- has one owner and is the only broker).
--
-- One time format: UTC, RFC 3339, milliseconds, so rows sort and compare as plain text.
-- `trace_id` and `span_id` follow the W3C Trace Context shapes (32 and 16 lowercase hex) so a run
-- can be exported to OpenTelemetry later; the table keeps HQ's own columns because the OpenTelemetry
-- agent conventions are not stable yet. A bulk action carries one `batch_id` on every row it makes.
-- `detail` is a small JSON object: argument names (never values), and a clipped error message.
CREATE TABLE IF NOT EXISTS hq_ledger (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    at             TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    kind           TEXT NOT NULL,
    actor          TEXT NOT NULL,
    agent_session  TEXT,
    client         TEXT,
    trace_id       TEXT NOT NULL,
    span_id        TEXT NOT NULL,
    parent_span_id TEXT,
    batch_id       TEXT,
    tool           TEXT,
    subject_kind   TEXT,
    subject_id     TEXT,
    ok             INTEGER NOT NULL DEFAULT 1,
    detail         TEXT
);
CREATE INDEX IF NOT EXISTS idx_hq_ledger_actor   ON hq_ledger(actor, id);
CREATE INDEX IF NOT EXISTS idx_hq_ledger_subject ON hq_ledger(subject_kind, subject_id, id)
    WHERE subject_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_hq_ledger_trace   ON hq_ledger(trace_id);
CREATE INDEX IF NOT EXISTS idx_hq_ledger_at      ON hq_ledger(at);
CREATE INDEX IF NOT EXISTS idx_hq_ledger_batch   ON hq_ledger(batch_id) WHERE batch_id IS NOT NULL;

CREATE TRIGGER IF NOT EXISTS hq_ledger_no_update BEFORE UPDATE ON hq_ledger
BEGIN
    SELECT RAISE(ABORT, 'hq_ledger is append-only');
END;
CREATE TRIGGER IF NOT EXISTS hq_ledger_no_delete BEFORE DELETE ON hq_ledger
BEGIN
    SELECT RAISE(ABORT, 'hq_ledger is append-only');
END;
