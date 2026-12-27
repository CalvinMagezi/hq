-- What HQ sees of itself after a release (hq_tools::kept::release and ::room): its own faults,
-- how long its pages took, which builds have run and how full the disks are. Names of places and
-- counts, never content. Stays on the device.

-- A fault seen in one build: `kind` is crash, app_crash or web_error.
CREATE TABLE IF NOT EXISTS self_faults (
    fingerprint TEXT NOT NULL,
    build       TEXT NOT NULL,
    kind        TEXT NOT NULL,
    place       TEXT NOT NULL,
    what        TEXT NOT NULL,
    first_at    INTEGER NOT NULL,
    last_at     INTEGER NOT NULL,
    count       INTEGER NOT NULL,
    PRIMARY KEY (fingerprint, build)
);

-- One hour of one API route: the pages' reads and how many of all calls HQ itself failed.
CREATE TABLE IF NOT EXISTS self_route_times (
    hour     INTEGER NOT NULL,
    route    TEXT NOT NULL,
    calls    INTEGER NOT NULL,
    total_ms INTEGER NOT NULL,
    requests INTEGER NOT NULL,
    failed   INTEGER NOT NULL,
    PRIMARY KEY (hour, route)
);

CREATE TABLE IF NOT EXISTS self_builds (
    build    TEXT PRIMARY KEY,
    first_at INTEGER NOT NULL,
    last_at  INTEGER NOT NULL
);

-- The least free space seen on each computer each day.
CREATE TABLE IF NOT EXISTS self_disk (
    subject    TEXT NOT NULL,
    day        INTEGER NOT NULL,
    free_bytes INTEGER NOT NULL,
    PRIMARY KEY (subject, day)
);

-- What the owner has already been told, so each thing is said once.
CREATE TABLE IF NOT EXISTS self_told (
    key TEXT PRIMARY KEY,
    at  INTEGER NOT NULL
);
