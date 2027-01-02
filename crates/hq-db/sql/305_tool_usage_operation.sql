-- What a call did, for the tools where one name covers several things (a fixed tag such as
-- `sheet` or `done`, never an argument or a path), and `none` for a call that did not do its work
-- (held for the owner, refused, timed out, a preview or a read). NULL means the name says it, or,
-- on rows from before this column, that it is not known.
ALTER TABLE tool_usage ADD COLUMN operation TEXT;
