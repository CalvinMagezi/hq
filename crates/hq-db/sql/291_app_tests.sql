-- On-request tests of one app by several agents (`hq_tools::app_test`, docs/E2E.md).
CREATE TABLE IF NOT EXISTS app_tests (
    id          TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    target      TEXT NOT NULL,
    logins      TEXT NOT NULL DEFAULT '',
    notes       TEXT NOT NULL DEFAULT '',
    state       TEXT NOT NULL DEFAULT 'open',
    created_at  INTEGER NOT NULL,
    active_at   INTEGER NOT NULL,
    finished_at INTEGER,
    report_path TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS app_test_areas (
    test_id      TEXT NOT NULL,
    n            INTEGER NOT NULL,
    name         TEXT NOT NULL,
    state        TEXT NOT NULL DEFAULT 'open',
    tester       TEXT NOT NULL DEFAULT '',
    tester_label TEXT NOT NULL DEFAULT '',
    note         TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (test_id, n)
);

CREATE TABLE IF NOT EXISTS app_test_bugs (
    test_id        TEXT NOT NULL,
    n              INTEGER NOT NULL,
    area_n         INTEGER NOT NULL DEFAULT 0,
    title          TEXT NOT NULL,
    place          TEXT NOT NULL,
    steps          TEXT NOT NULL,
    expected       TEXT NOT NULL,
    actual         TEXT NOT NULL,
    severity       TEXT NOT NULL,
    reporter       TEXT NOT NULL,
    reporter_label TEXT NOT NULL,
    created_at     INTEGER NOT NULL,
    same_as        INTEGER,
    PRIMARY KEY (test_id, n)
);

-- One row per tester and bug. `taken` means that tester was handed the bug to repeat.
CREATE TABLE IF NOT EXISTS app_test_checks (
    test_id      TEXT NOT NULL,
    bug_n        INTEGER NOT NULL,
    tester       TEXT NOT NULL,
    tester_label TEXT NOT NULL,
    result       TEXT NOT NULL,
    note         TEXT NOT NULL DEFAULT '',
    at           INTEGER NOT NULL,
    PRIMARY KEY (test_id, bug_n, tester)
);

-- When each tester was last heard from, so work held by one that went away is handed on.
CREATE TABLE IF NOT EXISTS app_test_testers (
    test_id TEXT NOT NULL,
    tester  TEXT NOT NULL,
    label   TEXT NOT NULL,
    seen_at INTEGER NOT NULL,
    PRIMARY KEY (test_id, tester)
);
