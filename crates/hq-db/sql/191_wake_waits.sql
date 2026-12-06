-- Things waiting for an event that has not happened yet, such as a host coming back. One row per
-- wait; it fires once, when a matching event is emitted, and keeps its payload for the reminder.
CREATE TABLE IF NOT EXISTS wake_waits (
    id TEXT PRIMARY KEY,
    -- What kind of event wakes it: 'host_up' today. Later kinds reuse this table.
    event_kind TEXT NOT NULL,
    -- The event's subject: a host name, or '*' for any host.
    subject TEXT NOT NULL DEFAULT '*',
    -- Why the owner is waiting, shown in the reminder.
    purpose TEXT NOT NULL,
    -- JSON the creator wants back at fire time (task id, what to start).
    payload TEXT NOT NULL DEFAULT '{}',
    created_at INTEGER NOT NULL,
    -- Set by the one caller that claimed the wait; a row with this set never fires again.
    fired_at INTEGER,
    -- The inbox item the firing raised.
    item_id TEXT
);
CREATE INDEX IF NOT EXISTS wake_waits_pending ON wake_waits (event_kind) WHERE fired_at IS NULL;
