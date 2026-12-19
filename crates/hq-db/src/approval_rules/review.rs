//! The week-one review of a rule made from a streak (`docs/security/APPROVAL_RULES.md`).
//!
//! A week after the owner made a rule, the daemon raises one inbox item asking whether to keep it
//! for good (Approve) or reset it (Reject). Reset removes the rule and the approvals that earned
//! it, so it is earned again. A rule nobody answers for a few more days stops covering and is
//! reset the same way: silence never makes a rule permanent. A kept rule has no end date and can
//! still be removed by the owner, by one No, or by Stop everything.
//!
//! The question carries a rule id in its dedup key and fixed words built from the store's own
//! columns (`hq_core::rule_words`); nothing a model wrote. Only the owner's answer path calls
//! [`keep_rule`] and [`reset_rule`] (`hq-tools/tests/approval_rules_stay_with_the_owner.rs`).

use anyhow::Result;
use hq_core::types::{ValueItem, ValueKind};
use rusqlite::{OptionalExtension, params};

use crate::Database;

/// The `source_task` of a review item.
pub const ITEM_SOURCE: &str = "approval-rule-review";
/// The dedup key of a review item is this and the rule's id.
pub const KEY_PREFIX: &str = "rule-review-";

/// The rule a review item is about, from its dedup key.
pub fn rule_of_key(dedup_key: &str) -> Option<i64> {
    dedup_key.strip_prefix(KEY_PREFIX)?.parse().ok()
}

/// The rule the review item `item_id` asks about, if it is one.
pub fn rule_of_item(db: &Database, item_id: &str) -> Result<Option<i64>> {
    db.with_conn(|c| rule_of_item_on_conn(c, item_id))
}

pub(crate) fn rule_of_item_on_conn(c: &rusqlite::Connection, item_id: &str) -> Result<Option<i64>> {
    let key: Option<String> = c
        .query_row(
            "SELECT dedup_key FROM value_items WHERE id = ?1 AND source_task = ?2",
            params![item_id, ITEM_SOURCE],
            |r| r.get(0),
        )
        .optional()?;
    Ok(key.as_deref().and_then(rule_of_key))
}

/// The owner kept rule `id`: from now on it has no end date. False when it is gone, lapsed or
/// already kept. Called only from the owner's answer route.
pub fn keep_rule(db: &Database, id: i64, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE approval_rules SET kept_at = ?2
             WHERE id = ?1 AND removed_at IS NULL AND kept_at IS NULL AND expires_at > ?2",
            params![id, now],
        )? > 0)
    })
}

/// The owner reset rule `id`: it is removed and the approvals that earned it are forgotten.
pub fn reset_rule(db: &Database, id: i64, now: i64, why: &str) -> Result<bool> {
    db.with_conn(|c| reset_rule_on(c, id, now, why))
}

pub(crate) fn reset_rule_on(
    c: &rusqlite::Connection,
    id: i64,
    now: i64,
    why: &str,
) -> Result<bool> {
    let key: Option<(String, String, String, String)> = c
        .query_row(
            "SELECT project, tool, shape, destination FROM approval_rules WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((project, tool, shape, destination)) = key else {
        return Ok(false);
    };
    let n = c.execute(
        "UPDATE approval_rules SET removed_at = ?2, removed_why = ?3
         WHERE id = ?1 AND removed_at IS NULL",
        params![id, now, why],
    )?;
    c.execute(
        "DELETE FROM approval_rule_progress
         WHERE project = ?1 AND tool = ?2 AND shape = ?3 AND destination = ?4",
        params![project, tool, shape, destination],
    )?;
    Ok(n > 0)
}

/// What one pass of the review did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pass {
    /// Questions raised.
    pub asked: usize,
    /// Rules that went unanswered past their grace and were reset.
    pub reset: usize,
}

