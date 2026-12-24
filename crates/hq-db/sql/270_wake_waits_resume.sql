-- Work parked from HQ's own chat is picked up by HQ itself when the computer is back.
-- `resume` is set only for a wait made from HQ's own chat; the two times record the one
-- chat turn that carries it on.
ALTER TABLE wake_waits ADD COLUMN resume INTEGER NOT NULL DEFAULT 0;
ALTER TABLE wake_waits ADD COLUMN resume_claimed_at INTEGER;
ALTER TABLE wake_waits ADD COLUMN resumed_at INTEGER;
