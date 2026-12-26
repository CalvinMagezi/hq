-- MCP tasks (io.modelcontextprotocol/tasks): a connector call that waits on the owner's approval is
-- kept here, so the client can ask for its result later instead of sending the call again. The
-- call and its stored text are cleared once the task is over; rows go when they expire.
CREATE TABLE IF NOT EXISTS mcp_tasks (
    id TEXT PRIMARY KEY,
    grant_id TEXT NOT NULL,
    approval_key TEXT NOT NULL,
    call TEXT,
    stored TEXT,
    tool TEXT NOT NULL,
    args_sha256 TEXT NOT NULL,
    state TEXT NOT NULL,
    runner TEXT,
    outcome TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_mcp_tasks_grant_key ON mcp_tasks(grant_id, approval_key);
CREATE INDEX IF NOT EXISTS idx_mcp_tasks_expires ON mcp_tasks(expires_at);
