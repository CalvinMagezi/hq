-- Where a memory came from, down to the message. `memories.thread_id` says which chat; this says
-- which of the owner's messages the turn answered, so a saved memory or a "remember that" line can
-- be opened at the words that made it, and the topic that message was filed under read live from
-- `topic_messages`. An id only: no text, nothing a model is shown. Older memories stay NULL.
ALTER TABLE memories ADD COLUMN source_message_id TEXT;
