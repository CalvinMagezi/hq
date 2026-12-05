-- The version a coding helper reported (`<program> --version`) when HQ last looked at it on a
-- computer. NULL when it is not installed, or the program would not say.
ALTER TABLE helper_status ADD COLUMN version TEXT;
