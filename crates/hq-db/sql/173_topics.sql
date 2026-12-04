-- Topics R2 (docs/TOPICS_CONTRACT.md): a topic is a view over messages of the one main chat. A message
-- is never moved or copied; these tables only say which messages belong together and which of them
-- the owner (or, later, HQ) folded away. All of it is data about the chat: dropping the tables
-- leaves every message exactly where it was.
--
-- Not here yet, because nothing writes them before R4 and R5: summaries, links, the seen marker.

CREATE TABLE IF NOT EXISTS topics (
    id               TEXT PRIMARY KEY,
    thread_id        TEXT NOT NULL REFERENCES chat_threads(thread_id) ON DELETE CASCADE,
    -- Unique and kept: after a rename or a merge the old tag lives on in topic_tag_aliases.
    tag              TEXT NOT NULL UNIQUE,
    name             TEXT NOT NULL,
    -- Where the name came from: the owner's own words, an initiative's name, or HQ. Only the first
    -- two may ever reach a model (docs/security/PROMPT_INJECTION.md); see hq_db::topics::trust.
    name_source      TEXT NOT NULL DEFAULT 'owner' CHECK (name_source IN ('owner', 'initiative', 'hq')),
    initiative_id    TEXT,
    state            TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'settled')),
    kept_open        INTEGER NOT NULL DEFAULT 0,
    -- A merged topic stays as a tombstone so its tag and an undo keep working.
    merged_into      TEXT,
    created_at       TEXT NOT NULL,
    last_activity_at TEXT NOT NULL,
    settled_at       TEXT,
    -- A removed topic keeps its row so its tag stays taken, Undo works, and an initiative's next
    -- message does not make the topic again. Nothing is deleted from the chat.
    removed_at       TEXT
);
-- One live topic per initiative.
CREATE UNIQUE INDEX IF NOT EXISTS idx_topics_initiative
    ON topics(initiative_id) WHERE initiative_id IS NOT NULL AND merged_into IS NULL;
CREATE INDEX IF NOT EXISTS idx_topics_state ON topics(state, last_activity_at);

CREATE TABLE IF NOT EXISTS topic_tag_aliases (
    tag      TEXT PRIMARY KEY,
    topic_id TEXT NOT NULL REFERENCES topics(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_topic_aliases_topic ON topic_tag_aliases(topic_id);

-- One primary topic per message. An owner's own assignment is never overwritten by a rule.
CREATE TABLE IF NOT EXISTS topic_messages (
    message_id  TEXT PRIMARY KEY REFERENCES chat_messages(message_id) ON DELETE CASCADE,
    thread_id   TEXT NOT NULL REFERENCES chat_threads(thread_id) ON DELETE CASCADE,
    topic_id    TEXT NOT NULL REFERENCES topics(id) ON DELETE CASCADE,
    source      TEXT NOT NULL CHECK (source IN ('work', 'composer', 'reply', 'turn', 'owner', 'classifier')),
    confidence  REAL NOT NULL DEFAULT 1.0,
    assigned_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_topic_messages_topic ON topic_messages(topic_id, message_id);

-- A fold is one stretch: the messages it hides are exactly the rows of topic_fold_messages, so a
-- fold of picked messages hides those and nothing between them.
CREATE TABLE IF NOT EXISTS topic_folds (
    id           TEXT PRIMARY KEY,
    thread_id    TEXT NOT NULL REFERENCES chat_threads(thread_id) ON DELETE CASCADE,
    topic_id     TEXT NOT NULL REFERENCES topics(id) ON DELETE CASCADE,
    folded_at    TEXT NOT NULL,
    folded_by    TEXT NOT NULL CHECK (folded_by IN ('idle', 'owner', 'hq')),
    undone_at    TEXT
);
CREATE INDEX IF NOT EXISTS idx_topic_folds_topic ON topic_folds(topic_id, undone_at);
CREATE INDEX IF NOT EXISTS idx_topic_folds_thread ON topic_folds(thread_id, undone_at);

CREATE TABLE IF NOT EXISTS topic_fold_messages (
    fold_id    TEXT NOT NULL REFERENCES topic_folds(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL REFERENCES chat_messages(message_id) ON DELETE CASCADE,
    PRIMARY KEY (fold_id, message_id)
);
CREATE INDEX IF NOT EXISTS idx_topic_fold_messages_message ON topic_fold_messages(message_id);

-- The audit trail and what Undo reads. `id` is the revision clients compare (`rev`), so it only
-- grows. `detail` holds the rows the action changed as they were before it (ids and fixed values,
-- never message text), `topic_ids` every topic it touched.
CREATE TABLE IF NOT EXISTS topic_events (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    thread_id    TEXT NOT NULL REFERENCES chat_threads(thread_id) ON DELETE CASCADE,
    topic_id     TEXT,
    action       TEXT NOT NULL,
    actor        TEXT NOT NULL CHECK (actor IN ('owner', 'job', 'hq')),
    topic_ids    TEXT NOT NULL DEFAULT '[]',
    detail       TEXT NOT NULL DEFAULT '{}',
    client_op_id TEXT,
    created_at   TEXT NOT NULL,
    undone_at    TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_topic_events_op
    ON topic_events(client_op_id) WHERE client_op_id IS NOT NULL;
