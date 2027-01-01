//! How long a helper's screen has stayed the same, counted only while its computer can be seen.
//! Kept in memory: after a restart the count starts again.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{LazyLock, Mutex};

/// The supervisor looks every minute, so a helper not seen for this long is not being watched.
const SEEN_SECS: i64 = 600;
/// Most helpers kept; a longer map is dropped, which only starts their counts again.
const MAX_TRACKED: usize = 500;

#[derive(Clone, Copy)]
struct Look {
    screen: u64,
    since: i64,
    at: i64,
}

static LOOKS: LazyLock<Mutex<HashMap<String, Look>>> = LazyLock::new(Mutex::default);

/// Since when `screen` has been what it is now. `last_seen` is when the supervisor last reached
/// the helper, as the database writes it. The screen is compared as it is: a ticking timer is a
/// sign of life, so only a screen with nothing moving on it counts as quiet.
pub(super) fn since(session: &str, last_seen: Option<&str>, screen: &str, now: i64) -> Option<i64> {
    let seen = chrono::NaiveDateTime::parse_from_str(last_seen?, "%Y-%m-%d %H:%M:%S")
        .ok()?
        .and_utc()
        .timestamp();
    if now - seen > SEEN_SECS || screen.trim().is_empty() {
        return None;
    }
    let mut hash = DefaultHasher::new();
    screen.hash(&mut hash);
    let screen = hash.finish();
    let mut looks = LOOKS.lock().unwrap_or_else(|e| e.into_inner());
    if looks.len() >= MAX_TRACKED && !looks.contains_key(session) {
        looks.clear();
    }
    let since = match looks.get(session) {
        // A gap in watching says nothing about what happened during it.
        Some(look) if look.screen == screen && now - look.at <= SEEN_SECS => look.since,
        _ => now,
    };
    looks.insert(
        session.to_string(),
        Look {
            screen,
            since,
            at: now,
        },
    );
    Some(since)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEEN: &str = "2030-01-01 10:00:00";

    fn at(offset: i64) -> (String, i64) {
        let now = chrono::NaiveDateTime::parse_from_str(SEEN, "%Y-%m-%d %H:%M:%S")
            .unwrap()
            .and_utc()
            .timestamp()
            + offset;
        let text = chrono::DateTime::from_timestamp(now, 0)
            .unwrap()
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        (text, now)
    }

    fn look(session: &str, offset: i64, screen: &str) -> Option<i64> {
        let (seen, now) = at(offset);
        since(session, Some(&seen), screen, now)
    }

    #[test]
    fn a_still_screen_keeps_its_first_time_and_a_change_or_a_gap_starts_again() {
        let (_, start) = at(0);
        assert_eq!(look("q1", 0, "> waiting"), Some(start));
        assert_eq!(look("q1", 60, "> waiting"), Some(start));
        assert_eq!(look("q1", 120, "Working (2m)"), Some(start + 120));
        assert_eq!(look("q1", 4000, "Working (2m)"), Some(start + 4000));
    }

    #[test]
    fn a_helper_that_cannot_be_seen_is_not_called_quiet() {
        let (seen, now) = at(0);
        assert_eq!(since("q2", Some(&seen), "> waiting", now + 3600), None);
        assert_eq!(since("q2", None, "> waiting", now), None);
        assert_eq!(since("q2", Some(&seen), "  ", now), None);
    }
}
