-- Topics R4: a running summary of each topic, written by a model after the topic has gone quiet.
-- `summary` is for the owner's topic page and for HQ when it reads the topic; `line` is the one
-- line on a folded card and in the topic index a model sees. `upto_message_id` is the newest
-- message the summary read and `covers` how many of the topic's messages sat at or before it then:
-- if a message later leaves the topic, is moved in or is deleted, the two no longer agree and the
-- summary is ignored and rebuilt, so a summary never outlives what it was written from.
-- `tainted` marks a summary built from words that did not come from the owner (a question from an
-- MCP client, a reply written after untrusted reading, a task marked origin_tainted): a model is
-- never shown its line.
CREATE TABLE IF NOT EXISTS topic_summaries (
    topic_id        TEXT PRIMARY KEY REFERENCES topics(id) ON DELETE CASCADE,
    summary         TEXT NOT NULL,
    line            TEXT NOT NULL,
    upto_message_id TEXT NOT NULL,
    covers          INTEGER NOT NULL,
    tainted         INTEGER NOT NULL DEFAULT 0,
    model           TEXT NOT NULL DEFAULT '',
    updated_at      TEXT NOT NULL
);
