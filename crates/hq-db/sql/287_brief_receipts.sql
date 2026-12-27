-- Which versions of which notes each brief was built from, so a reader can ask later what moved.
-- Only the newest are kept.
CREATE TABLE brief_receipts (
    id      TEXT PRIMARY KEY,
    at      TEXT NOT NULL,
    -- JSON: [[path, content hash], ...]
    sources TEXT NOT NULL
);
