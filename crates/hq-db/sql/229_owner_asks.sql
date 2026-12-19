-- ask_owner: the structured questions HQ puts to the owner (`hq_core::ask`). One row per ask.
-- The card itself is a value item (`item_id`, `dedup_key`) so the Inbox, push and the chat show it;
-- this table holds what a card cannot: the questions as asked, the owner's structured answer and
-- when the ask is snoozed. Whether an ask is answered, declined or expired is read from the value
-- item (`hq_db::owner_asks::state`), so a dismissal from any path counts.
CREATE TABLE IF NOT EXISTS owner_asks (
    id TEXT PRIMARY KEY,
    scope TEXT NOT NULL,
    dedup_key TEXT NOT NULL UNIQUE,
    item_id TEXT,
    title TEXT NOT NULL,
    context TEXT NOT NULL DEFAULT '',
    urgency TEXT NOT NULL DEFAULT 'today',
    risk TEXT NOT NULL DEFAULT 'R1',
    task_id TEXT,
    initiative_id TEXT,
    confidence REAL,
    -- hq_core::ask::AskQuestion list, as JSON.
    questions_json TEXT NOT NULL,
    -- hq_core::ask::DefaultAfter, as JSON; stored for the pulse, nothing here acts on it.
    default_after_json TEXT,
    -- hq_core::ask::Answers, as JSON; set once, by the answer route.
    answers_json TEXT,
    snoozed_until INTEGER,
    created_at INTEGER NOT NULL,
    answered_at INTEGER,
    expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_owner_asks_scope ON owner_asks(scope);
