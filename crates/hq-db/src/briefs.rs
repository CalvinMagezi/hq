//! Storage for the daily briefs (`sql/224_briefs.sql`, design in
//! `docs/architecture/daily-briefs-2026-12-18.md`).
//!
//! One row per slot per owner-local day: the brief that was built, or the rule that held it. The
//! pure decisions live in `hq_core::briefs`; this module only reads and writes the rows they need.
//! Device only: a payload carries task titles.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};
use hq_core::briefs::{Brief, LastShown, Rule, Slot};
use rusqlite::{OptionalExtension, Row as SqlRow, params};

use crate::Database;

pub const NEW: &str = "new";
pub const ACKED: &str = "acked";
pub const SNOOZED: &str = "snoozed";
pub const SKIPPED: &str = "skipped";
pub const EXPIRED: &str = "expired";
pub const HELD: &str = "held";

/// A stored row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub id: String,
    pub day: String,
    pub slot: Slot,
    pub built_at: i64,
    pub state: String,
    pub held_rule: Option<Rule>,
    pub brief: Option<Brief>,
    pub notice: bool,
    pub item_id: Option<String>,
    pub snooze_until: Option<i64>,
    pub acted_at: Option<i64>,
}

const COLS: &str = "id, day, slot, built_at, state, held_rule, payload, notice, item_id, \
                    snooze_until, acted_at";

fn read(r: &SqlRow) -> rusqlite::Result<Stored> {
    let slot: String = r.get(2)?;
    let held: Option<String> = r.get(5)?;
    let payload: String = r.get(6)?;
    Ok(Stored {
        id: r.get(0)?,
        day: r.get(1)?,
        slot: Slot::parse(&slot).unwrap_or(Slot::Morning),
        built_at: r.get(3)?,
        state: r.get(4)?,
        held_rule: held.as_deref().and_then(Rule::parse),
        brief: serde_json::from_str(&payload).ok(),
        notice: r.get::<_, i64>(7)? != 0,
        item_id: r.get(8)?,
        snooze_until: r.get(9)?,
        acted_at: r.get(10)?,
    })
}

/// Stores a built brief. A second brief for the same day and slot is refused, so a restart or a
/// second process never makes two. Returns the new row's id, or `None` when one already exists.
pub fn insert_built(
    db: &Database,
    brief: &Brief,
    item_id: Option<&str>,
    now: i64,
) -> Result<Option<String>> {
    let payload = serde_json::to_string(brief)?;
    if payload.len() > hq_core::briefs::MAX_PAYLOAD_BYTES {
        bail!("a brief payload is {} bytes, over the limit", payload.len());
    }
    let id = format!("brf_{}", uuid::Uuid::new_v4().simple());
    let made = db.with_conn(|c| {
        Ok(c.execute(
            "INSERT OR IGNORE INTO briefs (id, day, slot, built_at, state, signature, payload, \
             notice, item_id) VALUES (?1, ?2, ?3, ?4, 'new', ?5, ?6, ?7, ?8)",
            params![
                id,
                brief.day,
                brief.slot.as_str(),
                now,
                brief.signature,
                payload,
                brief.notice,
                item_id
            ],
        )?)
    })?;
    Ok((made == 1).then_some(id))
}

/// Records that a slot was held back, and why. Once per day and slot.
pub fn insert_held(db: &Database, day: &str, slot: Slot, rule: Rule, now: i64) -> Result<bool> {
    let id = format!("brf_{}", uuid::Uuid::new_v4().simple());
    let made = db.with_conn(|c| {
        Ok(c.execute(
            "INSERT OR IGNORE INTO briefs (id, day, slot, built_at, state, held_rule) \
             VALUES (?1, ?2, ?3, ?4, 'held', ?5)",
            params![id, day, slot.as_str(), now, rule.as_str()],
        )?)
    })?;
    Ok(made == 1)
}

/// Whether the slot already has a row today, built or held.
pub fn handled(db: &Database, day: &str, slot: Slot) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM briefs WHERE day = ?1 AND slot = ?2)",
            params![day, slot.as_str()],
            |r| r.get(0),
        )?)
    })
}

