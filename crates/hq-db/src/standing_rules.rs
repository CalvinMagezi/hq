//! Standing rules HQ suggests from the owner's own typed words, and what became of each.
//!
//! This is only the store. Finding a rule in a message, telling two wordings apart and counting a
//! repeat are `rules.rs` in the memory crate; writing a kept rule into the pinned note is the Memory card. A
//! rule is the owner's sentence, so it is adoption data: it stays on the device
//! (`docs/security/ADOPTION_DATA.md`).

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::adoption::DAY_SECS;

/// Where a rule stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Seen once, not stated as lasting. Never shown.
    Candidate,
    /// Waiting for the owner's Keep. HQ does not use it.
    Suggested,
    /// The owner pressed Keep: it is in the pinned note.
    Kept,
    /// The owner said no. It is not suggested again.
    Dropped,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Candidate => "candidate",
            Status::Suggested => "suggested",
            Status::Kept => "kept",
            Status::Dropped => "dropped",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "candidate" => Status::Candidate,
            "suggested" => Status::Suggested,
            "kept" => Status::Kept,
            "dropped" => Status::Dropped,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub id: String,
    pub text: String,
    pub key: String,
    pub negated: bool,
    pub status: Status,
    pub stated: bool,
    pub first_seen: i64,
    pub last_seen: i64,
    pub days_seen: i64,
    pub last_day: i64,
    pub suggested_at: Option<i64>,
    pub decided_at: Option<i64>,
    pub kept_at: Option<i64>,
    pub repeats: i64,
    pub last_repeat_at: Option<i64>,
}

const COLS: &str = "id, text, key, negated, status, stated, first_seen, last_seen, days_seen, \
                    last_day, suggested_at, decided_at, kept_at, repeats, last_repeat_at";

fn read(r: &Row<'_>) -> rusqlite::Result<Rule> {
    Ok(Rule {
        id: r.get(0)?,
        text: r.get(1)?,
        key: r.get(2)?,
        negated: r.get::<_, i64>(3)? != 0,
        status: Status::parse(&r.get::<_, String>(4)?).unwrap_or(Status::Candidate),
        stated: r.get::<_, i64>(5)? != 0,
        first_seen: r.get(6)?,
        last_seen: r.get(7)?,
        days_seen: r.get(8)?,
        last_day: r.get(9)?,
        suggested_at: r.get(10)?,
        decided_at: r.get(11)?,
        kept_at: r.get(12)?,
        repeats: r.get(13)?,
        last_repeat_at: r.get(14)?,
    })
}

/// Every rule, kept ones first, then suggestions, then the rest, newest sighting first.
pub fn all(conn: &Connection) -> Result<Vec<Rule>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM standing_rules ORDER BY CASE status
            WHEN 'kept' THEN 0 WHEN 'suggested' THEN 1 WHEN 'candidate' THEN 2 ELSE 3 END,
            last_seen DESC, id"
    ))?;
    let rows = stmt.query_map([], read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<Rule>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM standing_rules WHERE id = ?1"),
            params![id],
            read,
        )
        .optional()?)
}

/// How many rules wait for the owner's Keep.
pub fn waiting(conn: &Connection) -> Result<usize> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM standing_rules WHERE status = 'suggested'",
        [],
        |r| r.get(0),
    )?;
    Ok(n.max(0) as usize)
}

/// A rule seen for the first time. It is suggested at once when it was stated as lasting, and
/// stays a candidate otherwise. Returns the stored rule.
pub fn insert(
    conn: &Connection,
    text: &str,
    key: &str,
    negated: bool,
    stated: bool,
    now: i64,
) -> Result<Rule> {
    let id = uuid::Uuid::new_v4().to_string();
    let status = if stated {
        Status::Suggested
    } else {
        Status::Candidate
    };
    conn.execute(
        "INSERT INTO standing_rules
           (id, text, key, negated, status, stated, first_seen, last_seen, days_seen, last_day,
            suggested_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, 1, ?8, ?9)",
        params![
            id,
            text,
            key,
            negated,
            status.as_str(),
            stated,
            now,
            now.div_euclid(DAY_SECS),
            stated.then_some(now),
        ],
    )?;
    get(conn, &id)?.ok_or_else(|| anyhow::anyhow!("standing rule vanished after insert"))
}

