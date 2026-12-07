-- A coding job's budget is either HQ's to manage or the owner's word. A job started with the
-- default budget is `budget_firm = 0`: HQ may raise it in steps up to the owner's ceiling while
-- the job is working, so it does not stop for want of a few cents. A budget the owner (or the
-- chat, on the owner's approval) named is firm: HQ keeps to it, and a job that reaches it waits
-- for a raise instead of being parked.
ALTER TABLE coder_jobs ADD COLUMN budget_firm INTEGER NOT NULL DEFAULT 0;
