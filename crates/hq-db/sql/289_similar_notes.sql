-- What the near-duplicate check last compared, so the next run compares only notes that changed.
-- `stamp` names a note's text and vector as compared; a pair lives while both stamps hold.
CREATE TABLE IF NOT EXISTS similar_notes (
    path  TEXT PRIMARY KEY,
    stamp TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS similar_pairs (
    a       TEXT NOT NULL,
    b       TEXT NOT NULL,
    percent INTEGER NOT NULL,
    PRIMARY KEY (a, b)
);
