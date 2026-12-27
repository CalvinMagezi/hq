-- What HQ did through a connected tool that reached somebody (a send, a share, a delete), so a
-- second agent can see it and a repeat is shown to the owner. `connected_files` remembers each file
-- uploaded to a tool, so a later send that names the upload can say which file it is.
CREATE TABLE connected_sends (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at TEXT NOT NULL,
    server TEXT NOT NULL,
    -- The Lockbox item the server is used with; NULL when it is not used with one.
    item TEXT,
    actor TEXT,
    who TEXT NOT NULL,
    action TEXT NOT NULL,
    -- Lower case addresses, sorted, one per line.
    people TEXT NOT NULL,
    subject TEXT,
    message_id TEXT,
    -- JSON array of {name, path, bytes}.
    files TEXT NOT NULL,
    ok INTEGER NOT NULL,
    error TEXT
);
CREATE INDEX connected_sends_at ON connected_sends (server, at);

CREATE TABLE connected_files (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at TEXT NOT NULL,
    server TEXT NOT NULL,
    who TEXT NOT NULL,
    -- The name the tool was given.
    name TEXT NOT NULL,
    -- NULL when the agent sent the bytes itself.
    path TEXT,
    bytes INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    -- JSON object: what the tool answered that a later call names the upload by.
    handle TEXT NOT NULL
);
CREATE INDEX connected_files_server ON connected_files (server, id);
