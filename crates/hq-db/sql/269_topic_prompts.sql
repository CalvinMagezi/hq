-- What the owner may want to say next in a topic: up to three short messages, as a JSON list, that
-- the model writes in the same call as the topic's summary. Null for a summary built from outside
-- text, for one written before this, and when there was nothing to suggest.
ALTER TABLE topic_summaries ADD COLUMN prompts TEXT;
