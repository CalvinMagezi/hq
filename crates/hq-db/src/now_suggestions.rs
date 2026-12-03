//! What the person did with the "Now" suggestions (`hq_tools::capabilities::now`): shown, tapped,
//! dismissed, or ignored. It is kept in `offer_log` beside the offers, under the id
//! `now:<key>:<day>`, so there is one row per suggestion per day and no new table. Rows are
//! written with `resurfaced = 1`, which the offer pacing already leaves out, so a suggestion never
//! uses up the hourly cap of the offers under replies.
//!
//! Adoption data: it stays on the device and never reaches a model
//! (`docs/security/ADOPTION_DATA.md`). Only the key (a task id or a matter's message ref), the
//! kind and the times are kept, never a title or any words.
//!
//! The rules, all computed here from those rows:
//! - tapped: the same suggestion stays away for [`TAPPED_AWAY_SECS`], the person is on it;
//! - dismissed: it stays away for [`DISMISSED_AWAY_SECS`];
//! - ignored: shown on [`IGNORED_DAYS_TO_SILENCE`] different days in a week with no answer, it
//!   stays away until that week is over;
//! - a kind dismissed [`DISMISSALS_TO_BACK_OFF`] times in two weeks with nothing tapped stops
//!   coming up for the rest of that fortnight;
//! - an open matter marked done never comes back: it is kept as `now:<matter key>:done`, outside
//!   the two-week window and untouched by a Clear of the offer choices, and the open matters note
//!   skips it when it is rebuilt (`hq_agent::fold::open_matters`).

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use rusqlite::{Connection, params};

use crate::adoption::DAY_SECS;

/// How long a tapped suggestion stays away.
pub const TAPPED_AWAY_SECS: i64 = 2 * DAY_SECS;
/// How long a dismissed one stays away.
pub const DISMISSED_AWAY_SECS: i64 = 3 * DAY_SECS;
/// Days on which one suggestion may be shown with no answer before it is left alone.
pub const IGNORED_DAYS_TO_SILENCE: usize = 3;
const IGNORED_WINDOW_SECS: i64 = 7 * DAY_SECS;
/// Dismissals of one kind, with no tap, that stop the kind.
pub const DISMISSALS_TO_BACK_OFF: usize = 3;
const KIND_WINDOW_SECS: i64 = 14 * DAY_SECS;

const PREFIX: &str = "now:";
const DONE_DAY: &str = "done";

/// The identity of an open matter, which is the message that asked (`m:1a2b3c4d`) when the summary
/// gave one and its words otherwise.
pub fn matter_key(message_ref: Option<&str>, text: &str) -> String {
    match message_ref {
        Some(r) => format!("matter:{r}"),
        None => {
            let words = text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            format!("matter:{}", words.chars().take(60).collect::<String>())
        }
    }
}

/// How the person answered a suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NowAnswer {
    Tapped,
    Dismissed,
    /// An open matter is finished: it never comes back.
    Done,
}

impl NowAnswer {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "tapped" => Some(Self::Tapped),
            "dismissed" => Some(Self::Dismissed),
            "done" => Some(Self::Done),
            _ => None,
        }
    }

    fn column(self) -> &'static str {
        match self {
            Self::Tapped | Self::Done => "yes",
            Self::Dismissed => "not_now",
        }
    }
}

fn row_id(key: &str, day: &str) -> String {
    format!("{PREFIX}{key}:{day}")
}

/// Notes that the suggestion `key` of `kind` was shown on `day` (`YYYY-MM-DD`). Once a day at most.
pub fn record_shown(conn: &Connection, key: &str, kind: &str, day: &str, now: i64) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO offer_log (message_id, offer, shown_at, resurfaced)
         VALUES (?1, ?2, ?3, 1)",
        params![row_id(key, day), kind, now],
    )?;
    Ok(())
}

/// Records the answer to today's suggestion. The first answer of the day stands. A tap for one
/// never shown (an old screen) is kept too.
pub fn answer(
    conn: &Connection,
    key: &str,
    kind: &str,
    day: &str,
    answer: NowAnswer,
    now: i64,
) -> Result<()> {
    // A finished matter is one row for good, whatever the day.
    let day = if answer == NowAnswer::Done {
        DONE_DAY
    } else {
        day
    };
    record_shown(conn, key, kind, day, now)?;
    conn.execute(
        "UPDATE offer_log SET answer = ?2, answered_at = ?3
          WHERE message_id = ?1 AND answer IS NULL",
        params![row_id(key, day), answer.column(), now],
    )?;
    Ok(())
}

