-- HQ's own coder on another computer: where a session works, and what such runs have spent today.
ALTER TABLE edge_sessions ADD COLUMN computer TEXT;
ALTER TABLE edge_sessions ADD COLUMN computer_folder TEXT;

CREATE TABLE IF NOT EXISTS computer_coder_usage (
    day    TEXT PRIMARY KEY,
    tokens INTEGER NOT NULL DEFAULT 0
);
