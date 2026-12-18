-- The claude.ai connector gets a third narrow scope, `notes`: the read profile plus note writes
-- and task work. SQLite cannot widen a CHECK, so the grant and code tables are rebuilt with
-- 'notes' allowed. Every row keeps its values.
--
-- Tokens point at grants with ON DELETE CASCADE, so the old grants table cannot be dropped while
-- tokens still reference it (the drop would delete them, and every connected client would be
-- signed out). The tokens table is rebuilt first, against the new grants table, and the two are
-- renamed into place; SQLite follows a renamed table in the foreign keys that name it.
CREATE TABLE mcp_oauth_codes_new (
    code_hash TEXT PRIMARY KEY,
    client_id TEXT NOT NULL,
    client_name TEXT NOT NULL,
    redirect_uri TEXT NOT NULL,
    code_challenge TEXT NOT NULL,
    resource TEXT NOT NULL,
    scope TEXT NOT NULL,
    grant_scope TEXT NOT NULL CHECK (grant_scope IN ('full', 'read_only', 'tasks', 'notes')),
    label TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    used INTEGER NOT NULL DEFAULT 0,
    grant_id TEXT
);
INSERT INTO mcp_oauth_codes_new
    (code_hash, client_id, client_name, redirect_uri, code_challenge, resource, scope,
     grant_scope, label, expires_at, used, grant_id)
    SELECT code_hash, client_id, client_name, redirect_uri, code_challenge, resource, scope,
           grant_scope, label, expires_at, used, grant_id
    FROM mcp_oauth_codes;
DROP TABLE mcp_oauth_codes;
ALTER TABLE mcp_oauth_codes_new RENAME TO mcp_oauth_codes;

CREATE TABLE mcp_oauth_grants_new (
    id TEXT PRIMARY KEY,
    client_id TEXT NOT NULL,
    client_name TEXT NOT NULL,
    label TEXT NOT NULL,
    grant_scope TEXT NOT NULL CHECK (grant_scope IN ('full', 'read_only', 'tasks', 'notes')),
    scope TEXT NOT NULL,
    resource TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    last_used_at INTEGER,
    revoked_at INTEGER,
    revoked_reason TEXT
);
INSERT INTO mcp_oauth_grants_new
    (id, client_id, client_name, label, grant_scope, scope, resource, created_at, expires_at,
     last_used_at, revoked_at, revoked_reason)
    SELECT id, client_id, client_name, label, grant_scope, scope, resource, created_at, expires_at,
           last_used_at, revoked_at, revoked_reason
    FROM mcp_oauth_grants;

CREATE TABLE mcp_oauth_tokens_new (
    token_hash TEXT PRIMARY KEY,
    grant_id TEXT NOT NULL REFERENCES mcp_oauth_grants_new(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('access', 'refresh')),
    expires_at INTEGER NOT NULL,
    rotated_at INTEGER
);
INSERT INTO mcp_oauth_tokens_new (token_hash, grant_id, kind, expires_at, rotated_at)
    SELECT token_hash, grant_id, kind, expires_at, rotated_at FROM mcp_oauth_tokens;

DROP TABLE mcp_oauth_tokens;
DROP TABLE mcp_oauth_grants;
ALTER TABLE mcp_oauth_grants_new RENAME TO mcp_oauth_grants;
ALTER TABLE mcp_oauth_tokens_new RENAME TO mcp_oauth_tokens;
CREATE INDEX IF NOT EXISTS idx_mcp_oauth_tokens_grant ON mcp_oauth_tokens(grant_id);
