-- A word index over live tasks' titles and descriptions, so the duplicate check on
-- `task_create` scores a few hundred likely matches instead of reading every task.
-- `task_fts_map` gives each task a stable rowid (`tasks` has a text key).
CREATE TABLE IF NOT EXISTS task_fts_map (
    docid INTEGER PRIMARY KEY,
    task_id TEXT NOT NULL UNIQUE
);
CREATE VIRTUAL TABLE IF NOT EXISTS task_fts USING fts5(
    title, description, tokenize = "unicode61 remove_diacritics 0"
);
CREATE VIRTUAL TABLE IF NOT EXISTS task_fts_vocab USING fts5vocab(task_fts, 'row');

INSERT OR IGNORE INTO task_fts_map (task_id) SELECT id FROM tasks WHERE archived_at IS NULL;
INSERT INTO task_fts (rowid, title, description)
SELECT m.docid, t.title, COALESCE(t.description, '')
FROM task_fts_map m JOIN tasks t ON t.id = m.task_id;
-- One merged segment, so the first duplicate checks read the word list quickly.
INSERT INTO task_fts (task_fts) VALUES ('optimize');

CREATE TRIGGER IF NOT EXISTS task_fts_on_create
AFTER INSERT ON tasks
WHEN NEW.archived_at IS NULL
BEGIN
    INSERT INTO task_fts_map (task_id) VALUES (NEW.id) ON CONFLICT(task_id) DO NOTHING;
    INSERT INTO task_fts (rowid, title, description)
    SELECT docid, NEW.title, COALESCE(NEW.description, '') FROM task_fts_map WHERE task_id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS task_fts_on_edit
AFTER UPDATE OF title, description, archived_at ON tasks
WHEN OLD.title IS NOT NEW.title
    OR OLD.description IS NOT NEW.description
    OR (OLD.archived_at IS NULL) <> (NEW.archived_at IS NULL)
BEGIN
    DELETE FROM task_fts WHERE rowid = (SELECT docid FROM task_fts_map WHERE task_id = OLD.id);
    INSERT INTO task_fts_map (task_id) VALUES (NEW.id) ON CONFLICT(task_id) DO NOTHING;
    INSERT INTO task_fts (rowid, title, description)
    SELECT docid, NEW.title, COALESCE(NEW.description, '') FROM task_fts_map
    WHERE task_id = NEW.id AND NEW.archived_at IS NULL;
END;

CREATE TRIGGER IF NOT EXISTS task_fts_on_delete
AFTER DELETE ON tasks
BEGIN
    DELETE FROM task_fts WHERE rowid = (SELECT docid FROM task_fts_map WHERE task_id = OLD.id);
    DELETE FROM task_fts_map WHERE task_id = OLD.id;
END;
