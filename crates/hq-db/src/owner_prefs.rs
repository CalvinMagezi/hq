//! Choices the owner makes in the web app that HQ's own background work reads (`sql/139_owner_prefs.sql`).
//!
//! A pref overrides the config file's value for the same thing, so the owner can change it without editing
//! files. Only keys listed in [`KNOWN`] can be stored, and each has its own check on the value, so nothing
//! else can be written through the web route.

use crate::Database;
use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, params};

/// Whether HQ writes a short title for a chat after its first reply (`true` or `false`).
pub const CHAT_AUTO_TITLE: &str = "chat.auto_title";
/// Which helper requests reach the owner: `nothing`, `loses_work` or `everything`.
pub const HELPERS_ASK_LEVEL: &str = "helpers.ask_level";

/// How many focus lanes may be active at once, 1 to 5 (`crate::focus_lanes`).
pub const FOCUS_MAX_LANES: &str = "focus.max_lanes";

/// Whether HQ fixes the links it is certain about after each notes check (`true` or `false`).
/// The owner's answer to the offer in the Inbox; the config key `daemon.vault_auto_fix` turns
/// it on too, and either is enough.
pub const VAULT_AUTO_FIX: &str = "vault.auto_fix";
/// The IANA zone the owner's times mean (`Africa/Kampala`). Reminders and daily nudges read it.
pub const OWNER_TIMEZONE: &str = "owner.timezone";

/// Whether HQ saves new notes about what the owner says (`true` or `false`). Off means paused:
/// nothing new is learned, and what is already saved is still used and still listed.
pub const MEMORY_LEARNING: &str = "memory.learning";

/// Whether HQ may send saved notes to a model to be summarised in the background (`true` or
/// `false`). Without an answer the config key `daemon.memory_consolidation` decides, and that is off.
pub const MEMORY_CONSOLIDATION: &str = "memory.consolidation";

/// Whether the main chat shows topics (`true` or `false`). The owner's answer wins both ways; with
/// none, the config key `topics.enabled` decides, and that is on unless the config turns it off.
pub const TOPICS_ENABLED: &str = "topics.enabled";

/// Hours in which HQ holds its pushes and its reminder follow-ups, as `HH:MM-HH:MM` in the owner's
/// own time (`21:00-07:00` wraps midnight), or `off`. With no answer the config file decides
/// (`web_push.quiet_hours_utc`, `reminders.quiet_hours`).
pub const NOTIFY_QUIET_HOURS: &str = "notify.quiet_hours";

/// When the three daily briefs are due, as `HH:MM` in the owner's own time, or `off`
/// (`hq_core::briefs`). With no answer the slot's default time applies.
pub const BRIEFS_MORNING: &str = "briefs.morning";
pub const BRIEFS_MIDDAY: &str = "briefs.midday";
pub const BRIEFS_EVENING: &str = "briefs.evening";
/// Whether the evening brief suggests work that could run overnight (`true` or `false`, on unless
/// turned off).
pub const BRIEFS_SUGGEST_WORK: &str = "briefs.suggest_work";
/// Whether a brief with nothing in it says so in one quiet line (`true` or `false`, off unless
/// turned on).
pub const BRIEFS_SAY_NOTHING: &str = "briefs.say_nothing";

/// How HQ speaks first: `message` (one morning message in the chat, and otherwise only when work is
/// done or blocked) or `cards` (the three daily cards and the repeated asks). `message` unless the
/// owner chose.
pub const BRIEFS_STYLE: &str = "briefs.style";
pub const STYLE_MESSAGE: &str = "message";
pub const STYLE_CARDS: &str = "cards";

/// Every key that may be stored.
pub const KNOWN: [&str; 15] = [
    TOPICS_ENABLED,
    MEMORY_LEARNING,
    MEMORY_CONSOLIDATION,
    CHAT_AUTO_TITLE,
    HELPERS_ASK_LEVEL,
    FOCUS_MAX_LANES,
    VAULT_AUTO_FIX,
    OWNER_TIMEZONE,
    NOTIFY_QUIET_HOURS,
    BRIEFS_MORNING,
    BRIEFS_MIDDAY,
    BRIEFS_EVENING,
    BRIEFS_SUGGEST_WORK,
    BRIEFS_SAY_NOTHING,
    BRIEFS_STYLE,
];