/// The keys of the open matters marked done. A Clear of the offer choices does not bring them back.
pub fn done_matters(conn: &Connection) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT message_id FROM offer_log WHERE message_id LIKE 'now:matter:%:done' AND answer = 'yes'",
    )?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut out = HashSet::new();
    for id in rows {
        if let Some((key, _)) = id?.strip_prefix(PREFIX).and_then(|r| r.rsplit_once(':')) {
            out.insert(key.to_string());
        }
    }
    Ok(out)
}

/// What to leave out right now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Blocked {
    /// Suggestion keys not to show.
    pub keys: HashSet<String>,
    /// Kinds not to show at all.
    pub kinds: HashSet<String>,
}

struct Row {
    key: String,
    kind: String,
    shown_at: i64,
    answer: Option<String>,
    answered_at: Option<i64>,
    /// The row that marks a matter done, not a day's answer.
    done: bool,
}

fn rows_since(conn: &Connection, since: i64) -> Result<Vec<Row>> {
    let mut stmt = conn.prepare(
        "SELECT message_id, offer, shown_at, answer, answered_at FROM offer_log
          WHERE message_id LIKE 'now:%' AND shown_at >= ?1 AND cleared_at IS NULL",
    )?;
    let rows = stmt.query_map(params![since], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<i64>>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, kind, shown_at, answer, answered_at) = row?;
        // `now:<key>:<yyyy-mm-dd>`: the key may hold colons itself, the day is the last part.
        let Some((key, day)) = id
            .strip_prefix(PREFIX)
            .and_then(|rest| rest.rsplit_once(':'))
            .map(|(key, day)| (key.to_string(), day.to_string()))
        else {
            continue;
        };
        out.push(Row {
            key,
            kind,
            shown_at,
            answer,
            answered_at,
            done: day == DONE_DAY,
        });
    }
    Ok(out)
}

