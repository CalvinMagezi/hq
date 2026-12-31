-- What of a goal's history the owner has been told in chat: the last event said, and when.
CREATE TABLE IF NOT EXISTS goal_reports (
    goal_id TEXT PRIMARY KEY REFERENCES goals(id) ON DELETE CASCADE,
    event_id INTEGER NOT NULL DEFAULT 0,
    said_at INTEGER NOT NULL
);