/// Whether `value` is one this key accepts.
pub fn valid(key: &str, value: &str) -> bool {
    match key {
        CHAT_AUTO_TITLE | MEMORY_LEARNING | MEMORY_CONSOLIDATION | VAULT_AUTO_FIX
        | TOPICS_ENABLED | BRIEFS_SUGGEST_WORK | BRIEFS_SAY_NOTHING => {
            matches!(value, "true" | "false")
        }
        BRIEFS_MORNING | BRIEFS_MIDDAY | BRIEFS_EVENING => hq_core::briefs::valid_slot_pref(value),
        BRIEFS_STYLE => matches!(value, STYLE_MESSAGE | STYLE_CARDS),
        HELPERS_ASK_LEVEL => matches!(value, "nothing" | "loses_work" | "everything"),
        FOCUS_MAX_LANES => matches!(value, "1" | "2" | "3" | "4" | "5"),
        OWNER_TIMEZONE => value.parse::<chrono_tz::Tz>().is_ok(),
        NOTIFY_QUIET_HOURS => value == "off" || parse_window(value).is_some(),
        _ => false,
    }
}

/// `"21:00-07:00"` as minutes after midnight (start, end). Equal ends are not a window.
fn parse_window(raw: &str) -> Option<(u32, u32)> {
    use chrono::Timelike;
    let (a, b) = raw.split_once('-')?;
    let minutes = |t: &str| {
        let t = chrono::NaiveTime::parse_from_str(t.trim(), "%H:%M").ok()?;
        Some(t.hour() * 60 + t.minute())
    };
    let (start, end) = (minutes(a)?, minutes(b)?);
    (start != end).then_some((start, end))
}

/// The owner's saved signature (`hq_convert::pdf_form::Signature` as JSON). Not in [`KNOWN`], so
/// the preferences route cannot read or write it: only the signature routes set it, from the
/// owner's own drawing or photo, and no tool a model calls can.
const SIGNATURE: &str = "signature";

pub fn signature(db: &Database) -> Result<Option<String>> {
    get(db, SIGNATURE)
}

pub fn save_drawn_signature(db: &Database, json: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO owner_prefs (key, value, updated_at) VALUES (?1, ?2, datetime('now')) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![SIGNATURE, json],
        )?;
        Ok(())
    })
}

pub fn remove_drawn_signature(db: &Database) -> Result<()> {
    clear(db, SIGNATURE)
}

/// The stored value, or None when the owner never set it.
pub fn get(db: &Database, key: &str) -> Result<Option<String>> {
    db.with_conn(|c| get_on(c, key))
}

fn get_on(conn: &rusqlite::Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM owner_prefs WHERE key = ?1",
            params![key],
            |r| r.get::<_, String>(0),
        )
        .optional()?)
}

/// Stores a value. A key or value this module does not know is refused.
pub fn set(db: &Database, key: &str, value: &str) -> Result<()> {
    if !valid(key, value) {
        bail!("'{value}' is not a choice for {key}");
    }
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO owner_prefs (key, value, updated_at) VALUES (?1, ?2, datetime('now')) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value],
        )?;
        Ok(())
    })
}

/// Whether HQ keeps to the three moments ([`BRIEFS_STYLE`]) and not to the daily cards.
pub fn three_moments(db: &Database) -> bool {
    !matches!(get(db, BRIEFS_STYLE), Ok(Some(v)) if v == STYLE_CARDS)
}

/// Whether topics are on: the owner's answer when they gave one (on or off), else the config key.
pub fn topics_on(db: &Database, config_on: bool) -> bool {
    topics_choice(get(db, TOPICS_ENABLED), config_on)
}

/// [`topics_on`] on a connection the caller holds.
pub fn topics_on_conn(conn: &rusqlite::Connection, config_on: bool) -> bool {
    topics_choice(get_on(conn, TOPICS_ENABLED), config_on)
}

fn topics_choice(stored: Result<Option<String>>, config_on: bool) -> bool {
    match stored {
        Ok(Some(v)) if v == "true" => true,
        Ok(Some(v)) if v == "false" => false,
        _ => config_on,
    }
}

/// Whether the owner said HQ may fix the links it is certain about. Off until they say so.
pub fn vault_auto_fix_on(db: &Database) -> bool {
    matches!(get(db, VAULT_AUTO_FIX), Ok(Some(v)) if v == "true")
}

