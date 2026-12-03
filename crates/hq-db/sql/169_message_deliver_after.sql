-- A message a session schedules for later (docs/AGENT_MESSAGING.md, "Reminding yourself").
-- `deliver_after` is a UTC `datetime('now')` text. A message is claimed only once it is due, so a
-- row with no value (every row written before this) behaves exactly as it always did.
ALTER TABLE task_comments ADD COLUMN deliver_after TEXT;
