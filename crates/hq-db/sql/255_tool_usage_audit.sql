-- Tool usage audit: one row per tool call with a fixed origin, failure class, duration and
-- result size (never arguments, message text or paths).
ALTER TABLE tool_usage ADD COLUMN origin TEXT NOT NULL DEFAULT 'unknown';
ALTER TABLE tool_usage ADD COLUMN error_class TEXT;
ALTER TABLE tool_usage ADD COLUMN duration_ms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tool_usage ADD COLUMN result_bytes INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_tool_usage_tool_time ON tool_usage(tool_name, timestamp);
CREATE INDEX IF NOT EXISTS idx_tool_usage_origin_time ON tool_usage(origin, timestamp);
