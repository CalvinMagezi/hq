-- How long a claim says it may be silent before its task is free again (`quiet_minutes`).
-- NULL means the usual lease time. It can only make a lease last longer, never shorter.
ALTER TABLE task_work_sessions ADD COLUMN quiet_secs INTEGER;
