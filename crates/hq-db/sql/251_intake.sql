-- Work intake: what each source (mail, calendar, meeting notes) has handed over and where it
-- landed, so nothing lands twice, and the place each source was last read up to.
--
-- `fingerprint` is a hash of the normalised title and date, so one meeting seen as a document
-- and as a mail lands once. Everything here came from outside: `taint` says so and can say
-- nothing else.
CREATE TABLE IF NOT EXISTS intake_items (
    source      TEXT NOT NULL CHECK (source IN
                    ('gmail', 'calendar', 'drive', 'gemini_notes', 'otter', 'todoist')),
    account     TEXT NOT NULL,
    external_id TEXT NOT NULL,
    fingerprint TEXT,
    first_seen  TEXT NOT NULL,
    last_seen   TEXT NOT NULL,
    -- A note path, `task:<id>`, or `skipped:<reason>`.
    landed_as   TEXT NOT NULL,
    privacy     TEXT NOT NULL DEFAULT 'open' CHECK (privacy IN ('open', 'ask', 'local_only')),
    taint       TEXT NOT NULL DEFAULT 'external' CHECK (taint = 'external'),
    PRIMARY KEY (source, account, external_id)
);
CREATE INDEX IF NOT EXISTS idx_intake_items_fingerprint ON intake_items (fingerprint);

CREATE TABLE IF NOT EXISTS intake_cursors (
    source     TEXT NOT NULL,
    account    TEXT NOT NULL,
    cursor     TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (source, account)
);

-- A task can also come from an email, a calendar event or a document. SQLite cannot change a
-- CHECK, so the links table is rebuilt.
CREATE TABLE task_links_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id TEXT NOT NULL REFERENCES tasks(id),
    kind TEXT NOT NULL CHECK (kind IN
        ('vault_note', 'chat_thread', 'session', 'commit', 'pr', 'url', 'task',
         'email', 'event', 'doc')),
    ref TEXT NOT NULL,
    label TEXT NOT NULL DEFAULT '',
    direction TEXT NOT NULL DEFAULT 'related'
        CHECK (direction IN ('origin', 'related', 'produced')),
    created_by TEXT NOT NULL DEFAULT 'unknown',
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (task_id, kind, ref)
);
INSERT INTO task_links_new (id, task_id, kind, ref, label, direction, created_by, created_at)
    SELECT id, task_id, kind, ref, label, direction, created_by, created_at FROM task_links;
DROP TABLE task_links;
ALTER TABLE task_links_new RENAME TO task_links;
CREATE INDEX IF NOT EXISTS idx_task_links_ref ON task_links (kind, ref);
