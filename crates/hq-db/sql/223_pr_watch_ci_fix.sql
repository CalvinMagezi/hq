-- The CI-failure state machine (autonomous pipeline, slice 3). A watch the pipeline made for a
-- published hq/* branch keeps that branch and the task it belongs to, so a failing run is traced
-- to the right branch even with several pull requests open in one repository. `last_signature`
-- is the fingerprint of the last real failure HQ tried to fix on the pull request; a new watch
-- for the same pull request inherits it, so the same error after a fix attempt stops the loop.
-- `failure_kind` is why the last failure happened (`infra` or `real`), so a review that approved
-- the work is not scored as a missed defect for a runner flake.
-- Device only.
ALTER TABLE pr_watches ADD COLUMN branch TEXT;
ALTER TABLE pr_watches ADD COLUMN task_id TEXT;
ALTER TABLE pr_watches ADD COLUMN last_signature TEXT;
ALTER TABLE pr_watches ADD COLUMN failure_kind TEXT;
