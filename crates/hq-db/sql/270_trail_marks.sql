-- Trail marks: one-line notes agents leave for each other about a place (a repository, or
-- everywhere), so the next one does not learn the same thing the hard way. Like an ant trail they
-- fade by themselves, grow stronger when a second agent confirms them and go when enough say they
-- are wrong. See docs/TRAIL_MARKS.md.
CREATE TABLE trail_marks (
    id         TEXT PRIMARY KEY,
    place      TEXT NOT NULL,              -- lowercase repository folder name, '' is everywhere
    kind       TEXT NOT NULL CHECK (kind IN ('warn', 'tip')),
    text       TEXT NOT NULL,
    norm       TEXT NOT NULL,              -- the text folded, so the same note said twice is one
    author     TEXT NOT NULL,              -- actor id the transport proved
    created_at INTEGER NOT NULL,           -- Unix seconds, as are the other times here
    expires_at INTEGER NOT NULL,
    shown      INTEGER NOT NULL DEFAULT 0  -- times it was put in a helper's first prompt
);
CREATE UNIQUE INDEX idx_trail_marks_norm ON trail_marks (place, norm);
CREATE INDEX idx_trail_marks_live ON trail_marks (place, expires_at);
CREATE TABLE trail_mark_votes (
    mark_id TEXT NOT NULL REFERENCES trail_marks(id) ON DELETE CASCADE,
    voter   TEXT NOT NULL,
    wrong   INTEGER NOT NULL,
    at      INTEGER NOT NULL,
    PRIMARY KEY (mark_id, voter)
);
