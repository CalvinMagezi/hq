-- Pull requests HQ found in the owner's repositories and the task each one belongs to
-- (`hq_db::tasks::outside_work`). Ids and numbers only: never a title, a body or a commit message.
CREATE TABLE outside_work (
    repo TEXT NOT NULL,
    number INTEGER NOT NULL,
    head_sha TEXT NOT NULL,
    state TEXT NOT NULL,
    task_id TEXT,
    result TEXT NOT NULL,
    seen_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (repo, number)
);

CREATE INDEX outside_work_task ON outside_work (task_id);
