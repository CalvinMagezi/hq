-- Work started inside a topic reports into it. A helper or a task the owner asked for while a topic
-- was in front of them has no initiative of its own (it lands in Inbox), so nothing tied its
-- updates to the topic: they landed loose in the chat while the topic looked idle. This remembers
-- which topic was in front when the work began (`ref` is `task:<id>` or `session:<id>`), and
-- `topics::initiative::assign_on_write` files the work's messages there when no initiative topic
-- claims them.
--
-- Ids only: no text, nothing a model is shown. Dropping the table loses the grouping, never a
-- message. A row follows its topic through a merge and goes with it when the topic row goes.
CREATE TABLE IF NOT EXISTS topic_work (
    ref        TEXT PRIMARY KEY,
    topic_id   TEXT NOT NULL REFERENCES topics(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_topic_work_topic ON topic_work(topic_id);
