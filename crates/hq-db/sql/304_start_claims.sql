-- A helper start that is under way (hq_tools::harness_session::start_claim), so independent starts
-- run side by side and the ones that would collide wait, across every process sharing this
-- database. A row is removed when its start ends. One left expired, with `expires_at` 0, is a
-- start whose outcome nobody knows and is looked into before the next one.
CREATE TABLE IF NOT EXISTS start_claims (
    path       TEXT PRIMARY KEY,
    holder     TEXT NOT NULL,
    expires_at INTEGER NOT NULL
);
