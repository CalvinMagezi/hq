-- What an `hq-edge` session started from and what its coder said.
--
-- `base_ref` is the branch, tag or commit the checkout was fetched at (NULL for the default branch),
-- `base_commit` the commit that turned out to be, and `report` the coder's last words, which are
-- the whole result of a run that changed no file.
ALTER TABLE edge_sessions ADD COLUMN base_ref TEXT;
ALTER TABLE edge_sessions ADD COLUMN base_commit TEXT;
ALTER TABLE edge_sessions ADD COLUMN report TEXT;