/// One pass: asks about every rule whose week is up and has not been asked about, and resets the
/// ones nobody answered in time. Idempotent; the daemon runs it every hour.
pub fn run_pass(db: &Database, now: i64) -> Result<Pass> {
    let mut pass = Pass::default();
    let lapsed: Vec<i64> = db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT id FROM approval_rules
             WHERE removed_at IS NULL AND kept_at IS NULL AND review_at IS NOT NULL
               AND expires_at <= ?1",
        )?;
        let ids = stmt.query_map(params![now], |r| r.get(0))?;
        Ok(ids.collect::<rusqlite::Result<Vec<i64>>>()?)
    })?;
    for id in lapsed {
        if reset_rule(db, id, now, "review_lapsed")? {
            pass.reset += 1;
        }
    }
    type Due = (i64, String, String, String, i64);
    let due: Vec<Due> = db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT id, project, shape, destination, uses FROM approval_rules
             WHERE removed_at IS NULL AND kept_at IS NULL AND review_item IS NULL
               AND review_at IS NOT NULL AND review_at <= ?1 AND expires_at > ?1",
        )?;
        let rows = stmt.query_map(params![now], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<Due>>>()?)
    })?;
    for (id, project, shape, destination, uses) in due {
        let item = ValueItem::new(
            ITEM_SOURCE,
            ValueKind::ActionNeeded,
            hq_core::rule_words::review_title(&shape, &project, &destination),
            hq_core::rule_words::review_body(uses),
        )
        .owner_only(true)
        .with_dedup_key(format!("{KEY_PREFIX}{id}"));
        crate::value_items::emit(db, &item)?;
        db.with_conn(|c| {
            c.execute(
                "UPDATE approval_rules SET review_item = ?2 WHERE id = ?1",
                params![id, item.id],
            )?;
            Ok(())
        })?;
        pass.asked += 1;
    }
    Ok(pass)
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 24 * 60 * 60;

    fn made(db: &Database) -> (RuleKey, i64) {
        let k = RuleKey::new("laptop:/work/app", "host_run", "workspace", "git commit");
        for _ in 0..APPROVALS_FOR_OFFER {
            record_approval(db, &k, NOW).unwrap();
        }
        create(db, &k, NOW).unwrap();
        let id = list(db, NOW).unwrap()[0].id;
        (k, id)
    }

    #[test]
    fn a_new_rule_is_reviewed_in_a_week_and_stops_a_few_days_later_if_nobody_answers() {
        let db = Database::open_memory().unwrap();
        let (k, id) = made(&db);
        let rule = list(&db, NOW).unwrap().remove(0);
        assert_eq!(rule.review_at, Some(NOW + 7 * DAY));
        assert!(covers(&db, &k, NOW + 7 * DAY).unwrap());
        // Using it never pushes the end past the grace after the review.
        assert!(use_rule(&db, &k, NOW + 6 * DAY).unwrap());
        assert!(covers(&db, &k, NOW + 10 * DAY - 1).unwrap());
        assert!(!covers(&db, &k, NOW + 10 * DAY + 1).unwrap());
        assert!(!use_rule(&db, &k, NOW + 11 * DAY).unwrap());
        assert!(
            list(&db, NOW + 11 * DAY)
                .unwrap()
                .iter()
                .all(|r| r.id != id)
        );
    }

    #[test]
    fn the_question_is_asked_once_when_the_week_is_up() {
        let db = Database::open_memory().unwrap();
        let (_, id) = made(&db);
        assert_eq!(run_pass(&db, NOW + 6 * DAY).unwrap(), Pass::default());
        let pass = run_pass(&db, NOW + 7 * DAY).unwrap();
        assert_eq!(pass, Pass { asked: 1, reset: 0 });
        assert_eq!(run_pass(&db, NOW + 8 * DAY).unwrap(), Pass::default());
        let item: (String, String, String, bool) = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT id, title, dedup_key, owner_only FROM value_items WHERE source_task = ?1",
                    [ITEM_SOURCE],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )?)
            })
            .unwrap();
        assert!(
            item.1.contains("git commit in /work/app on laptop"),
            "{}",
            item.1
        );
        assert_eq!(item.2, format!("rule-review-{id}"));
        assert!(item.3);
        assert_eq!(rule_of_item(&db, &item.0).unwrap(), Some(id));
        assert_eq!(rule_of_item(&db, "not-an-item").unwrap(), None);
    }

    #[test]
    fn keeping_a_rule_removes_its_end_date_and_it_can_still_be_revoked() {
        let db = Database::open_memory().unwrap();
        let (k, id) = made(&db);
        assert!(keep_rule(&db, id, NOW + 7 * DAY).unwrap());
        assert!(!keep_rule(&db, id, NOW + 7 * DAY).unwrap());
        let later = NOW + 400 * DAY;
        assert!(covers(&db, &k, later).unwrap());
        assert!(use_rule(&db, &k, later).unwrap());
        assert_eq!(list(&db, later).unwrap()[0].kept_at, Some(NOW + 7 * DAY));
        // Renewing it ("always allow" again) leaves it kept.
        create(&db, &k, later).unwrap();
        assert!(covers(&db, &k, later + 400 * DAY).unwrap());
        assert!(revoke(&db, id, later).unwrap());
        assert!(!covers(&db, &k, later).unwrap());
    }

    #[test]
    fn a_rule_that_already_lapsed_cannot_be_kept() {
        let db = Database::open_memory().unwrap();
        let (_, id) = made(&db);
        assert!(!keep_rule(&db, id, NOW + 11 * DAY).unwrap());
    }

    #[test]
    fn resetting_removes_the_rule_and_the_streak_that_earned_it() {
        let db = Database::open_memory().unwrap();
        let (k, id) = made(&db);
        assert!(reset_rule(&db, id, NOW + 7 * DAY, "review_reset").unwrap());
        assert!(!covers(&db, &k, NOW + 7 * DAY).unwrap());
        assert_eq!(approvals(&db, &k).unwrap(), 0);
        assert!(create(&db, &k, NOW + 7 * DAY).is_err());
    }

    #[test]
    fn an_unanswered_question_resets_the_rule_after_its_grace() {
        let db = Database::open_memory().unwrap();
        let (k, _) = made(&db);
        run_pass(&db, NOW + 7 * DAY).unwrap();
        let pass = run_pass(&db, NOW + 11 * DAY).unwrap();
        assert_eq!(pass, Pass { asked: 0, reset: 1 });
        assert_eq!(approvals(&db, &k).unwrap(), 0);
        let why: String = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT removed_why FROM approval_rules WHERE removed_at IS NOT NULL",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(why, "review_lapsed");
    }

    #[test]
    fn a_no_on_the_review_card_resets_the_rule() {
        let db = Database::open_memory().unwrap();
        let (k, _) = made(&db);
        run_pass(&db, NOW + 7 * DAY).unwrap();
        let item: String = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT id FROM value_items WHERE source_task = ?1",
                    [ITEM_SOURCE],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        on_decline(&db, &item, NOW + 8 * DAY).unwrap();
        assert!(!covers(&db, &k, NOW + 8 * DAY).unwrap());
        assert_eq!(approvals(&db, &k).unwrap(), 0);
    }

    #[test]
    fn a_rule_made_before_reviews_existed_keeps_the_month_idle_lapse() {
        let db = Database::open_memory().unwrap();
        let k = RuleKey::new(
            "acme/widgets",
            "host_run",
            "git push",
            "acme/widgets:feat-a",
        );
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO approval_rules (project, tool, shape, destination, created_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![k.project, k.tool, k.shape, k.destination, NOW, NOW + IDLE_SECS],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(use_rule(&db, &k, NOW + 20 * DAY).unwrap());
        assert!(covers(&db, &k, NOW + 49 * DAY).unwrap());
        assert_eq!(
            run_pass(&db, NOW + 60 * DAY).unwrap(),
            Pass { asked: 0, reset: 0 }
        );
    }
}
