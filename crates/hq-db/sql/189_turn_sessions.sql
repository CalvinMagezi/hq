-- Which chat message started the agent session that did the work. A typed chat turn builds one
-- session, and the notes it writes are recorded against that session's id (`note_provenance`), so
-- this one row is all it takes to get from a changed note to the turn that changed it and back.
-- Written by the runtime from the saved message, never from anything the model says.
CREATE TABLE IF NOT EXISTS turn_sessions (
    session_id TEXT PRIMARY KEY,
    -- The owner's message that began the turn (`chat_messages.message_id`).
    message_id TEXT NOT NULL,
    started_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_turn_sessions_message ON turn_sessions(message_id);
CREATE INDEX IF NOT EXISTS idx_turn_sessions_started ON turn_sessions(started_at);
