-- Queued work that waits for a lane (fleet orchestration). When the pipeline refills a freed slot
-- and every agent is spent, resting or full, the task cannot start. A row here remembers that the
-- card's initiative has work waiting, so a periodic pass tries again when a lane is usable
-- (a quota window reset, a cooldown ended, a seat was added). Counts and times only. Device only.
CREATE TABLE IF NOT EXISTS refill_waits (
    card_id    TEXT NOT NULL,
    initiative TEXT NOT NULL,
    thread     TEXT NOT NULL,
    since      INTEGER NOT NULL,
    next_at    INTEGER NOT NULL,
    tries      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (card_id, initiative)
);
