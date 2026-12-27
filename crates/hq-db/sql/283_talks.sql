-- Live spoken talks (docs/LIVE_TALK.md). Words only: no sound is ever saved, and a talk that was
-- off the record has no lines.
CREATE TABLE talks (
    id TEXT PRIMARY KEY,
    -- Unix seconds.
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    -- The first line that may repeat something read from outside: what HQ said from there on is not
    -- passed on with work.
    outside_from INTEGER,
    -- The card it left in the main chat.
    message_id TEXT
);
CREATE TABLE talk_lines (
    talk_id TEXT NOT NULL REFERENCES talks(id) ON DELETE CASCADE,
    n INTEGER NOT NULL,
    who TEXT NOT NULL CHECK (who IN ('owner', 'hq')),
    text TEXT NOT NULL,
    -- Milliseconds since the talk began.
    at_ms INTEGER NOT NULL,
    PRIMARY KEY (talk_id, n)
);
-- Work handed over in a talk: the owner's line it came from and the message it became in the main
-- chat. `told` is the last thing the talk said about it.
CREATE TABLE talk_jobs (
    talk_id TEXT NOT NULL REFERENCES talks(id) ON DELETE CASCADE,
    line INTEGER NOT NULL,
    message_id TEXT NOT NULL,
    told TEXT,
    PRIMARY KEY (talk_id, line)
);
