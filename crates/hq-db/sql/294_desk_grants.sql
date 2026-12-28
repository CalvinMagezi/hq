-- Which agent may read and type in which of the owner's desktop terminals (`desk_terminal`), and
-- the requests for that still waiting. A row with no `granted_at` is a request: `ask` is the key of
-- its card. Rows outlive a restart, so a terminal once allowed is not asked about again; Stop
-- everything deletes them all.
CREATE TABLE IF NOT EXISTS desk_grants (
    who        TEXT NOT NULL,
    host       TEXT NOT NULL,
    target     TEXT NOT NULL,
    ask        TEXT NOT NULL,
    folder     TEXT NOT NULL DEFAULT '',
    granted_at INTEGER,
    PRIMARY KEY (who, host, target)
);
