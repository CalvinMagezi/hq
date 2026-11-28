-- How many times the owner said a memory was not useful when HQ brought it up. Recall ranks a
-- memory lower for each one, so a note that keeps turning up where it does not belong fades
-- from view without being deleted or called false (that is what "out of date" and Forget are for).
ALTER TABLE memories ADD COLUMN not_useful INTEGER NOT NULL DEFAULT 0;
