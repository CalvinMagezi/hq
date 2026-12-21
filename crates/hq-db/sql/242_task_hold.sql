-- Parked and proposed: two holds that keep a task out of every queue until the owner, or a
-- named rule, lifts them.
--
-- Shelving only hides a task from lists, and by design any claim, create or status change
-- brings a shelved task, its parent and its whole list back. Parking the backlog by shelving
-- therefore leaked: the first helper that touched one task un-shelved its list. A hold is a
-- separate fact that `surface()` never lifts and that `task_next`, the overview and the stale
-- pass honour.
--   parked    the owner or a rule set the task aside on purpose
--   proposed  an intake source suggested it and nobody has accepted it yet
ALTER TABLE tasks ADD COLUMN hold TEXT CHECK (hold IS NULL OR hold IN ('parked', 'proposed'));
ALTER TABLE tasks ADD COLUMN hold_at TEXT;
ALTER TABLE tasks ADD COLUMN hold_by TEXT;
ALTER TABLE tasks ADD COLUMN hold_reason TEXT;
CREATE INDEX IF NOT EXISTS idx_tasks_hold ON tasks(hold) WHERE hold IS NOT NULL;

-- Who set a hold and who lifted it, one row each, kept after the hold is gone. A rule that
-- lifts a task names itself in `by`.
CREATE TABLE IF NOT EXISTS task_hold_log (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id   TEXT NOT NULL REFERENCES tasks(id),
    action    TEXT NOT NULL CHECK (action IN ('park', 'propose', 'lift')),
    hold      TEXT NOT NULL CHECK (hold IN ('parked', 'proposed')),
    by        TEXT NOT NULL,
    reason    TEXT,
    at        TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_task_hold_log_task ON task_hold_log(task_id, id);

-- Open work that was already shelved is exactly what an earlier parking pass hid. Hold it
-- so the next helper that touches a neighbour cannot bring it back.
UPDATE tasks
   SET hold = 'parked', hold_at = shelved_at, hold_by = 'migration',
       hold_reason = 'shelved before holds existed'
 WHERE shelved_at IS NOT NULL AND archived_at IS NULL AND status <> 'complete';
INSERT INTO task_hold_log (task_id, action, hold, by, reason, at)
     SELECT id, 'park', 'parked', 'migration', 'shelved before holds existed', COALESCE(hold_at, datetime('now'))
       FROM tasks WHERE hold = 'parked' AND hold_by = 'migration';