/// The suggestions and kinds to leave out at `now`, from the person's past answers.
pub fn blocked(conn: &Connection, now: i64) -> Result<Blocked> {
    let rows = rows_since(conn, now - KIND_WINDOW_SECS)?;
    let mut out = Blocked {
        keys: done_matters(conn)?,
        ..Blocked::default()
    };
    let mut ignored_days: HashMap<&str, usize> = HashMap::new();
    let mut dismissals: HashMap<&str, usize> = HashMap::new();
    let mut taps: HashSet<&str> = HashSet::new();
    for r in rows.iter().filter(|r| !r.done) {
        match r.answer.as_deref() {
            Some("yes") => {
                taps.insert(r.kind.as_str());
                if now - r.answered_at.unwrap_or(r.shown_at) < TAPPED_AWAY_SECS {
                    out.keys.insert(r.key.clone());
                }
            }
            Some(_) => {
                *dismissals.entry(r.kind.as_str()).or_default() += 1;
                if now - r.answered_at.unwrap_or(r.shown_at) < DISMISSED_AWAY_SECS {
                    out.keys.insert(r.key.clone());
                }
            }
            None if now - r.shown_at < IGNORED_WINDOW_SECS => {
                *ignored_days.entry(r.key.as_str()).or_default() += 1;
            }
            None => {}
        }
    }
    for (key, days) in ignored_days {
        if days >= IGNORED_DAYS_TO_SILENCE {
            out.keys.insert(key.to_string());
        }
    }
    for (kind, n) in dismissals {
        if n >= DISMISSALS_TO_BACK_OFF && !taps.contains(kind) {
            out.kinds.insert(kind.to_string());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::migrations::run(&c).unwrap();
        c
    }

    const NOW: i64 = 100 * DAY_SECS;

    fn day(n: i64) -> String {
        format!("d{n:02}")
    }

    #[test]
    fn a_tap_keeps_that_suggestion_away_for_two_days_and_no_longer() {
        let c = conn();
        answer(
            &c,
            "due:t1",
            "now_due",
            "2026-12-03",
            NowAnswer::Tapped,
            NOW,
        )
        .unwrap();
        let b = blocked(&c, NOW + DAY_SECS).unwrap();
        assert!(b.keys.contains("due:t1"));
        let b = blocked(&c, NOW + TAPPED_AWAY_SECS + 1).unwrap();
        assert!(!b.keys.contains("due:t1"));
    }

    #[test]
    fn a_dismissal_keeps_it_away_for_three_days() {
        let c = conn();
        answer(
            &c,
            "matter:m:ab12",
            "now_matter",
            "2026-12-03",
            NowAnswer::Dismissed,
            NOW,
        )
        .unwrap();
        assert!(
            blocked(&c, NOW + 2 * DAY_SECS)
                .unwrap()
                .keys
                .contains("matter:m:ab12")
        );
        assert!(
            !blocked(&c, NOW + DISMISSED_AWAY_SECS + 1)
                .unwrap()
                .keys
                .contains("matter:m:ab12")
        );
    }

    #[test]
    fn showing_again_on_the_same_day_adds_nothing_and_the_first_answer_stands() {
        let c = conn();
        record_shown(&c, "due:t1", "now_due", "2026-12-03", NOW).unwrap();
        record_shown(&c, "due:t1", "now_due", "2026-12-03", NOW + 60).unwrap();
        answer(
            &c,
            "due:t1",
            "now_due",
            "2026-12-03",
            NowAnswer::Dismissed,
            NOW + 120,
        )
        .unwrap();
        answer(
            &c,
            "due:t1",
            "now_due",
            "2026-12-03",
            NowAnswer::Tapped,
            NOW + 180,
        )
        .unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM offer_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let a: String = c
            .query_row("SELECT answer FROM offer_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(a, "not_now");
    }

    #[test]
    fn shown_three_days_with_no_answer_is_left_alone_for_the_rest_of_the_week() {
        let c = conn();
        for n in 0..2 {
            record_shown(&c, "due:t1", "now_due", &day(n), NOW + n * DAY_SECS).unwrap();
        }
        assert!(blocked(&c, NOW + 2 * DAY_SECS).unwrap().keys.is_empty());
        record_shown(&c, "due:t1", "now_due", &day(2), NOW + 2 * DAY_SECS).unwrap();
        assert!(
            blocked(&c, NOW + 2 * DAY_SECS + 60)
                .unwrap()
                .keys
                .contains("due:t1")
        );
        assert!(blocked(&c, NOW + 8 * DAY_SECS).unwrap().keys.is_empty());
    }

    #[test]
    fn a_kind_dismissed_three_times_with_no_tap_stops_but_one_tap_keeps_it() {
        let c = conn();
        for n in 0..3 {
            answer(
                &c,
                &format!("k{n}"),
                "now_matter",
                &day(n),
                NowAnswer::Dismissed,
                NOW + n,
            )
            .unwrap();
        }
        assert!(blocked(&c, NOW + 10).unwrap().kinds.contains("now_matter"));
        answer(&c, "k9", "now_matter", &day(9), NowAnswer::Tapped, NOW + 20).unwrap();
        assert!(blocked(&c, NOW + 30).unwrap().kinds.is_empty());
        assert!(
            blocked(&c, NOW + KIND_WINDOW_SECS + DAY_SECS)
                .unwrap()
                .kinds
                .is_empty(),
            "old dismissals are forgotten"
        );
    }

    #[test]
    fn suggestions_do_not_count_toward_the_pacing_of_offers_under_replies() {
        let c = conn();
        record_shown(&c, "due:t1", "now_due", "2026-12-03", NOW).unwrap();
        assert_eq!(crate::offers::shown_since(&c, NOW - 10).unwrap(), 0);
        assert!(
            !crate::offers::last_shown(&c)
                .unwrap()
                .contains_key("now_due")
        );
    }

    #[test]
    fn a_matter_marked_done_never_comes_back_and_a_clear_does_not_revive_it() {
        let c = conn();
        let key = matter_key(Some("m:1a2b3c4d"), "call Sarah");
        assert_eq!(key, "matter:m:1a2b3c4d");
        answer(&c, &key, "now_matter", "2026-12-03", NowAnswer::Done, NOW).unwrap();
        // Done on another day is still the same one row.
        answer(
            &c,
            &key,
            "now_matter",
            "2026-12-09",
            NowAnswer::Done,
            NOW + 6 * DAY_SECS,
        )
        .unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM offer_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let far = NOW + 400 * DAY_SECS;
        assert!(blocked(&c, far).unwrap().keys.contains(&key));
        assert!(done_matters(&c).unwrap().contains(&key));
        crate::offers::clear(&c, far).unwrap();
        assert!(blocked(&c, far).unwrap().keys.contains(&key));
        // Marking a matter done says nothing about whether the kind is wanted.
        assert!(blocked(&c, far).unwrap().kinds.is_empty());
    }

    #[test]
    fn a_matter_with_no_ref_is_keyed_by_its_words() {
        assert_eq!(
            matter_key(None, "  Call  SARAH about the van "),
            "matter:call sarah about the van"
        );
        assert!(matter_key(None, &"x".repeat(200)).len() <= "matter:".len() + 60);
    }

    #[test]
    fn a_clear_forgets_the_answers() {
        let c = conn();
        answer(
            &c,
            "due:t1",
            "now_due",
            "2026-12-03",
            NowAnswer::Dismissed,
            NOW,
        )
        .unwrap();
        crate::offers::clear(&c, NOW + 1).unwrap();
        assert_eq!(blocked(&c, NOW + 2).unwrap(), Blocked::default());
    }
}
