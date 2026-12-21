-- The machine registry: one row per computer or phone HQ knows, with what it is for (roles), how
-- soon it should be chosen (priority) and the last typed facts it reported (`host.facts`, or the
-- phone's own device state in the same shape). A host row is made by the periodic host look; roles
-- and priority are the owner's and are never overwritten by a look. Device only: nothing here is
-- sent anywhere.
CREATE TABLE IF NOT EXISTS machines (
    -- The host name for a computer (`native` is the machine HQ runs on), a chosen id for a phone.
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    -- phone, laptop, desktop, vps or unknown. A guess from the facts until the owner says.
    kind TEXT NOT NULL DEFAULT 'unknown',
    -- JSON array: leader_candidate, voter, standby, helper_host, blind_store, model_worker,
    -- device_agent.
    roles TEXT NOT NULL DEFAULT '[]',
    -- Lower is chosen first among machines with the same role.
    priority INTEGER NOT NULL DEFAULT 100,
    -- The last facts, as JSON, kept while the machine is unreachable.
    facts TEXT,
    -- Unix seconds the machine took those readings.
    facts_at INTEGER,
    -- JSON array of the targets the last facts were outside of.
    breaches TEXT NOT NULL DEFAULT '[]',
    -- Unix seconds of the last look, answered or not, and of the last one that was answered.
    checked_at INTEGER,
    last_seen INTEGER,
    created_at INTEGER NOT NULL
);
