-- The topic moves and Needs-you clears HQ made while answering one typed message, so the Undo on
-- that reply can take them back along with the notes it changed. One row per action, written by
-- the runtime from the tool's own session (never from anything the model says). `reference` is
-- what the existing undo needs: a topic event id for a topic move, an item id for a clear.
CREATE TABLE IF NOT EXISTS turn_actions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    reference TEXT NOT NULL,
    created_at TEXT NOT NULL,
    undone_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_turn_actions_session ON turn_actions(session_id);
CREATE INDEX IF NOT EXISTS idx_turn_actions_created ON turn_actions(created_at);
