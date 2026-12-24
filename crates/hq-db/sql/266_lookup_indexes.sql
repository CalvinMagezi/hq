-- Lookups that read a whole table that only grows. An approval gate asks for the newest item with a
-- dedup key on every call it guards, and the helper sweeps read one kind of session event.
CREATE INDEX IF NOT EXISTS idx_value_items_dedup_key ON value_items (dedup_key, created_at);
CREATE INDEX IF NOT EXISTS idx_harness_session_events_kind ON harness_session_events (kind, created_at);

-- Each of these repeats the first columns of another index on the same table, so it only cost a
-- write.
DROP INDEX IF EXISTS idx_embeddings_path;
DROP INDEX IF EXISTS idx_graph_links_source;
DROP INDEX IF EXISTS idx_skill_invocations_name;
DROP INDEX IF EXISTS idx_tool_usage_tool;
DROP INDEX IF EXISTS idx_entities_canonical;
DROP INDEX IF EXISTS idx_edges_source;
