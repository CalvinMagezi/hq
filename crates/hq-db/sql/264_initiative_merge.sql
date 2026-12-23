-- Folding one list into another. The emptied list stays, shelved, so its prefix and sequence
-- stay taken (a display id is never issued twice) and its name and prefix still resolve to the
-- list that took its tasks. `tasks.merged_from` is what lets a merge be taken back.
ALTER TABLE initiatives ADD COLUMN merged_into TEXT REFERENCES initiatives(id);
ALTER TABLE tasks ADD COLUMN merged_from TEXT REFERENCES initiatives(id);
