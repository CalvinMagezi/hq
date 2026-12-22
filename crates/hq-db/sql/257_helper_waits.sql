-- A chat whose helper start found every slot taken (`agent_host.max_live_helpers`), so it can be
-- told when one frees. One row per chat.
CREATE TABLE IF NOT EXISTS helper_waits (
    thread_id TEXT PRIMARY KEY,
    since     INTEGER NOT NULL
);
