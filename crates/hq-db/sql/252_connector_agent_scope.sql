-- The connector gets a fifth scope, `agent`: the notes profile less the chat-history tools, plus
-- task history, note provenance and batch reads, the same list an `agent` principal key has. SQLite
-- cannot widen a CHECK, so the grant and code tables are rebuilt with 'agent' allowed. Every row
-- keeps its values, including the refresh key and counters 245 added to the grant.
--
-- As in 226, the tokens are rebuilt against the new grants table before the old one is dropped, so
-- the drop cannot cascade into them and sign every connected client out.
CREATE TABLE mcp_oauth_codes_new (
    code_hash TEXT PRIMARY KEY,
    client_id TEXT NOT NULL,
    client_name TEXT NOT NULL,
    redirect_uri TEXT NOT NULL,
    code_challenge TEXT NOT NULL,
    resource TEXT NOT NULL,
    scope TEXT NOT NULL,
    grant_scope TEXT NOT NULL CHECK (grant_scope IN ('full', 'read_only', 'tasks', 'notes', 'agent')),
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
    grant_scope TEXT NOT NULL CHECK (grant_scope IN ('full', 'read_only', 'tasks', 'notes', 'agent')),
    scope TEXT NOT NULL,
    resource TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    last_used_at INTEGER,
    revoked_at INTEGER,
    revoked_reason TEXT,
    refresh_key TEXT,
    refresh_counter INTEGER NOT NULL DEFAULT 0,
    refresh_at INTEGER NOT NULL DEFAULT 0,
    replayed_counter INTEGER
);
INSERT INTO mcp_oauth_grants_new
    (id, client_id, client_name, label, grant_scope, scope, resource, created_at, expires_at,
     last_used_at, revoked_at, revoked_reason, refresh_key, refresh_counter, refresh_at,
     replayed_counter)
    SELECT id, client_id, client_name, label, grant_scope, scope, resource, created_at, expires_at,
           last_used_at, revoked_at, revoked_reason, refresh_key, refresh_counter, refresh_at,
           replayed_counter
    FROM mcp_oauth_grants;

CREATE TABLE mcp_oauth_tokens_new (
    token_hash TEXT PRIMARY KEY,
    grant_id TEXT NOT NULL REFERENCES mcp_oauth_grants_new(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('access', 'refresh')),
    expires_at INTEGER NOT NULL,
    rotated_at INTEGER,
    replayed_at INTEGER
);
INSERT INTO mcp_oauth_tokens_new (token_hash, grant_id, kind, expires_at, rotated_at, replayed_at)
    SELECT token_hash, grant_id, kind, expires_at, rotated_at, replayed_at FROM mcp_oauth_tokens;

DROP TABLE mcp_oauth_tokens;
DROP TABLE mcp_oauth_grants;
ALTER TABLE mcp_oauth_grants_new RENAME TO mcp_oauth_grants;
ALTER TABLE mcp_oauth_tokens_new RENAME TO mcp_oauth_tokens;
CREATE INDEX IF NOT EXISTS idx_mcp_oauth_tokens_grant ON mcp_oauth_tokens(grant_id);
