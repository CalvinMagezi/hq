-- How each tool call of an HQ chat turn got to the model, and how it ended. Tool names, a session
-- id and fixed words only: never arguments or what anyone wrote. Read on this device to measure tool
-- finding, never sent anywhere and never shown to a model.
CREATE TABLE IF NOT EXISTS tool_call_routes (
    id         INTEGER PRIMARY KEY,
    timestamp  INTEGER NOT NULL,  -- Unix seconds, when the call ended
    session_id TEXT NOT NULL,
    tool_name  TEXT NOT NULL,
    route      TEXT NOT NULL,     -- ready | searched | loaded | unknown
    outcome    TEXT NOT NULL      -- ok | failed | refused | not_done | cancelled
);

CREATE INDEX IF NOT EXISTS idx_tool_call_routes_session ON tool_call_routes(session_id);
CREATE INDEX IF NOT EXISTS idx_tool_call_routes_time ON tool_call_routes(timestamp);

-- What a `schema_sent` event added to the request, in bytes. 0 for every other kind.
ALTER TABLE tool_routing_events ADD COLUMN bytes INTEGER NOT NULL DEFAULT 0;
