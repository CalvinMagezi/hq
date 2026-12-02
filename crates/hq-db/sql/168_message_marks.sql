-- Marks on a chat message (docs/plans/one-assistant.md, Phase 1): reply-to, star and off the record.
-- All three are set by the server from the owner's app, never by the model.
--
-- `reply_to`: the message this one answers, in the same thread. Display and context only.
-- `starred_at`: when the owner saved the message; starred messages join the Shelf.
-- `off_record`: the owner sent it off the record, or HQ wrote it in reply to one. Such a message is
-- never folded, learned from, searched or put on the Shelf, and leaves the model's view once the
-- owner sends an ordinary message after it (`hq_agent::fold::load_view`).
ALTER TABLE chat_messages ADD COLUMN reply_to TEXT;
ALTER TABLE chat_messages ADD COLUMN starred_at TEXT;
ALTER TABLE chat_messages ADD COLUMN off_record INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_chat_messages_starred
    ON chat_messages(starred_at) WHERE starred_at IS NOT NULL;

-- Off-the-record messages never enter the keyword index.
DROP TRIGGER IF EXISTS chat_fts_insert;
CREATE TRIGGER chat_fts_insert AFTER INSERT ON chat_messages WHEN new.off_record = 0 BEGIN
    INSERT OR REPLACE INTO chat_fts (rowid, message_id, thread_id, content)
    VALUES (new.rowid, new.message_id, new.thread_id, new.content);
END;

DROP TRIGGER IF EXISTS chat_fts_update;
CREATE TRIGGER chat_fts_update AFTER UPDATE OF content ON chat_messages BEGIN
    DELETE FROM chat_fts WHERE rowid = old.rowid AND message_id = old.message_id;
    INSERT OR REPLACE INTO chat_fts (rowid, message_id, thread_id, content)
    SELECT new.rowid, new.message_id, new.thread_id, new.content WHERE new.off_record = 0;
END;
