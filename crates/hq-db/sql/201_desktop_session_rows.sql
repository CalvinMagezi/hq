-- Space awareness W4 (docs/plans/space-awareness-w4.md): a pane the owner runs an agent in by hand
-- in the desktop app gets a registry row with origin 'desktop', so the roster and a2a can see it.
-- One running row per placement: two sweeps that race fail on this index instead of duplicating.
CREATE UNIQUE INDEX IF NOT EXISTS idx_harness_sessions_desktop_placement
    ON harness_sessions (host, agent_name)
    WHERE origin = 'desktop' AND status = 'running';
