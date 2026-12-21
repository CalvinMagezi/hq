-- Refresh tokens a hub can check without having stored them (crates/hq-db/src/mcp_connector/signed.rs).
-- The key and the counter live on the grant row, so they travel in every backup and a hub that
-- took over from an older copy still accepts a token its predecessor issued after the copy.
-- A grant made before this gets its key the first time it refreshes.
ALTER TABLE mcp_oauth_grants ADD COLUMN refresh_key TEXT;
ALTER TABLE mcp_oauth_grants ADD COLUMN refresh_counter INTEGER NOT NULL DEFAULT 0;
ALTER TABLE mcp_oauth_grants ADD COLUMN refresh_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE mcp_oauth_grants ADD COLUMN replayed_counter INTEGER;
