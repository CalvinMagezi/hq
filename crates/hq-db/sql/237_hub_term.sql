-- The hub lease (walk-away brief, HUB-1): the newest term this device's voter promised and who
-- holds it. One row. Times are this device's own wall clock in milliseconds, and are only ever
-- compared with this device's own clock. The promise belongs to the device: it is on the list of
-- tables a snapshot never carries to another hub (`hub_term::DEVICE_ONLY_TABLES`).
CREATE TABLE IF NOT EXISTS hub_term (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    term INTEGER NOT NULL,
    leader_node TEXT,
    granted_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
