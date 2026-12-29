-- The notes of a plan made in a live talk (docs/LIVE_TALK.md): as JSON while the talk goes on, and
-- the vault note they are kept in.
ALTER TABLE talks ADD COLUMN plan TEXT;
ALTER TABLE talks ADD COLUMN plan_note TEXT;
-- Of the note as HQ last wrote it. A note somebody has changed since is never written over.
ALTER TABLE talks ADD COLUMN plan_hash TEXT;
