-- A new memory that may have changed an older one, kept until the owner says which
-- (`hq_memory::same_fact`). Ids only: the words stay in `memories`. `status` is `asked`,
-- `replaced` (the older one is marked out of date, never deleted) or `kept_both`.
CREATE TABLE IF NOT EXISTS memory_changes (
    new_id     INTEGER NOT NULL,
    old_id     INTEGER NOT NULL,
    status     TEXT NOT NULL DEFAULT 'asked' CHECK (status IN ('asked', 'replaced', 'kept_both')),
    -- Set when replacing moved the older note's pin to the new one, so taking it back moves it back.
    moved_pin  INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    decided_at INTEGER,
    PRIMARY KEY (new_id, old_id)
);

-- A forgotten memory takes its questions with it.
CREATE TRIGGER IF NOT EXISTS memory_changes_forgotten AFTER DELETE ON memories
BEGIN
    DELETE FROM memory_changes WHERE new_id = OLD.id OR old_id = OLD.id;
END;
