-- Connections never lapse on a timer (docs/CLAUDE_CONNECTOR.md). A grant and an unspent refresh
-- token end only when the owner disconnects them, revokes them or the client does.

-- A spent refresh token may be replayed once inside the grace window (a reply lost on a weak link).
ALTER TABLE mcp_oauth_tokens ADD COLUMN replayed_at INTEGER;

-- A grant the old limits already ended, with no refresh token left to carry it on, is closed now
-- and says why. Without this it would show as live in Settings and could never be used.
UPDATE mcp_oauth_grants
   SET revoked_at = CAST(strftime('%s', 'now') AS INTEGER),
       revoked_reason = 'ended by the old time limit'
 WHERE revoked_at IS NULL
   AND NOT EXISTS (SELECT 1 FROM mcp_oauth_tokens t
                    WHERE t.grant_id = mcp_oauth_grants.id
                      AND t.kind = 'refresh' AND t.rotated_at IS NULL);

-- Every other live grant, and the refresh token that carries it, stops having a deadline.
UPDATE mcp_oauth_grants SET expires_at = 9223372036854775807 WHERE revoked_at IS NULL;
UPDATE mcp_oauth_tokens SET expires_at = 9223372036854775807
 WHERE kind = 'refresh' AND rotated_at IS NULL
   AND grant_id IN (SELECT id FROM mcp_oauth_grants WHERE revoked_at IS NULL);
