-- A version on every task row, so a writer can say "apply this only if the task is still the
-- one I read" (`task_update` `if_version`). The trigger bumps it on every UPDATE of the row
-- from any code path, so a write that forgot to bump it still moves the version. SQLite runs
-- no recursive triggers unless asked to, and the WHEN guard stops a second pass anyway.
ALTER TABLE tasks ADD COLUMN row_version INTEGER NOT NULL DEFAULT 0;

CREATE TRIGGER IF NOT EXISTS tasks_row_version_bump
AFTER UPDATE ON tasks
FOR EACH ROW
WHEN NEW.row_version = OLD.row_version
BEGIN
    UPDATE tasks SET row_version = OLD.row_version + 1 WHERE id = NEW.id;
END;
