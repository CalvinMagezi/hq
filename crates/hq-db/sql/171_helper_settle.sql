-- How a finished helper is settled (docs/AGENT_SESSIONS.md, "Closing a finished helper").
-- `done_report` is what the helper said with report_done (JSON: summary, artifacts), kept as its
-- own words. `settle_since` is when HQ was first told the helper is done and idle; the pings,
-- the one escalation and the automatic close are counted from it. `keep_open` is HQ's mark that
-- a finished helper must not be closed for it. A row with none of these set (every row written
-- before this) behaves exactly as it always did.
ALTER TABLE harness_sessions ADD COLUMN done_report TEXT;
ALTER TABLE harness_sessions ADD COLUMN done_reported_at TEXT;
ALTER TABLE harness_sessions ADD COLUMN settle_since TEXT;
ALTER TABLE harness_sessions ADD COLUMN settle_pings INTEGER NOT NULL DEFAULT 0;
ALTER TABLE harness_sessions ADD COLUMN settle_pinged_at TEXT;
ALTER TABLE harness_sessions ADD COLUMN settle_escalated_at TEXT;
ALTER TABLE harness_sessions ADD COLUMN keep_open INTEGER NOT NULL DEFAULT 0;
