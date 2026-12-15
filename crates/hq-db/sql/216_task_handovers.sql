-- Handing a task's work from one helper session to the next (`harness_session_handover`).
--
-- The structured packet rides on the task checkpoint the outgoing session leaves, so whoever
-- claims the task next reads it with the rest of the checkpoint.
ALTER TABLE task_checkpoints ADD COLUMN handover_packet TEXT;

-- Where an edge session starts when it takes over a branch that already has commits.
ALTER TABLE edge_sessions ADD COLUMN start_sha TEXT;

-- One row per handover that moved work, and per automatic one that was refused. The counters that
-- keep two helpers from passing a task back and forth read these rows: automatic hops in the last
-- hour, and the error each outgoing harness hit (a hash, never the text).
CREATE TABLE IF NOT EXISTS task_handovers (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id       TEXT NOT NULL,
    from_session  TEXT NOT NULL,
    to_session    TEXT,
    from_harness  TEXT NOT NULL,
    to_harness    TEXT,
    path          TEXT NOT NULL,
    trigger_kind  TEXT NOT NULL,
    outcome       TEXT NOT NULL,
    error_sig     TEXT,
    created_at    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_task_handovers_task ON task_handovers (task_id, created_at);

-- The last clean look at a helper's checkout, taken while its computer was reachable. A computer
-- that drops off is handed over by itself only when this says nothing was left unpushed.
CREATE TABLE IF NOT EXISTS session_heartbeats (
    session_id   TEXT PRIMARY KEY,
    branch       TEXT,
    head_sha     TEXT NOT NULL,
    dirty_files  INTEGER NOT NULL,
    ahead        INTEGER NOT NULL,
    seen_at      INTEGER NOT NULL
);
