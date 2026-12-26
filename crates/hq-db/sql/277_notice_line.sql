-- HQ's own one line of a whole permission request, for a phone's notice and home screen, which have
-- room for a line and not for the card. Written only by HQ code that words the request from its own
-- facts, never from a model's text.
ALTER TABLE value_items ADD COLUMN notice_line TEXT;
-- 1 when a yes may be given from there: what it allows is neither lasting nor beyond undoing.
ALTER TABLE value_items ADD COLUMN notice_may_allow INTEGER NOT NULL DEFAULT 0;
