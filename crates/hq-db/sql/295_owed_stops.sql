-- Stops that Stop everything asked for and that have not reached their computer yet. A background
-- run keeps its own row and gets the mark; a helper gets a row here until it is no longer running.
-- The daemon's minute tick tries each again until it goes through. Never leaves the device.
ALTER TABLE host_jobs ADD COLUMN stop_asked_at INTEGER;

CREATE TABLE IF NOT EXISTS helper_stops_owed (
    session_id TEXT PRIMARY KEY,
    asked_at   INTEGER NOT NULL
);
