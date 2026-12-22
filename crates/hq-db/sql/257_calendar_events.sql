-- The owner's calendar events, copied from each account intake reads so the briefs and the
-- meeting pipeline work on this device with no network. Titles and attendee names come from
-- whoever sent the invite: external text, shown to the owner and never treated as their words.
CREATE TABLE IF NOT EXISTS calendar_events (
    account    TEXT NOT NULL,
    event_id   TEXT NOT NULL,
    series_id  TEXT NOT NULL DEFAULT '',
    title      TEXT NOT NULL DEFAULT '',
    starts_at  INTEGER NOT NULL,
    ends_at    INTEGER NOT NULL,
    all_day    INTEGER NOT NULL DEFAULT 0 CHECK (all_day IN (0, 1)),
    -- JSON list of names, no addresses.
    attendees  TEXT NOT NULL DEFAULT '[]',
    link       TEXT NOT NULL DEFAULT '',
    seen_at    INTEGER NOT NULL,
    PRIMARY KEY (account, event_id)
);
CREATE INDEX IF NOT EXISTS idx_calendar_events_starts ON calendar_events (starts_at);
CREATE INDEX IF NOT EXISTS idx_calendar_events_ends ON calendar_events (ends_at);
