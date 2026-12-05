-- A reminder can hand over a file: the vault path of a finished export, opened from the inbox
-- item the reminder raises (docs/REMINDERS.md). Empty for every reminder written before this.
ALTER TABLE reminders ADD COLUMN file TEXT;
