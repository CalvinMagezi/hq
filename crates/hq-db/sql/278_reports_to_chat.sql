-- What is started from a topic's own chat reports back there, not to the main chat: background
-- commands (`host_jobs`), watches (`watches`) and work parked until a computer is back
-- (`wake_waits`). `owner_thread` is the chat that asked; NULL, or a chat that is not a live
-- topic's, means the main chat (`hq_db::topics::chat::report_thread`). `pr_watches` already has
-- the column.
ALTER TABLE host_jobs ADD COLUMN owner_thread TEXT;
ALTER TABLE watches ADD COLUMN owner_thread TEXT;
ALTER TABLE wake_waits ADD COLUMN owner_thread TEXT;