/// Briefs shown (built, not held) on `day`, and how many raised a notice.
pub fn shown_and_notices(db: &Database, day: &str) -> Result<(usize, usize)> {
    db.with_conn(|c| {
        let (shown, notices): (i64, i64) = c.query_row(
            "SELECT COUNT(*), COALESCE(SUM(notice), 0) FROM briefs WHERE day = ?1 AND state <> 'held'",
            params![day],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((shown as usize, notices as usize))
    })
}

/// Whether the owner skipped the rest of `day`.
pub fn skipped_today(db: &Database, day: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM briefs WHERE day = ?1 AND state = 'skipped')",
            params![day],
            |r| r.get(0),
        )?)
    })
}

/// The newest brief shown, for telling the next one what is new.
pub fn last_shown(db: &Database, today: &str, now: i64) -> Result<Option<LastShown>> {
    let row = db.with_conn(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT {COLS} FROM briefs WHERE state <> 'held' ORDER BY built_at DESC LIMIT 1"
            ),
            [],
            read,
        )
        .optional()?)
    })?;
    Ok(row.and_then(|s| {
        let brief = s.brief?;
        Some(LastShown {
            signature: brief.signature.clone(),
            keys: brief.keys(),
            age_hours: ((now - s.built_at) / 3600).max(0),
            same_day: s.day == today,
            answered: s.acted_at.is_some(),
        })
    }))
}

/// When the newest brief of `day` was shown, if one was.
pub fn shown_at(db: &Database, day: &str) -> Result<Option<i64>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT MAX(built_at) FROM briefs WHERE day = ?1 AND state <> 'held'",
            params![day],
            |r| r.get(0),
        )?)
    })
}

/// Row keys of every brief shown since the last one the owner opened or answered, newest first
/// until that one. A brief from today counts: a midday card should carry what the morning card
/// asked and nobody read. Empty when the newest brief was handled.
pub fn unopened_keys(db: &Database) -> Result<BTreeSet<String>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT payload, acted_at FROM briefs WHERE state <> 'held' \
             ORDER BY built_at DESC LIMIT 12",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut keys = BTreeSet::new();
        for (payload, acted) in rows {
            if acted.is_some() {
                break;
            }
            if let Ok(brief) = serde_json::from_str::<Brief>(&payload) {
                keys.extend(brief.keys());
            }
        }
        Ok(keys)
    })
}

/// Shown briefs from earlier days, newest first, that were never opened or answered, counted until
/// the first one that was. A brief from today is still in play and is not counted. Also the days
/// since the newest shown brief.
pub fn unanswered_streak(db: &Database, today: &str, now: i64) -> Result<(usize, Option<i64>)> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT day, built_at, acted_at FROM briefs WHERE state <> 'held' AND day < ?1 \
             ORDER BY built_at DESC LIMIT 12",
        )?;
        let rows = stmt
            .query_map(params![today], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let streak = rows.iter().take_while(|r| r.2.is_none()).count();
        let days = rows.first().map(|r| (now - r.1).max(0) / 86_400);
        Ok((streak, days))
    })
}

/// The brief the apps show now: the newest of today that is new or whose snooze has run out.
pub fn current(db: &Database, today: &str, now: i64) -> Result<Option<Stored>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT {COLS} FROM briefs WHERE day = ?1 AND (state = 'new' \
                 OR (state = 'snoozed' AND snooze_until <= ?2)) \
                 ORDER BY built_at DESC LIMIT 1"
            ),
            params![today, now],
            read,
        )
        .optional()?)
    })
}

/// Today's morning brief, whatever the owner did with it.
pub fn morning_of(db: &Database, today: &str) -> Result<Option<Stored>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT {COLS} FROM briefs WHERE day = ?1 AND slot = 'morning' AND state <> 'held'"
            ),
            params![today],
            read,
        )
        .optional()?)
    })
}

pub fn get(db: &Database, id: &str) -> Result<Option<Stored>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLS} FROM briefs WHERE id = ?1"),
            params![id],
            read,
        )
        .optional()?)
    })
}

/// The brief an inbox item points at.
pub fn by_item(db: &Database, item_id: &str) -> Result<Option<Stored>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLS} FROM briefs WHERE item_id = ?1"),
            params![item_id],
            read,
        )
        .optional()?)
    })
}