/// The owner's chosen zone, when they set one and it still parses.
pub fn timezone(db: &Database) -> Option<chrono_tz::Tz> {
    get(db, OWNER_TIMEZONE)
        .ok()
        .flatten()
        .and_then(|z| z.parse().ok())
}

/// The owner's wall clock at `now`: the hour and the date in their zone when they set one, and on
/// this machine's clock when they did not.
pub fn wall_clock(db: &Database, now: chrono::DateTime<chrono::Utc>) -> (u32, chrono::NaiveDate) {
    use chrono::Timelike;
    let local = crate::owner_clock::local(db, now);
    (local.hour(), local.date_naive())
}

/// Removes a stored answer, so the config file decides again. A key that was never set is fine.
pub fn clear(db: &Database, key: &str) -> Result<()> {
    if !KNOWN.contains(&key) {
        bail!("'{key}' is not an owner preference");
    }
    db.with_conn(|c| {
        c.execute("DELETE FROM owner_prefs WHERE key = ?1", params![key])?;
        Ok(())
    })
}

/// The owner's quiet hours in their own time: `None` when they never answered, `Some("")` for
/// "off" (the empty text `reminders.quiet_hours` already uses for that), else `HH:MM-HH:MM`.
pub fn quiet_hours(db: &Database) -> Option<String> {
    match get(db, NOTIFY_QUIET_HOURS).ok().flatten()?.as_str() {
        "off" => Some(String::new()),
        spec if parse_window(spec).is_some() => Some(spec.to_string()),
        _ => None,
    }
}

