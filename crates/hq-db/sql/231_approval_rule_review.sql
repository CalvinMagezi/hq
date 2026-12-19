-- A rule made from a streak of approvals is reviewed a week later: HQ asks the owner whether to
-- keep it for good or reset it (docs/security/APPROVAL_RULES.md, "The week-one review").
-- `review_at` is when the question is due (null for a rule made before this, which keeps the old
-- month-idle lapse), `kept_at` when the owner kept it (a kept rule has no end date), and
-- `review_item` the inbox item that asks. Written only by the owner's own paths and the daemon's
-- review pass; no tool reaches these columns.
ALTER TABLE approval_rules ADD COLUMN review_at INTEGER;
ALTER TABLE approval_rules ADD COLUMN kept_at INTEGER;
ALTER TABLE approval_rules ADD COLUMN review_item TEXT;
