-- What a helper was first told, kept so HQ can start the same work again on another lane when the
-- first lane fails before doing anything (`hq_tools::harness_session::failover`) and so a long run
-- can say where it stands (`session_checkpoints`, a later migration). Written once at a fresh start,
-- never for a resume, and never for a helper that was launched from text an outsider could have
-- written (those start only from a task's own stored text). Stays in this database.
CREATE TABLE IF NOT EXISTS session_briefs (
    session_id TEXT PRIMARY KEY,
    prompt     TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
