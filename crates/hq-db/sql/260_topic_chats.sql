-- Topic chats (docs/TOPICS_CONTRACT.md section 11): a topic may have a chat of its own, so its work
-- runs beside the main chat instead of queuing behind it. The chat is an ordinary `chat_threads` row
-- of type `topic`, bound to one topic here. Its messages are filed in that topic as they are written.
ALTER TABLE chat_threads ADD COLUMN topic_id TEXT;

-- One chat per topic.
CREATE UNIQUE INDEX IF NOT EXISTS idx_chat_threads_topic
    ON chat_threads(topic_id) WHERE thread_type = 'topic';