/// The owner's quiet hours as minutes after midnight UTC (start, end) at `now`: the outer `None`
/// when they never answered, the inner `None` for "off". Their zone's offset at `now` is applied, so
/// a zone that changes its clock still lands on the right hours.
pub fn quiet_window_utc(
    db: &Database,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<Option<(u32, u32)>> {
    let spec = quiet_hours(db)?;
    let Some((start, end)) = parse_window(&spec) else {
        return Some(None);
    };
    let offset_secs = crate::owner_clock::local(db, now)
        .offset()
        .local_minus_utc();
    let shift = |m: u32| (i64::from(m) - i64::from(offset_secs) / 60).rem_euclid(24 * 60) as u32;
    Some(Some((shift(start), shift(end))))
}

/// Whether HQ names chats after their first reply. On unless the owner turned it off.
pub fn auto_title_on(db: &Database) -> bool {
    !matches!(get(db, CHAT_AUTO_TITLE), Ok(Some(v)) if v == "false")
}

/// Whether HQ saves new notes from chats. On unless the owner paused it.
pub fn memory_learning_on(db: &Database) -> bool {
    !matches!(get(db, MEMORY_LEARNING), Ok(Some(v)) if v == "false")
}

/// Whether saved notes may be sent to a model to be summarised. The owner's answer wins; with
/// none, `config_default` (the `daemon.memory_consolidation` key, off unless the file says so).
pub fn memory_consolidation_on(db: &Database, config_default: bool) -> bool {
    match get(db, MEMORY_CONSOLIDATION) {
        Ok(Some(v)) => v == "true",
        _ => config_default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consolidation_follows_the_config_until_the_owner_answers() {
        let db = Database::open_memory().unwrap();
        assert!(!memory_consolidation_on(&db, false));
        assert!(memory_consolidation_on(&db, true));
        set(&db, MEMORY_CONSOLIDATION, "true").unwrap();
        assert!(memory_consolidation_on(&db, false));
        set(&db, MEMORY_CONSOLIDATION, "false").unwrap();
        assert!(
            !memory_consolidation_on(&db, true),
            "an answer beats the file"
        );
        assert!(set(&db, MEMORY_CONSOLIDATION, "maybe").is_err());
    }

    #[test]
    fn learning_is_on_until_the_owner_pauses_it() {
        let db = Database::open_memory().unwrap();
        assert!(memory_learning_on(&db));
        set(&db, MEMORY_LEARNING, "false").unwrap();
        assert!(!memory_learning_on(&db));
        set(&db, MEMORY_LEARNING, "true").unwrap();
        assert!(memory_learning_on(&db));
        assert!(set(&db, MEMORY_LEARNING, "maybe").is_err());
    }

    #[test]
    fn a_choice_is_stored_replaced_and_read_back() {
        let db = Database::open_memory().unwrap();
        assert_eq!(get(&db, HELPERS_ASK_LEVEL).unwrap(), None);
        set(&db, HELPERS_ASK_LEVEL, "loses_work").unwrap();
        set(&db, HELPERS_ASK_LEVEL, "everything").unwrap();
        assert_eq!(
            get(&db, HELPERS_ASK_LEVEL).unwrap().as_deref(),
            Some("everything")
        );
    }

    #[test]
    fn only_known_keys_and_their_own_values_are_accepted() {
        let db = Database::open_memory().unwrap();
        assert!(set(&db, "something.else", "true").is_err());
        assert!(set(&db, CHAT_AUTO_TITLE, "maybe").is_err());
        assert!(set(&db, HELPERS_ASK_LEVEL, "always").is_err());
        assert_eq!(get(&db, "something.else").unwrap(), None);
    }

    #[test]
    fn quiet_hours_are_the_owners_own_time_and_reach_the_clock_in_utc() {
        use chrono::TimeZone;
        let db = Database::open_memory().unwrap();
        let now = chrono::Utc.with_ymd_and_hms(2030, 1, 1, 12, 0, 0).unwrap();
        assert_eq!(quiet_hours(&db), None);
        assert_eq!(
            quiet_window_utc(&db, now),
            None,
            "no answer: the file decides"
        );
        set(&db, OWNER_TIMEZONE, "Africa/Kampala").unwrap();
        set(&db, NOTIFY_QUIET_HOURS, "22:00-06:30").unwrap();
        assert_eq!(quiet_hours(&db).as_deref(), Some("22:00-06:30"));
        // Kampala is UTC+3: 22:00 there is 19:00 UTC, 06:30 there is 03:30 UTC.
        assert_eq!(
            quiet_window_utc(&db, now),
            Some(Some((19 * 60, 3 * 60 + 30)))
        );
        set(&db, OWNER_TIMEZONE, "America/New_York").unwrap();
        // January in New York is UTC-5: 22:00 there is 03:00 UTC the next day.
        assert_eq!(
            quiet_window_utc(&db, now),
            Some(Some((3 * 60, 11 * 60 + 30)))
        );
        set(&db, NOTIFY_QUIET_HOURS, "off").unwrap();
        assert_eq!(quiet_hours(&db).as_deref(), Some(""));
        assert_eq!(quiet_window_utc(&db, now), Some(None));
        clear(&db, NOTIFY_QUIET_HOURS).unwrap();
        assert_eq!(quiet_hours(&db), None);
        for bad in ["", "22:00", "08:00-08:00", "25:00-07:00", "night"] {
            assert!(set(&db, NOTIFY_QUIET_HOURS, bad).is_err(), "{bad}");
        }
        assert!(clear(&db, "something.else").is_err());
    }

    #[test]
    fn the_owner_timezone_must_be_a_real_zone() {
        let db = Database::open_memory().unwrap();
        assert!(timezone(&db).is_none());
        assert!(set(&db, OWNER_TIMEZONE, "Mars/Olympus").is_err());
        set(&db, OWNER_TIMEZONE, "Africa/Kampala").unwrap();
        assert_eq!(timezone(&db), Some(chrono_tz::Africa::Kampala));
    }

    #[test]
    fn the_wall_clock_follows_the_owners_zone_not_the_servers() {
        use chrono::TimeZone;
        let db = Database::open_memory().unwrap();
        set(&db, OWNER_TIMEZONE, "Africa/Kampala").unwrap();
        // 22:00 UTC is 01:00 the next day in Kampala: the middle of the night.
        let late = chrono::Utc
            .with_ymd_and_hms(2026, 11, 26, 22, 0, 0)
            .unwrap();
        let (hour, date) = wall_clock(&db, late);
        assert_eq!(hour, 1);
        assert_eq!(date.to_string(), "2026-11-27");
        // 06:00 UTC is 09:00 there, inside waking hours.
        let morning = chrono::Utc.with_ymd_and_hms(2026, 11, 26, 6, 0, 0).unwrap();
        assert_eq!(wall_clock(&db, morning).0, 9);
    }

    #[test]
    fn chat_titles_are_on_until_turned_off() {
        let db = Database::open_memory().unwrap();
        assert!(auto_title_on(&db));
        set(&db, CHAT_AUTO_TITLE, "false").unwrap();
        assert!(!auto_title_on(&db));
        set(&db, CHAT_AUTO_TITLE, "true").unwrap();
        assert!(auto_title_on(&db));
    }
}
