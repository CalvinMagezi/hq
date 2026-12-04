-- Tools HQ made for itself (docs/security/SELF_MADE_TOOLS.md).
--
-- `self_tool_sources` holds the source of a tool, by name and digest: a draft HQ proposed and the
-- owner has not approved, and the approved source a run starts from. What the owner approved, and
-- the command that runs, live in `config.yaml` (`self_tools:`); a run uses a source only while it
-- hashes to the digest written there.
--
-- `self_tool_state` is what the device knows about use: when a tool last ran, how often, and why it
-- is off. It stays on the device and is never given to a model.
CREATE TABLE IF NOT EXISTS self_tool_sources (
    name        TEXT NOT NULL,
    digest      TEXT NOT NULL,
    interpreter TEXT NOT NULL,
    entry       TEXT NOT NULL,
    files       TEXT NOT NULL,
    purpose     TEXT NOT NULL DEFAULT '',
    hints       TEXT NOT NULL DEFAULT '[]',
    host        TEXT NOT NULL DEFAULT '',
    read_dirs   TEXT NOT NULL DEFAULT '[]',
    write_dirs  TEXT NOT NULL DEFAULT '[]',
    test_input  TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (name, digest)
);

CREATE TABLE IF NOT EXISTS self_tool_state (
    name         TEXT PRIMARY KEY,
    approved_at  INTEGER NOT NULL,
    last_used_at INTEGER,
    uses         INTEGER NOT NULL DEFAULT 0,
    failures     INTEGER NOT NULL DEFAULT 0,
    off_reason   TEXT,
    off_at       INTEGER
);
