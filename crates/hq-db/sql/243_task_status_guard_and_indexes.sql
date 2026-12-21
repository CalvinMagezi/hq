-- Task status hygiene and the indexes the default lists and the claim rate limit read.
--
-- A stray `done` status once reached a row by a raw write, and every status query then
-- missed it. Move it to `complete`, then refuse any status outside the five the board knows.
-- SQLite cannot add a CHECK to an existing column, and a rebuild of `tasks` would rewrite
-- every dependent table, so two triggers guard inserts and status updates instead.
UPDATE tasks
   SET status = 'complete',
       completed_at = COALESCE(completed_at, updated_at)
 WHERE status NOT IN ('to_do', 'in_progress', 'blocked', 'ready_for_review', 'complete')
   AND status IN ('done', 'completed', 'closed');

CREATE TRIGGER IF NOT EXISTS tasks_status_guard_insert
BEFORE INSERT ON tasks
WHEN NEW.status NOT IN ('to_do', 'in_progress', 'blocked', 'ready_for_review', 'complete')
BEGIN
    SELECT RAISE(ABORT, 'unknown task status: expected to_do, in_progress, blocked, ready_for_review or complete');
END;

CREATE TRIGGER IF NOT EXISTS tasks_status_guard_update
BEFORE UPDATE OF status ON tasks
WHEN NEW.status NOT IN ('to_do', 'in_progress', 'blocked', 'ready_for_review', 'complete')
BEGIN
    SELECT RAISE(ABORT, 'unknown task status: expected to_do, in_progress, blocked, ready_for_review or complete');
END;

-- The default task list sorts by updated_at; agents and the ledger look up by who.
CREATE INDEX IF NOT EXISTS idx_tasks_updated ON tasks(updated_at);
CREATE INDEX IF NOT EXISTS idx_tasks_created_by ON tasks(created_by);
CREATE INDEX IF NOT EXISTS idx_task_events_actor ON task_events(actor) WHERE actor IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_task_events_occurred ON task_events(occurred_at);
-- The claim rate limit counts one actor's recent leases.
CREATE INDEX IF NOT EXISTS idx_task_work_sessions_actor ON task_work_sessions(actor, started_at);
CREATE INDEX IF NOT EXISTS idx_task_comments_author ON task_comments(author);
