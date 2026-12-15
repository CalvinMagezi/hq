-- The legacy `hq_coder` job queue is gone (its work now runs as `hq-edge` sessions, see
-- `edge_sessions`). Its per-task run record, `coder_jobs` (created by 119, changed by 188 and 197),
-- has no reader left, so it and its index are dropped. The tasks it pointed at are untouched.
-- Safe on a fresh database (the table was just made by 119) and on one that never held a job.
DROP INDEX IF EXISTS idx_coder_jobs_phase;
DROP TABLE IF EXISTS coder_jobs;
