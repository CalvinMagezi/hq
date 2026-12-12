-- A chat that ran a cloud read or a command covered by a cloud command allow no longer pushes
-- `hq/` branches without a card (docs/security/OWNER_APPROVAL.md, "Push tripwire"). Keyed by the
-- chat as the approval keys name it (`web:<thread>`), like `owner_command_grants`, and kept for as
-- long as the chat lives, as its taint is. Written only by the governance layer; no tool reaches it.
CREATE TABLE IF NOT EXISTS owner_push_tripwire (
    scope      TEXT PRIMARY KEY,
    -- What tripped it: `cloud_read` or `cloud_allow`.
    source     TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
