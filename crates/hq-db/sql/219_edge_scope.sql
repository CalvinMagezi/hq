-- Scope guard for `hq-edge` sessions: what the session was told it may edit, the one escalation
-- HQ is asked about when the edits leave that scope, and the file-level diff it reports on completion.
--
-- `scope` is a JSON list of repository paths (folders or files); empty means no scope was declared
-- and nothing is checked. `scope_drift` is the latest escalation (files, diff stats, a status of
-- pending, approved or declined, and HQ's note). `approved_out_of_scope` is the JSON list of files
-- outside the scope that HQ approved. `diff_stats` is the JSON diff of the last push preview.
ALTER TABLE edge_sessions ADD COLUMN scope TEXT NOT NULL DEFAULT '[]';
ALTER TABLE edge_sessions ADD COLUMN scope_drift TEXT;
ALTER TABLE edge_sessions ADD COLUMN approved_out_of_scope TEXT NOT NULL DEFAULT '[]';
ALTER TABLE edge_sessions ADD COLUMN diff_stats TEXT;
