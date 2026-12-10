-- Agent messages (docs/AGENT_MESSAGING.md): a message is claimed with a short lease and marked
-- delivered only once it was typed, so a crash between the two no longer loses it. `claimed_at` is
-- the lease start; `delivered_at` is set by the confirm. The two `*_noted_at` columns record that
-- the sender's task thread was told, once, that the message expired or that its recipient ended
-- before it was typed. Rows from before behave as they did: no lease, no note.
ALTER TABLE task_comments ADD COLUMN claimed_at TEXT;
ALTER TABLE task_comments ADD COLUMN exit_noted_at TEXT;
ALTER TABLE task_comments ADD COLUMN expiry_noted_at TEXT;
-- Waiting messages are few and are looked up by recipient on every sweep.
CREATE INDEX IF NOT EXISTS idx_task_comments_waiting
    ON task_comments (to_session_id)
    WHERE kind = 'message' AND delivered_at IS NULL;
