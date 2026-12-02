-- One main thread per install (docs/plans/one-assistant.md, Phase 1). Web, phone, desktop and the
-- owner's own Telegram or Discord chat append to it, and each message records where it came from.
--
-- `recorded_via` is display provenance only, set by the server from the connection, never by the
-- model. Older rows keep NULL and read as their thread's platform, so an upgrade on a phone does not
-- rewrite every message.
ALTER TABLE chat_messages ADD COLUMN recorded_via TEXT;

-- At most one main thread. The row itself is made on first use (`chat::main_thread`), not here.
CREATE UNIQUE INDEX IF NOT EXISTS idx_chat_threads_one_main
    ON chat_threads(thread_type) WHERE thread_type = 'main';

-- Threads an outside MCP client opened through hq_ask are machine threads: kept and still readable
-- by the ask that owns them, but out of the chat list and default search. A thread is retyped only
-- when every user message in it is an MCP question, so an owner chat an ask was posted into stays.
UPDATE chat_threads SET thread_type = 'machine'
 WHERE thread_id IN (SELECT thread_id FROM hq_asks)
   AND NOT EXISTS (
       SELECT 1 FROM chat_messages m
        WHERE m.thread_id = chat_threads.thread_id
          AND m.role = 'user'
          AND COALESCE(CASE WHEN json_valid(m.meta) THEN json_extract(m.meta, '$.source.kind') END, '') <> 'mcp'
   );
