-- What reviewer lanes got right, so routing can lean on real outcomes (reviewer routing, F8).
--
-- `review_runs` is one row per helper review the pipeline started: who reviewed, which helper
-- built the work, the stack tags of the diff, the verdict, and the pull request it ended up in.
-- `review_outcomes` is what the pull request's CI later said about that verdict, one row per
-- (review, stack tag, kind). Counts only: no prompt, finding or diff text is stored.
CREATE TABLE IF NOT EXISTS review_runs (
    reviewer_session TEXT PRIMARY KEY,
    builder_session  TEXT NOT NULL,
    task_key         TEXT,
    harness          TEXT NOT NULL,
    stack_tags       TEXT NOT NULL DEFAULT '[]',
    verdict          TEXT,
    repo             TEXT,
    pr               INTEGER,
    created_at       INTEGER NOT NULL,
    settled_at       INTEGER
);

CREATE INDEX IF NOT EXISTS review_runs_builder ON review_runs(builder_session);
CREATE INDEX IF NOT EXISTS review_runs_task ON review_runs(task_key);

CREATE TABLE IF NOT EXISTS review_outcomes (
    reviewer_session TEXT NOT NULL,
    harness          TEXT NOT NULL,
    stack_tag        TEXT NOT NULL,
    kind             TEXT NOT NULL,
    recorded_at      INTEGER NOT NULL,
    PRIMARY KEY (reviewer_session, stack_tag, kind)
);

CREATE INDEX IF NOT EXISTS review_outcomes_lane ON review_outcomes(harness, stack_tag);
