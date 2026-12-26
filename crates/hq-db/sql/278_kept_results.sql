-- Results HQ keeps true by itself (hq_tools::kept). One row per part of a result that does not
-- hold right now: which subject, since when, and what was wrong. A part that holds has no row.
CREATE TABLE IF NOT EXISTS kept_results (
    result   TEXT NOT NULL,
    subject  TEXT NOT NULL,
    aspect   TEXT NOT NULL,
    mark     TEXT NOT NULL,
    since    INTEGER NOT NULL,
    PRIMARY KEY (result, subject, aspect)
);

-- When each result was last checked.
CREATE TABLE IF NOT EXISTS kept_checks (
    result     TEXT PRIMARY KEY,
    checked_at INTEGER NOT NULL
);
