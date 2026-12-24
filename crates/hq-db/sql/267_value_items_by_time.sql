-- The Inbox's history, the daily cap on HQ's own nudges and the counts since a time read items by
-- when they were made. Without this each read went through every item ever kept.
CREATE INDEX IF NOT EXISTS idx_value_items_created_at ON value_items (created_at);
