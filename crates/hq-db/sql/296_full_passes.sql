-- Full passes: one named outside agent, named computers, a few hours, after one yes of the owner's.
CREATE TABLE IF NOT EXISTS full_passes (
    id TEXT PRIMARY KEY,
    actor TEXT NOT NULL,
    name TEXT NOT NULL,
    hosts TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    ends_at INTEGER NOT NULL,
    ended_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_full_passes_actor ON full_passes(actor, ended_at);

-- Passes asked for and not yet collected. The card is in value_items.
CREATE TABLE IF NOT EXISTS full_pass_asks (
    id TEXT PRIMARY KEY,
    actor TEXT NOT NULL,
    name TEXT NOT NULL,
    hosts TEXT NOT NULL,
    hours INTEGER NOT NULL,
    reason TEXT NOT NULL,
    asked_at INTEGER NOT NULL
);
