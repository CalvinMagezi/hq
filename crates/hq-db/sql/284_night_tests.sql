-- Night testing (docs/NIGHT_TESTS.md): one row per helper run HQ starts by itself.
CREATE TABLE night_test_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    -- The owner's date the night began, YYYY-MM-DD.
    night TEXT NOT NULL,
    repo TEXT NOT NULL,
    kind TEXT NOT NULL,
    host TEXT NOT NULL,
    harness TEXT NOT NULL,
    -- Empty for a start that failed.
    session_id TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL CHECK (state IN
        ('running', 'done', 'no_report', 'interrupted', 'timed_out', 'failed')),
    faults INTEGER NOT NULL DEFAULT 0,
    -- Unix seconds.
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    -- When the helper was first seen to say it was done while no verdict was filed.
    done_seen_at INTEGER,
    note TEXT NOT NULL DEFAULT ''
);
CREATE INDEX night_test_runs_night ON night_test_runs (night);
CREATE TABLE night_test_nights (
    night TEXT PRIMARY KEY,
    -- Why nothing could start, the last time it was tried. Empty once something did.
    waiting TEXT NOT NULL DEFAULT '',
    -- When the owner was told how the night went.
    reported_at INTEGER
);