/// Moves a brief to `state` and remembers where it was, so [`undo`] can put it back. Only a
/// built brief changes. `snooze_until` is for `snoozed`.
pub fn act(
    db: &Database,
    id: &str,
    state: &str,
    snooze_until: Option<i64>,
    now: i64,
) -> Result<bool> {
    if !matches!(state, ACKED | SNOOZED | SKIPPED) {
        bail!("'{state}' is not something the owner can do to a brief");
    }
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE briefs SET prev_state = state, prev_snooze_until = snooze_until, \
             state = ?2, snooze_until = ?3, acted_at = COALESCE(acted_at, ?4) \
             WHERE id = ?1 AND state IN ('new', 'acked', 'snoozed', 'skipped')",
            params![id, state, snooze_until, now],
        )? == 1)
    })
}

/// Puts a brief back as it was before its last action. Once: the second call finds nothing.
pub fn undo(db: &Database, id: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE briefs SET state = prev_state, snooze_until = prev_snooze_until, \
             prev_state = NULL, prev_snooze_until = NULL, \
             acted_at = CASE WHEN prev_state = 'new' THEN NULL ELSE acted_at END \
             WHERE id = ?1 AND prev_state IS NOT NULL",
            params![id],
        )? == 1)
    })
}

/// Ends the briefs of earlier days that are still open, so a card never outlives its day.
/// Returns the item ids to expire in the inbox.
pub fn expire_before(db: &Database, today: &str) -> Result<Vec<String>> {
    db.with_conn(|c| {
        let items: Vec<String> = c
            .prepare(
                "SELECT item_id FROM briefs WHERE day < ?1 AND state IN ('new', 'snoozed') \
                 AND item_id IS NOT NULL",
            )?
            .query_map(params![today], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        c.execute(
            "UPDATE briefs SET state = 'expired' WHERE day < ?1 AND state IN ('new', 'snoozed')",
            params![today],
        )?;
        Ok(items)
    })
}

/// Rows older than `before` (unix seconds) are removed.
pub fn prune(db: &Database, before: i64) -> Result<usize> {
    db.with_conn(|c| Ok(c.execute("DELETE FROM briefs WHERE built_at < ?1", params![before])?))
}

// ---- tomorrow morning ----

/// Puts a task on tomorrow morning's brief.
pub fn carry_add(db: &Database, task_id: &str, day: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT OR REPLACE INTO brief_carry (task_id, day) VALUES (?1, ?2)",
            params![task_id, day],
        )?;
        Ok(())
    })
}

/// Tasks carried from before `today`, and removes carries older than two days.
pub fn carry_for(db: &Database, today: &str) -> Result<Vec<String>> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM brief_carry WHERE day < date(?1, '-2 days')",
            params![today],
        )?;
        let ids = c
            .prepare("SELECT task_id FROM brief_carry WHERE day < ?1 ORDER BY day, task_id")?
            .query_map(params![today], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    })
}

/// Tasks put on tomorrow's brief on `today`. One put off on an earlier day is due on today's card,
/// so it is not here.
pub fn carried_past(db: &Database, today: &str) -> Result<BTreeSet<String>> {
    db.with_conn(|c| {
        let ids = c
            .prepare("SELECT task_id FROM brief_carry WHERE day >= ?1")?
            .query_map(params![today], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    })
}

pub fn carry_remove(db: &Database, task_id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM brief_carry WHERE task_id = ?1",
            params![task_id],
        )?;
        Ok(())
    })
}

/// How long a crossed-off suggestion stays away.
pub const DISMISS_DAYS: i64 = 3;

pub fn dismiss_suggestion(db: &Database, task_id: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT OR REPLACE INTO brief_dismissed (task_id, until) VALUES (?1, ?2)",
            params![task_id, now + DISMISS_DAYS * 86_400],
        )?;
        Ok(())
    })
}

pub fn undismiss_suggestion(db: &Database, task_id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM brief_dismissed WHERE task_id = ?1",
            params![task_id],
        )?;
        Ok(())
    })
}

/// Tasks currently crossed off. Expired rows are removed on the way.
pub fn dismissed(db: &Database, now: i64) -> Result<BTreeSet<String>> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM brief_dismissed WHERE until <= ?1",
            params![now],
        )?;
        let ids = c
            .prepare("SELECT task_id FROM brief_dismissed")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    })
}

