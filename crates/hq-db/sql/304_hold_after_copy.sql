-- A hub made from a copy cannot know what the owner disconnected or paused after the copy was
-- taken, so its connections wait for the owner's word (`hq_db::copy_hold`). NULL: not held.
ALTER TABLE mcp_oauth_grants ADD COLUMN hold TEXT;
ALTER TABLE principals ADD COLUMN hold TEXT;