/// The owner said the same thing again. A new UTC day adds to the days seen, and a candidate
/// that has now come up on a second day becomes a suggestion. Returns the rule as it is now.
pub fn saw_again(conn: &Connection, id: &str, stated: bool, now: i64) -> Result<Option<Rule>> {
    let Some(rule) = get(conn, id)? else {
        return Ok(None);
    };
    let day = now.div_euclid(DAY_SECS);
    let days = rule.days_seen + i64::from(day != rule.last_day);
    let promote = rule.status == Status::Candidate && (stated || days >= 2);
    conn.execute(
        "UPDATE standing_rules
            SET last_seen = ?2, days_seen = ?3, last_day = ?4, stated = stated OR ?5,
                status = CASE WHEN ?6 THEN 'suggested' ELSE status END,
                suggested_at = CASE WHEN ?6 THEN ?2 ELSE suggested_at END
          WHERE id = ?1",
        params![id, now, days, day, stated, promote],
    )?;
    get(conn, id)
}

/// The owner's choice. Keeping stamps `kept_at` and starts the repeat count from zero; going back
/// to a suggestion or dropping clears it. Returns false when there is no such rule.
pub fn set_status(conn: &Connection, id: &str, status: Status, now: i64) -> Result<bool> {
    let kept = status == Status::Kept;
    let n = conn.execute(
        "UPDATE standing_rules
            SET status = ?2, decided_at = ?3,
                kept_at = CASE WHEN ?4 THEN ?3 ELSE NULL END,
                repeats = 0, last_repeat_at = NULL,
                suggested_at = COALESCE(suggested_at, ?3)
          WHERE id = ?1",
        params![id, status.as_str(), now, kept],
    )?;
    Ok(n > 0)
}

/// The owner said a kept rule again, or corrected HQ in its words.
pub fn add_repeat(conn: &Connection, id: &str, now: i64) -> Result<()> {
    conn.execute(
        "UPDATE standing_rules SET repeats = repeats + 1, last_repeat_at = ?2
          WHERE id = ?1 AND status = 'kept'",
        params![id, now],
    )?;
    Ok(())
}

/// Candidates nobody repeated within this many days are forgotten, so the table stays small and
/// an old half-seen sentence does not turn into a suggestion months later.
pub const CANDIDATE_DAYS: i64 = 30;
/// Suggestions the owner never answered are forgotten after this many days.
pub const SUGGESTION_DAYS: i64 = 60;

/// Removes candidates and unanswered suggestions that went stale. Kept and dropped rules stay.
pub fn prune(conn: &Connection, now: i64) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM standing_rules
          WHERE (status = 'candidate' AND last_seen < ?1)
             OR (status = 'suggested' AND last_seen < ?2)",
        params![
            now - CANDIDATE_DAYS * DAY_SECS,
            now - SUGGESTION_DAYS * DAY_SECS
        ],
    )?)
}

/// A kept rule is judged only after this many days, so there is time for a repeat to show.
const JUDGE_AFTER_DAYS: i64 = 7;
/// Rules named in the digest.
const MAX_DIGEST_RULES: usize = 4;

fn ago(secs: i64) -> String {
    let days = (secs / DAY_SECS).max(0);
    if days >= 14 {
        format!("{} weeks ago", days / 7)
    } else {
        format!("{days} days ago")
    }
}

