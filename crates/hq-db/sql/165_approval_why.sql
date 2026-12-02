-- Why an approval was asked, for `hq approvals census`. `why` is `policy` (the tool always asks the
-- owner), `taint` (it asked only because the chat had read untrusted text) or empty for rows from
-- before this column. `tainted` is whether the chat had read untrusted text when it asked.
ALTER TABLE owner_approvals ADD COLUMN why TEXT NOT NULL DEFAULT '';
ALTER TABLE owner_approvals ADD COLUMN tainted INTEGER NOT NULL DEFAULT 0;
