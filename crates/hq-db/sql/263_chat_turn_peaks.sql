-- The most chat replies running at once, per hour (Unix hours). Counts and times only.
CREATE TABLE IF NOT EXISTS chat_turn_peaks (
    hour INTEGER PRIMARY KEY,
    peak INTEGER NOT NULL
);