/// Lines for the weekly digest: how many rules are kept and waiting, and for each rule kept at
/// least a week ago whether it was said or corrected again since. Empty when there is nothing to
/// say. Counts from this device's own records; nothing is sent anywhere.
pub fn digest_lines(conn: &Connection, now: i64) -> Result<Vec<String>> {
    let rules = all(conn)?;
    let kept: Vec<&Rule> = rules.iter().filter(|r| r.status == Status::Kept).collect();
    let waiting = rules
        .iter()
        .filter(|r| r.status == Status::Suggested)
        .count();
    if kept.is_empty() && waiting == 0 {
        return Ok(Vec::new());
    }
    let mut parts = Vec::new();
    if !kept.is_empty() {
        parts.push(format!("{} kept", kept.len()));
    }
    if waiting > 0 {
        parts.push(format!(
            "{waiting} waiting for your yes (say \"show my rules\")"
        ));
    }
    let mut lines = vec![format!("Standing rules: {}.", parts.join(", "))];
    let mut judged: Vec<&Rule> = kept
        .into_iter()
        .filter(|r| {
            r.kept_at
                .is_some_and(|at| now - at >= JUDGE_AFTER_DAYS * DAY_SECS)
        })
        .collect();
    judged.sort_by(|a, b| b.repeats.cmp(&a.repeats).then(a.kept_at.cmp(&b.kept_at)));
    for rule in judged.into_iter().take(MAX_DIGEST_RULES) {
        let age = ago(now - rule.kept_at.unwrap_or(now));
        let verdict = match rule.repeats {
            0 => "not said or corrected again since.".to_string(),
            1 => "corrected again once since.".to_string(),
            n => format!("corrected again {n} times since, so the wording may be off."),
        };
        lines.push(format!("Rule \"{}\" (kept {age}): {verdict}", rule.text));
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::migrations::run(&c).unwrap();
        c
    }

    #[test]
    fn a_stated_rule_is_suggested_at_once_and_a_plain_one_waits_for_a_second_day() {
        let c = conn();
        let stated = insert(&c, "Always use UGX.", "ugx use", false, true, NOW).unwrap();
        assert_eq!(stated.status, Status::Suggested);
        assert_eq!(stated.suggested_at, Some(NOW));
        let plain = insert(&c, "Avoid bullets.", "avoid bullets", true, false, NOW).unwrap();
        assert_eq!(plain.status, Status::Candidate);
        let same_day = saw_again(&c, &plain.id, false, NOW + 60).unwrap().unwrap();
        assert_eq!(same_day.status, Status::Candidate, "one day counts once");
        assert_eq!(same_day.days_seen, 1);
        let next_day = saw_again(&c, &plain.id, false, NOW + DAY_SECS + 5)
            .unwrap()
            .unwrap();
        assert_eq!(next_day.status, Status::Suggested);
        assert_eq!(next_day.days_seen, 2);
        assert_eq!(waiting(&c).unwrap(), 2);
    }

    #[test]
    fn saying_a_candidate_as_lasting_the_second_time_suggests_it() {
        let c = conn();
        let r = insert(&c, "Avoid bullets.", "avoid bullets", true, false, NOW).unwrap();
        let r = saw_again(&c, &r.id, true, NOW + 5).unwrap().unwrap();
        assert_eq!(r.status, Status::Suggested);
        assert!(r.stated);
    }

    #[test]
    fn keeping_starts_the_repeat_count_and_only_a_kept_rule_counts_repeats() {
        let c = conn();
        let r = insert(&c, "Always use UGX.", "ugx use", false, true, NOW).unwrap();
        add_repeat(&c, &r.id, NOW + 1).unwrap();
        assert_eq!(get(&c, &r.id).unwrap().unwrap().repeats, 0, "not kept yet");
        assert!(set_status(&c, &r.id, Status::Kept, NOW + 10).unwrap());
        add_repeat(&c, &r.id, NOW + 20).unwrap();
        add_repeat(&c, &r.id, NOW + 30).unwrap();
        let kept = get(&c, &r.id).unwrap().unwrap();
        assert_eq!((kept.repeats, kept.kept_at), (2, Some(NOW + 10)));
        assert_eq!(kept.last_repeat_at, Some(NOW + 30));
        set_status(&c, &r.id, Status::Suggested, NOW + 40).unwrap();
        let back = get(&c, &r.id).unwrap().unwrap();
        assert_eq!((back.repeats, back.kept_at), (0, None));
        assert!(!set_status(&c, "nope", Status::Kept, NOW).unwrap());
    }

    #[test]
    fn stale_candidates_and_unanswered_suggestions_go_but_decisions_stay() {
        let c = conn();
        let old = NOW - 100 * DAY_SECS;
        insert(&c, "Avoid bullets.", "avoid bullets", true, false, old).unwrap();
        insert(&c, "Always use UGX.", "ugx use", false, true, old).unwrap();
        let kept = insert(&c, "Keep it short.", "keep short", false, true, old).unwrap();
        set_status(&c, &kept.id, Status::Kept, old).unwrap();
        let dropped = insert(&c, "Never swear.", "never swear", true, true, old).unwrap();
        set_status(&c, &dropped.id, Status::Dropped, old).unwrap();
        assert_eq!(prune(&c, NOW).unwrap(), 2);
        let left: Vec<_> = all(&c).unwrap().into_iter().map(|r| r.status).collect();
        assert_eq!(left, vec![Status::Kept, Status::Dropped]);
    }
}