// ---- what `hq usage` shows ----

/// Counts over the briefs since `since` (unix seconds).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub shown: usize,
    /// Of those, the ones the owner opened or answered.
    pub acted: usize,
    /// Held briefs by rule name.
    pub held: BTreeMap<String, usize>,
    /// Average stored payload size in bytes.
    pub avg_bytes: usize,
}

pub fn counts(db: &Database, since: i64) -> Result<Counts> {
    db.with_conn(|c| {
        let (shown, acted, bytes): (i64, i64, i64) = c.query_row(
            "SELECT COUNT(*), COALESCE(SUM(acted_at IS NOT NULL), 0), \
             COALESCE(SUM(LENGTH(payload)), 0) FROM briefs \
             WHERE state <> 'held' AND built_at >= ?1",
            params![since],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let held = c
            .prepare(
                "SELECT held_rule, COUNT(*) FROM briefs WHERE state = 'held' AND built_at >= ?1 \
                 AND held_rule IS NOT NULL GROUP BY held_rule",
            )?
            .query_map(params![since], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Counts {
            shown: shown as usize,
            acted: acted as usize,
            held,
            avg_bytes: if shown > 0 {
                (bytes / shown) as usize
            } else {
                0
            },
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::briefs::{Group, Row, Section};

    fn brief(day: &str, slot: Slot, key: &str) -> Brief {
        let mut b = Brief {
            slot,
            day: day.into(),
            headline: "1 needs you".into(),
            groups: vec![Group {
                section: Section::NeedsYou,
                rows: vec![Row {
                    key: key.into(),
                    text: "t".into(),
                    open: None,
                    start: None,
                    act: None,
                }],
                more: 0,
            }],
            actionable: true,
            suggestions: 0,
            notice: true,
            notice_line: None,
            signature: String::new(),
        };
        b.signature = hq_core::briefs::signature(&b.keys());
        b
    }

    #[test]
    fn a_slot_is_made_once_a_day_even_if_two_passes_race() {
        let db = Database::open_memory().unwrap();
        let b = brief("2030-01-02", Slot::Morning, "a");
        assert!(insert_built(&db, &b, Some("val_1"), 100).unwrap().is_some());
        assert!(insert_built(&db, &b, Some("val_2"), 101).unwrap().is_none());
        assert!(!insert_held(&db, "2030-01-02", Slot::Morning, Rule::Empty, 102).unwrap());
        assert!(handled(&db, "2030-01-02", Slot::Morning).unwrap());
        assert!(!handled(&db, "2030-01-02", Slot::Midday).unwrap());
        assert!(insert_held(&db, "2030-01-02", Slot::Midday, Rule::NothingNew, 103).unwrap());
        // A held slot is handled but is not a shown brief.
        assert_eq!(shown_and_notices(&db, "2030-01-02").unwrap(), (1, 1));
    }

    #[test]
    fn unopened_keys_run_back_to_the_last_brief_the_owner_handled() {
        let db = Database::open_memory().unwrap();
        assert!(unopened_keys(&db).unwrap().is_empty());
        let old = insert_built(&db, &brief("2030-01-01", Slot::Morning, "old"), None, 100)
            .unwrap()
            .unwrap();
        insert_built(&db, &brief("2030-01-01", Slot::Evening, "mid"), None, 200).unwrap();
        insert_built(&db, &brief("2030-01-02", Slot::Morning, "new"), None, 300).unwrap();
        // A held slot says nothing.
        insert_held(&db, "2030-01-02", Slot::Midday, Rule::NothingNew, 310).unwrap();
        // Nothing was ever opened: all three count.
        let all = unopened_keys(&db).unwrap();
        assert_eq!(
            all.iter().cloned().collect::<Vec<_>>(),
            vec!["mid".to_string(), "new".to_string(), "old".to_string()]
        );
        // Handling the oldest still leaves the two after it unopened, and cuts the count there.
        assert!(act(&db, &old, ACKED, None, 400).unwrap());
        let some = unopened_keys(&db).unwrap();
        assert_eq!(
            some.iter().cloned().collect::<Vec<_>>(),
            vec!["mid".to_string(), "new".to_string()]
        );
        // Handling the newest leaves nothing carried.
        let newest = current(&db, "2030-01-02", 500).unwrap().unwrap();
        assert!(act(&db, &newest.id, ACKED, None, 501).unwrap());
        assert!(unopened_keys(&db).unwrap().is_empty());
    }

    #[test]
    fn the_payload_round_trips_and_an_oversized_one_is_refused() {
        let db = Database::open_memory().unwrap();
        let b = brief("2030-01-02", Slot::Morning, "a");
        let id = insert_built(&db, &b, None, 100).unwrap().unwrap();
        let back = get(&db, &id).unwrap().unwrap();
        assert_eq!(back.brief.as_ref(), Some(&b));
        assert_eq!(back.state, NEW);
        let mut big = brief("2030-01-02", Slot::Midday, "a");
        big.headline = "x".repeat(hq_core::briefs::MAX_PAYLOAD_BYTES);
        assert!(insert_built(&db, &big, None, 100).is_err());
    }

    #[test]
    fn the_owner_can_act_on_a_brief_and_take_it_back_once() {
        let db = Database::open_memory().unwrap();
        let id = insert_built(&db, &brief("2030-01-02", Slot::Morning, "a"), None, 100)
            .unwrap()
            .unwrap();
        assert!(act(&db, &id, ACKED, None, 200).unwrap());
        let s = get(&db, &id).unwrap().unwrap();
        assert_eq!((s.state.as_str(), s.acted_at), (ACKED, Some(200)));
        assert!(undo(&db, &id).unwrap());
        let s = get(&db, &id).unwrap().unwrap();
        assert_eq!(
            (s.state.as_str(), s.acted_at),
            (NEW, None),
            "undo makes it unread again"
        );
        assert!(!undo(&db, &id).unwrap(), "a second undo finds nothing");
        assert!(act(&db, &id, "expired", None, 1).is_err());
        assert!(!act(&db, "nope", ACKED, None, 1).unwrap());
    }

    #[test]
    fn a_snoozed_brief_comes_back_when_its_time_does_and_skip_blocks_the_day() {
        let db = Database::open_memory().unwrap();
        let id = insert_built(&db, &brief("2030-01-02", Slot::Morning, "a"), None, 100)
            .unwrap()
            .unwrap();
        assert_eq!(current(&db, "2030-01-02", 150).unwrap().unwrap().id, id);
        act(&db, &id, SNOOZED, Some(500), 160).unwrap();
        assert!(current(&db, "2030-01-02", 400).unwrap().is_none());
        assert_eq!(current(&db, "2030-01-02", 500).unwrap().unwrap().id, id);
        assert!(
            current(&db, "2030-01-03", 500).unwrap().is_none(),
            "never from another day"
        );
        assert!(!skipped_today(&db, "2030-01-02").unwrap());
        act(&db, &id, SKIPPED, None, 170).unwrap();
        assert!(skipped_today(&db, "2030-01-02").unwrap());
        assert!(undo(&db, &id).unwrap());
        assert!(!skipped_today(&db, "2030-01-02").unwrap());
    }

    #[test]
    fn last_shown_carries_keys_age_and_whether_it_was_answered() {
        let db = Database::open_memory().unwrap();
        assert!(last_shown(&db, "2030-01-02", 0).unwrap().is_none());
        let id = insert_built(&db, &brief("2030-01-02", Slot::Morning, "a"), None, 1000)
            .unwrap()
            .unwrap();
        insert_held(&db, "2030-01-02", Slot::Midday, Rule::Empty, 2000).unwrap();
        let l = last_shown(&db, "2030-01-02", 1000 + 7200).unwrap().unwrap();
        assert!(l.keys.contains("a") && l.same_day && !l.answered);
        assert_eq!(l.age_hours, 2);
        act(&db, &id, ACKED, None, 1100).unwrap();
        assert!(
            last_shown(&db, "2030-01-03", 90_000)
                .unwrap()
                .is_some_and(|l| l.answered && !l.same_day)
        );
    }

    #[test]
    fn the_streak_counts_earlier_days_never_acted_on_and_stops_at_the_first_that_was() {
        let db = Database::open_memory().unwrap();
        let day = |n: i64| format!("2030-01-{:02}", n);
        for n in 1..=5 {
            insert_built(
                &db,
                &brief(&day(n), Slot::Morning, &format!("k{n}")),
                None,
                n * 86_400,
            )
            .unwrap();
        }
        // Today's own brief is in play and is not counted.
        let (streak, days) = unanswered_streak(&db, &day(5), 5 * 86_400 + 100).unwrap();
        assert_eq!((streak, days), (4, Some(1)));
        let two = get(&db, &current_id(&db, &day(2))).unwrap().unwrap();
        act(&db, &two.id, ACKED, None, 1).unwrap();
        let (streak, _) = unanswered_streak(&db, &day(5), 5 * 86_400 + 100).unwrap();
        assert_eq!(streak, 2, "day 4 and day 3, then day 2 was opened");
    }

    fn current_id(db: &Database, day: &str) -> String {
        db.with_conn(|c| {
            Ok(
                c.query_row("SELECT id FROM briefs WHERE day = ?1", params![day], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap()
    }

    #[test]
    fn yesterdays_open_briefs_expire_and_name_their_inbox_items() {
        let db = Database::open_memory().unwrap();
        insert_built(
            &db,
            &brief("2030-01-01", Slot::Morning, "a"),
            Some("val_a"),
            1,
        )
        .unwrap();
        insert_built(
            &db,
            &brief("2030-01-02", Slot::Morning, "b"),
            Some("val_b"),
            2,
        )
        .unwrap();
        assert_eq!(
            expire_before(&db, "2030-01-02").unwrap(),
            vec!["val_a".to_string()]
        );
        assert!(expire_before(&db, "2030-01-02").unwrap().is_empty());
        assert_eq!(
            current(&db, "2030-01-02", 10)
                .unwrap()
                .unwrap()
                .item_id
                .as_deref(),
            Some("val_b")
        );
    }

    #[test]
    fn carried_tasks_lead_tomorrow_and_a_crossed_off_suggestion_stays_away_three_days() {
        let db = Database::open_memory().unwrap();
        carry_add(&db, "INB-1", "2030-01-02").unwrap();
        assert!(
            carry_for(&db, "2030-01-02").unwrap().is_empty(),
            "not the same day"
        );
        assert_eq!(carry_for(&db, "2030-01-03").unwrap(), vec!["INB-1"]);
        assert!(carry_for(&db, "2030-01-05").unwrap().is_empty(), "too old");
        carry_add(&db, "INB-2", "2030-01-02").unwrap();
        carry_remove(&db, "INB-2").unwrap();
        assert!(
            carry_for(&db, "2030-01-03")
                .unwrap()
                .iter()
                .all(|t| t != "INB-2")
        );

        dismiss_suggestion(&db, "INB-9", 1000).unwrap();
        assert!(dismissed(&db, 1000 + 86_400).unwrap().contains("INB-9"));
        assert!(!dismissed(&db, 1000 + 3 * 86_400).unwrap().contains("INB-9"));
        dismiss_suggestion(&db, "INB-8", 1000).unwrap();
        undismiss_suggestion(&db, "INB-8").unwrap();
        assert!(!dismissed(&db, 1001).unwrap().contains("INB-8"));
    }

    #[test]
    fn counts_split_shown_acted_and_held_by_rule() {
        let db = Database::open_memory().unwrap();
        let a = insert_built(&db, &brief("2030-01-02", Slot::Morning, "a"), None, 1000)
            .unwrap()
            .unwrap();
        insert_built(&db, &brief("2030-01-02", Slot::Evening, "b"), None, 2000).unwrap();
        insert_held(&db, "2030-01-02", Slot::Midday, Rule::NothingNew, 1500).unwrap();
        insert_held(&db, "2030-01-03", Slot::Midday, Rule::NothingNew, 1600).unwrap();
        insert_held(&db, "2030-01-03", Slot::Morning, Rule::Empty, 1600).unwrap();
        act(&db, &a, ACKED, None, 1100).unwrap();
        let c = counts(&db, 0).unwrap();
        assert_eq!((c.shown, c.acted), (2, 1));
        assert_eq!(c.held.get("nothing_new"), Some(&2));
        assert_eq!(c.held.get("empty"), Some(&1));
        assert!(c.avg_bytes > 0);
        assert_eq!(counts(&db, 1800).unwrap().shown, 1);
        assert_eq!(prune(&db, 1800).unwrap(), 4);
    }
}
