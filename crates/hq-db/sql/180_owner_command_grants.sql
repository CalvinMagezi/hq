-- Kinds of command the owner allowed on a computer, in one folder, for one chat, so the chat's
-- `host_run` calls of that kind there run without an approval each (docs/security/OWNER_APPROVAL.md,
-- "Command allow"). Written only by the owner's own answer route, never by a tool a model can
-- call. Only workspace kinds (`git commit`, `cargo test`) can be allowed; a grant lapses at
-- expires_at (eight hours by default) and the owner can revoke it at any time.
CREATE TABLE IF NOT EXISTS owner_command_grants (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    -- The chat the grant belongs to, as the approval keys name it (`web:<thread>`).
    scope        TEXT NOT NULL,
    host         TEXT NOT NULL,
    cwd          TEXT NOT NULL,
    -- The first words of the command, such as `git commit`.
    kind         TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    expires_at   INTEGER NOT NULL,
    revoked_at   INTEGER,
    uses         INTEGER NOT NULL DEFAULT 0,
    last_used_at INTEGER
);
CREATE UNIQUE INDEX IF NOT EXISTS owner_command_grants_live
    ON owner_command_grants (scope, host, cwd, kind) WHERE revoked_at IS NULL;
