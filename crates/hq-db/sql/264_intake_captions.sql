-- Meeting captions the owner took notes of are a source of work intake too. SQLite cannot change
-- a CHECK, so the table is rebuilt.
CREATE TABLE intake_items_new (
    source      TEXT NOT NULL CHECK (source IN
                    ('gmail', 'calendar', 'drive', 'gemini_notes', 'otter', 'todoist',
                     'meet_captions')),
    account     TEXT NOT NULL,
    external_id TEXT NOT NULL,
    fingerprint TEXT,
    first_seen  TEXT NOT NULL,
    last_seen   TEXT NOT NULL,
    landed_as   TEXT NOT NULL,
    privacy     TEXT NOT NULL DEFAULT 'open' CHECK (privacy IN ('open', 'ask', 'local_only')),
    taint       TEXT NOT NULL DEFAULT 'external' CHECK (taint = 'external'),
    PRIMARY KEY (source, account, external_id)
);
INSERT INTO intake_items_new
    SELECT source, account, external_id, fingerprint, first_seen, last_seen, landed_as, privacy,
           taint
    FROM intake_items;
DROP TABLE intake_items;
ALTER TABLE intake_items_new RENAME TO intake_items;
CREATE INDEX IF NOT EXISTS idx_intake_items_fingerprint ON intake_items (fingerprint);
