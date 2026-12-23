-- When real work last happened on a task. `tasks.updated_at` moves for bulk housekeeping too
-- (dozens of tasks share one second), so nothing age-based can trust it. This moves only for a
-- comment, a checkpoint, a lease claim or heartbeat, a link, a status move by someone other
-- than HQ's own sweeps, or a change to what the task says or who it is for.
--
-- A side table, not a column: a note on a task must not move its `row_version`, or every
-- comment would make another writer's `if_version` stale.
CREATE TABLE IF NOT EXISTS task_last_activity (
    task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    at TEXT NOT NULL
);

-- Backfill before the triggers exist. `updated_at` counts unless ten or more tasks share its
-- minute, which is what a bulk rewrite looks like.
WITH bulk(minute) AS (
    SELECT substr(datetime(updated_at), 1, 16) FROM tasks
    GROUP BY 1 HAVING COUNT(*) >= 10
)
INSERT OR IGNORE INTO task_last_activity (task_id, at)
SELECT t.id, MAX(
    COALESCE(datetime(t.created_at), datetime('now')),
    COALESCE((SELECT MAX(datetime(c.created_at)) FROM task_comments c
              WHERE c.task_id = t.id AND c.author NOT LIKE 'watch-%' AND c.author <> 'audit'), ''),
    COALESCE((SELECT MAX(datetime(e.occurred_at)) FROM task_events e
              WHERE e.task_id = t.id
                AND COALESCE(e.actor, '') NOT IN ('hq-stale-pass', 'hq-brief-park')), ''),
    COALESCE((SELECT MAX(datetime(s.last_heartbeat_at)) FROM task_work_sessions s
              WHERE s.task_id = t.id), ''),
    COALESCE((SELECT MAX(datetime(p.created_at)) FROM task_checkpoints p WHERE p.task_id = t.id), ''),
    COALESCE((SELECT MAX(datetime(l.created_at)) FROM task_links l WHERE l.task_id = t.id), ''),
    CASE WHEN substr(datetime(t.updated_at), 1, 16) IN (SELECT minute FROM bulk) THEN ''
         ELSE COALESCE(datetime(t.updated_at), '') END
)
FROM tasks t;

CREATE TRIGGER IF NOT EXISTS task_activity_on_create
AFTER INSERT ON tasks
BEGIN
    INSERT INTO task_last_activity (task_id, at)
    VALUES (NEW.id, COALESCE(datetime(NEW.created_at), datetime('now')))
    ON CONFLICT(task_id) DO UPDATE SET at = excluded.at;
END;

CREATE TRIGGER IF NOT EXISTS task_activity_on_edit
AFTER UPDATE OF title, description, priority, due_date, start_date, estimate_minutes,
    blocked_reason, waiting_on, parent_task_id, long_horizon ON tasks
WHEN OLD.title IS NOT NEW.title
    OR OLD.description IS NOT NEW.description
    OR OLD.priority IS NOT NEW.priority
    OR OLD.due_date IS NOT NEW.due_date
    OR OLD.start_date IS NOT NEW.start_date
    OR OLD.estimate_minutes IS NOT NEW.estimate_minutes
    OR OLD.blocked_reason IS NOT NEW.blocked_reason
    OR OLD.waiting_on IS NOT NEW.waiting_on
    OR OLD.parent_task_id IS NOT NEW.parent_task_id
    OR OLD.long_horizon IS NOT NEW.long_horizon
BEGIN
    INSERT INTO task_last_activity (task_id, at) VALUES (NEW.id, datetime('now'))
    ON CONFLICT(task_id) DO UPDATE SET at = excluded.at;
END;

-- A status move records an event with its actor; HQ's own sweeps are housekeeping.
CREATE TRIGGER IF NOT EXISTS task_activity_on_status
AFTER INSERT ON task_events
WHEN COALESCE(NEW.actor, '') NOT IN ('hq-stale-pass', 'hq-brief-park')
BEGIN
    INSERT INTO task_last_activity (task_id, at) VALUES (NEW.task_id, datetime('now'))
    ON CONFLICT(task_id) DO UPDATE SET at = excluded.at;
END;

-- A watch's note and the audit sample are about the task, not work on it.
CREATE TRIGGER IF NOT EXISTS task_activity_on_comment
AFTER INSERT ON task_comments
WHEN NEW.author NOT LIKE 'watch-%' AND NEW.author <> 'audit'
BEGIN
    INSERT INTO task_last_activity (task_id, at) VALUES (NEW.task_id, datetime('now'))
    ON CONFLICT(task_id) DO UPDATE SET at = excluded.at;
END;

CREATE TRIGGER IF NOT EXISTS task_activity_on_checkpoint
AFTER INSERT ON task_checkpoints
BEGIN
    INSERT INTO task_last_activity (task_id, at) VALUES (NEW.task_id, datetime('now'))
    ON CONFLICT(task_id) DO UPDATE SET at = excluded.at;
END;

CREATE TRIGGER IF NOT EXISTS task_activity_on_claim
AFTER INSERT ON task_work_sessions
BEGIN
    INSERT INTO task_last_activity (task_id, at) VALUES (NEW.task_id, datetime('now'))
    ON CONFLICT(task_id) DO UPDATE SET at = excluded.at;
END;

CREATE TRIGGER IF NOT EXISTS task_activity_on_heartbeat
AFTER UPDATE OF last_heartbeat_at ON task_work_sessions
WHEN OLD.last_heartbeat_at IS NOT NEW.last_heartbeat_at
BEGIN
    INSERT INTO task_last_activity (task_id, at) VALUES (NEW.task_id, datetime('now'))
    ON CONFLICT(task_id) DO UPDATE SET at = excluded.at;
END;

CREATE TRIGGER IF NOT EXISTS task_activity_on_link
AFTER INSERT ON task_links
BEGIN
    INSERT INTO task_last_activity (task_id, at) VALUES (NEW.task_id, datetime('now'))
    ON CONFLICT(task_id) DO UPDATE SET at = excluded.at;
END;

CREATE TRIGGER IF NOT EXISTS task_activity_on_tag
AFTER INSERT ON task_tags
BEGIN
    INSERT INTO task_last_activity (task_id, at) VALUES (NEW.task_id, datetime('now'))
    ON CONFLICT(task_id) DO UPDATE SET at = excluded.at;
END;

-- A delete also fires while the task itself is being deleted, hence the EXISTS.
CREATE TRIGGER IF NOT EXISTS task_activity_on_untag
AFTER DELETE ON task_tags
BEGIN
    INSERT INTO task_last_activity (task_id, at)
    SELECT OLD.task_id, datetime('now') WHERE EXISTS (SELECT 1 FROM tasks WHERE id = OLD.task_id)
    ON CONFLICT(task_id) DO UPDATE SET at = excluded.at;
END;

CREATE TRIGGER IF NOT EXISTS task_activity_on_assign
AFTER INSERT ON task_assignees
BEGIN
    INSERT INTO task_last_activity (task_id, at) VALUES (NEW.task_id, datetime('now'))
    ON CONFLICT(task_id) DO UPDATE SET at = excluded.at;
END;

CREATE TRIGGER IF NOT EXISTS task_activity_on_unassign
AFTER DELETE ON task_assignees
BEGIN
    INSERT INTO task_last_activity (task_id, at)
    SELECT OLD.task_id, datetime('now') WHERE EXISTS (SELECT 1 FROM tasks WHERE id = OLD.task_id)
    ON CONFLICT(task_id) DO UPDATE SET at = excluded.at;
END;
