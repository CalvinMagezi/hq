-- The team record (docs/plans/agent-teams.md, team orchestration brief T4). Until now a team was
-- only a tree of harness sessions joined by `parent_session_id`, with no row to hold its goal, its
-- folder or its state, and no way to count helpers that are not harness sessions (in-process
-- sub-agents, the edge coder). One row per team; every helper that belongs to one carries its id.
--
-- A team is made the first time a session delegates or a remote client adds a session to its
-- root (`hq_db::teams::ensure_for_root`), so a team HQ already ran needs no backfill: the root
-- session is its lead until a row names someone else. `lead` is `hq` or a harness session id.
-- `status`: forming, awaiting_signoff, running, verifying, settled, closed, stopped. This slice
-- only writes `running`; the other states are for the roll-up and sign-off slices that follow.
CREATE TABLE IF NOT EXISTS teams (
    id                 TEXT PRIMARY KEY,
    charter_id         TEXT,
    root_task_id       TEXT,
    root_session_id    TEXT,
    lead               TEXT NOT NULL DEFAULT 'hq',
    template           TEXT,
    goal               TEXT,
    done_criteria      TEXT,
    folder             TEXT,
    integration_branch TEXT,
    lane_plan          TEXT,
    status             TEXT NOT NULL DEFAULT 'running',
    created_at         INTEGER NOT NULL,
    settled_at         INTEGER,
    closed_at          INTEGER
);
CREATE INDEX IF NOT EXISTS idx_teams_root_session ON teams (root_session_id);
CREATE INDEX IF NOT EXISTS idx_teams_root_task ON teams (root_task_id);
CREATE INDEX IF NOT EXISTS idx_teams_status ON teams (status);

-- Set when a helper is admitted, inherited from the parent. NULL means no team (a plain spawn).
ALTER TABLE harness_sessions ADD COLUMN team_id TEXT;
ALTER TABLE subagent_runs ADD COLUMN team_id TEXT;
ALTER TABLE edge_sessions ADD COLUMN team_id TEXT;
CREATE INDEX IF NOT EXISTS idx_harness_sessions_team ON harness_sessions (team_id);
CREATE INDEX IF NOT EXISTS idx_subagent_runs_team ON subagent_runs (team_id);
