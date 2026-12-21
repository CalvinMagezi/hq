-- What an outside agent (a coding agent on its own key, a claude.ai connection) may read about the
-- owner's machines, and every read it made (docs/plans/host-state-tools.md, slice S5).
--
-- A grant exists only because the owner approved a request card. It names the actor, the machines
-- (a JSON array of machine ids, or ["all"]) and a tier: `basic` is power, storage, memory and
-- network; `detail` adds load, heat, uptime and tools. It always ends: `expires_at` is at most 24
-- hours after it was made. Stop everything sets `revoked_at` on every grant.
CREATE TABLE IF NOT EXISTS machine_read_grants (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    actor      TEXT NOT NULL,
    machines   TEXT NOT NULL,
    tier       TEXT NOT NULL CHECK (tier IN ('basic', 'detail')),
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    revoked_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_machine_read_grants_actor ON machine_read_grants(actor, expires_at);

-- One row per read an outside agent tried, allowed or refused. Device-local: nothing here leaves
-- the hub. The newest rows are kept (`hq_db::machine_grants::AUDIT_KEEP`).
CREATE TABLE IF NOT EXISTS machine_read_audit (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    at      INTEGER NOT NULL,
    actor   TEXT NOT NULL,
    machine TEXT NOT NULL,
    groups  TEXT NOT NULL,
    fresh   INTEGER NOT NULL DEFAULT 0,
    outcome TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_machine_read_audit_at ON machine_read_audit(at);
