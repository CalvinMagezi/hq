-- The verdict a review helper gave through `report_review` (JSON, kept as sent). Written once,
-- by the session it belongs to, and read by the verification pass that started that session
-- (docs/TASK_VERIFICATION.md, "Reviews by a helper"). A row with none behaves as it always did.
ALTER TABLE harness_sessions ADD COLUMN review_verdict TEXT;
