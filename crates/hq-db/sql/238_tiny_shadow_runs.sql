-- Tiny-model shadow runs (TINY-0). A small head on this machine runs beside a call that already
-- has an answer (a model's, or the rules' own), and the two are compared here. Nothing reads
-- these rows to act: they only say how often the head would have agreed. A label row keeps the
-- text's embedding (a few hundred numbers, never the text) so a head can be trained and scored
-- on what the cloud call said; a text row keeps only the overlap score. Rows are pruned after
-- `tiny_models.retention_days`.
CREATE TABLE IF NOT EXISTS tiny_shadow_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    site TEXT NOT NULL,
    at TEXT NOT NULL,
    -- First 16 hex chars of the SHA-256 of the redacted input, so one input counts once.
    input_hash TEXT NOT NULL,
    -- 'label' (the answer is one of a few labels) or 'text' (the answer is a short text).
    kind TEXT NOT NULL,
    -- What the call the head shadows answered, for a label site.
    reference TEXT,
    -- What the head would have answered, or NULL when it abstained.
    head TEXT,
    head_confidence REAL,
    abstained INTEGER NOT NULL DEFAULT 0,
    -- 1 when the head's answer matched the reference, 0 when not, NULL when it abstained.
    agreed INTEGER,
    -- Word overlap between the head's text and the reference text, for a text site.
    overlap REAL,
    -- Little-endian f32 values of the input's embedding, label sites only.
    embedding BLOB,
    head_micros INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_tiny_shadow_runs_input ON tiny_shadow_runs(site, input_hash);
CREATE INDEX IF NOT EXISTS idx_tiny_shadow_runs_site_at ON tiny_shadow_runs(site, at);
