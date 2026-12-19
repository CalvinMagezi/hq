//! Rules the owner earned by approving the same thing three times (`sql/208_approval_rules.sql`,
//! `docs/security/APPROVAL_RULES.md`). A rule is keyed by project (the repository, never a folder
//! path on one computer), tool, command shape and destination, and covers exactly that. The
//! precedent is `fetch_sites`: the third approval earns an offer.
//!
//! Who writes what:
//!
//! - The governance layer writes a *candidate* when it raises a card: the project and destination
//!   it read from the computer for that call. A candidate changes nothing by itself.
//! - Only the owner's answer route counts an approval ([`record_approval`]), makes a rule
//!   ([`create`]) or removes one on a decline ([`remove_on_decline`]). The owner's own routes and
//!   commands list and revoke ([`list`], [`revoke`], [`revoke_every`]).
//! - A removed rule keeps its row with `removed_at` set, so a later sync between the owner's
//!   devices can let a removal win over an older copy. Nothing here deletes a rule.
//!
//! No tool a model can call reaches this module (`hq-tools/tests/approval_rules_stay_with_the_owner.rs`).
//! A store that cannot be read is an error, and every caller treats an error as "ask".

use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, params};

use crate::Database;

/// Approvals of one shape to one destination in one project that make the card offer a rule.
pub const APPROVALS_FOR_OFFER: i64 = 3;
/// A rule nobody uses for this long lapses. Every use moves the end forward.
pub const IDLE_SECS: i64 = 30 * 24 * 60 * 60;
/// A rule made from a streak is reviewed this long after it was made.
pub const REVIEW_SECS: i64 = hq_core::rule_words::REVIEW_DAYS * 24 * 60 * 60;
/// A rule whose review nobody answered stops covering this long after the question was due, and
/// resets: silence never makes a rule permanent.
pub const REVIEW_GRACE_SECS: i64 = 3 * 24 * 60 * 60;
/// Candidates older than this are dropped when a new one is written; their cards expired long ago.
const CANDIDATE_KEEP_SECS: i64 = 30 * 24 * 60 * 60;

/// What a rule names. All four parts must match for a rule to cover a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleKey {
    pub project: String,
    pub tool: String,
    pub shape: String,
    pub destination: String,
}

impl RuleKey {
    pub fn new(project: &str, tool: &str, shape: &str, destination: &str) -> Self {
        Self {
            project: project.into(),
            tool: tool.into(),
            shape: shape.into(),
            destination: destination.into(),
        }
    }
}

/// A live rule, for the owner's list.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Rule {
    pub id: i64,
    pub project: String,
    pub tool: String,
    pub shape: String,
    pub destination: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub expires_at: i64,
    pub uses: i64,
    /// When the owner is asked whether to keep it; none for a rule made before reviews existed.
    pub review_at: Option<i64>,
    /// When the owner kept it: from then on it has no end date.
    pub kept_at: Option<i64>,
}

/// What the governance layer saw when it raised one card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub key: RuleKey,
    /// The approval counts toward an offer.
    pub countable: bool,
    /// The card offers "always allow this here".
    pub offered: bool,
}

/// Remembers what the card of inbox item `item_id` is about. Written by the governance layer when
/// it raises the card, never from a model's words: the project and destination come from the
/// computer. One row per card, so no later card can inherit it.
pub fn put_candidate(
    db: &Database,
    item_id: &str,
    key: &RuleKey,
    countable: bool,
    offered: bool,
    now: i64,
) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM approval_rule_candidates WHERE created_at < ?1",
            params![now - CANDIDATE_KEEP_SECS],
        )?;
        c.execute(
            "INSERT OR REPLACE INTO approval_rule_candidates
               (item_id, project, tool, shape, destination, countable, offered, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                item_id,
                key.project,
                key.tool,
                key.shape,
                key.destination,
                countable,
                offered,
                now
            ],
        )?;
        Ok(())
    })
}

/// The candidate of inbox item `item_id`, if the card had one.
pub fn candidate(db: &Database, item_id: &str) -> Result<Option<Candidate>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT project, tool, shape, destination, countable, offered
             FROM approval_rule_candidates WHERE item_id = ?1",
            params![item_id],
            |r| {
                Ok(Candidate {
                    key: RuleKey {
                        project: r.get(0)?,
                        tool: r.get(1)?,
                        shape: r.get(2)?,
                        destination: r.get(3)?,
                    },
                    countable: r.get(4)?,
                    offered: r.get(5)?,
                })
            },
        )
        .optional()?)
    })
}

/// How many approvals this shape to this destination in this project has earned.
pub fn approvals(db: &Database, key: &RuleKey) -> Result<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT approvals FROM approval_rule_progress
             WHERE project = ?1 AND tool = ?2 AND shape = ?3 AND destination = ?4",
            params![key.project, key.tool, key.shape, key.destination],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
    })
}

/// Counts one approval the owner gave. Returns the new count. Called only from the owner's
/// answer route.
pub fn record_approval(db: &Database, key: &RuleKey, now: i64) -> Result<i64> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO approval_rule_progress
               (project, tool, shape, destination, approvals, updated_at)
             VALUES (?1, ?2, ?3, ?4, 1, ?5)
             ON CONFLICT(project, tool, shape, destination)
             DO UPDATE SET approvals = approvals + 1, updated_at = excluded.updated_at",
            params![key.project, key.tool, key.shape, key.destination, now],
        )?;
        Ok(c.query_row(
            "SELECT approvals FROM approval_rule_progress
             WHERE project = ?1 AND tool = ?2 AND shape = ?3 AND destination = ?4",
            params![key.project, key.tool, key.shape, key.destination],
            |r| r.get(0),
        )?)
    })
}

/// Makes the rule the owner chose on the card. Refused unless the owner has approved the same
/// thing [`APPROVALS_FOR_OFFER`] times: the store checks it too, so a caller that skips the offer
/// still cannot make a rule from nothing. A live rule is renewed, not doubled. Called only from
/// the owner's answer route.
pub fn create(db: &Database, key: &RuleKey, now: i64) -> Result<()> {
    if approvals(db, key)? < APPROVALS_FOR_OFFER {
        bail!("a rule needs {APPROVALS_FOR_OFFER} approvals of the same thing first");
    }
    db.with_conn(|c| {
        // A lapsed rule still holds the unique slot until it is removed: retire it first.
        c.execute(
            "UPDATE approval_rules SET removed_at = ?5, removed_why = 'lapsed'
             WHERE project = ?1 AND tool = ?2 AND shape = ?3 AND destination = ?4
               AND removed_at IS NULL AND kept_at IS NULL AND expires_at <= ?5",
            params![key.project, key.tool, key.shape, key.destination, now],
        )?;
        // A new rule is reviewed a week on and stops working a few days after that if nobody
        // answers. Renewing a live rule moves its end forward but never its review, and never
        // touches a rule the owner kept.
        c.execute(
            "INSERT INTO approval_rules
               (project, tool, shape, destination, created_at, expires_at, review_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(project, tool, shape, destination) WHERE removed_at IS NULL
             DO UPDATE SET
               expires_at = CASE WHEN kept_at IS NULL
                 THEN MIN(excluded.expires_at, COALESCE(review_at + ?8, excluded.expires_at))
                 ELSE expires_at END,
               review_at = COALESCE(review_at, excluded.review_at)",
            params![
                key.project,
                key.tool,
                key.shape,
                key.destination,
                now,
                now + REVIEW_SECS + REVIEW_GRACE_SECS,
                now + REVIEW_SECS,
                REVIEW_GRACE_SECS
            ],
        )?;
        Ok(())
    })
}

/// Whether a live rule covers exactly this project, tool, shape and destination. Reads only:
/// [`use_rule`] is what a call does when it runs under one.
pub fn covers(db: &Database, key: &RuleKey, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM approval_rules
             WHERE project = ?1 AND tool = ?2 AND shape = ?3 AND destination = ?4
               AND removed_at IS NULL AND (expires_at > ?5 OR kept_at IS NOT NULL))",
            params![key.project, key.tool, key.shape, key.destination, now],
            |r| r.get(0),
        )?)
    })
}

/// Spends one use of the rule that covers `key`: counts it and moves its end forward. False when
/// no live rule covers it, so the call asks. One statement, so a revoke that lands first wins.
pub fn use_rule(db: &Database, key: &RuleKey, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE approval_rules SET uses = uses + 1, last_used_at = ?5,
               expires_at = CASE WHEN kept_at IS NOT NULL THEN expires_at
                 ELSE MIN(?6, COALESCE(review_at + ?7, ?6)) END
             WHERE project = ?1 AND tool = ?2 AND shape = ?3 AND destination = ?4
               AND removed_at IS NULL AND (expires_at > ?5 OR kept_at IS NOT NULL)",
            params![
                key.project,
                key.tool,
                key.shape,
                key.destination,
                now,
                now + IDLE_SECS,
                REVIEW_GRACE_SECS
            ],
        )?;
        Ok(n > 0)
    })
}

/// One decline removes the rule and the approvals that earned it: it must be earned again. Called
/// only from the owner's answer paths.
pub fn remove_on_decline(db: &Database, key: &RuleKey, now: i64) -> Result<()> {
    db.with_conn(|c| remove_on_decline_on(c, key, now))
}

fn remove_on_decline_on(c: &rusqlite::Connection, key: &RuleKey, now: i64) -> Result<()> {
    c.execute(
        "UPDATE approval_rules SET removed_at = ?5, removed_why = 'declined'
         WHERE project = ?1 AND tool = ?2 AND shape = ?3 AND destination = ?4
           AND removed_at IS NULL",
        params![key.project, key.tool, key.shape, key.destination, now],
    )?;
    c.execute(
        "DELETE FROM approval_rule_progress
         WHERE project = ?1 AND tool = ?2 AND shape = ?3 AND destination = ?4",
        params![key.project, key.tool, key.shape, key.destination],
    )?;
    Ok(())
}

/// The owner declined (or dismissed) the card of item `item_id`, on any channel: the web inbox, a
/// token link, the terminal. Every path that records a decline calls this, so a decline removes
/// the rule whichever way it was given, and fails closed:
///
/// 1. the rule the card's candidate names, with the approvals that earned it;
/// 2. whatever the card's own call says, candidate or not: a decline of `git push origin <branch>`
///    retires every rule for that branch, in any project, and a decline of any other form of
///    `git push` retires every rule, because the destination cannot be told;
/// 3. when either step cannot be done, every rule is retired. A rule never outlives a "no"; the
///    owner makes it again by approving three times.
///
/// `Err` only when even step 3 failed, so the caller can refuse to call the decline done.
pub fn on_decline(db: &Database, item_id: &str, now: i64) -> Result<()> {
    db.with_conn(|c| decline_for_item_on(c, item_id, now))
}

pub(crate) fn decline_for_item_on(c: &rusqlite::Connection, item_id: &str, now: i64) -> Result<()> {
    match decline_precisely(c, item_id, now) {
        Ok(()) => Ok(()),
        Err(e) => {
            tracing::warn!(%e, "removing a rule on a decline failed; retiring every rule instead");
            retire_all_on(c, now, "declined")?;
            Ok(())
        }
    }
}

fn decline_precisely(c: &rusqlite::Connection, item_id: &str, now: i64) -> Result<()> {
    // The week-one review's "Reject" (or a dismiss) resets the rule it asks about.
    if let Some(rule) = review::rule_of_item_on_conn(c, item_id)? {
        review::reset_rule_on(c, rule, now, "review_reset")?;
        return Ok(());
    }
    let key = c
        .query_row(
            "SELECT project, tool, shape, destination
             FROM approval_rule_candidates WHERE item_id = ?1",
            params![item_id],
            |r| {
                Ok(RuleKey {
                    project: r.get(0)?,
                    tool: r.get(1)?,
                    shape: r.get(2)?,
                    destination: r.get(3)?,
                })
            },
        )
        .optional()?;
    if let Some(key) = key {
        remove_on_decline_on(c, &key, now)?;
    }
    let call: Option<(String, String)> = c
        .query_row(
            "SELECT tool, args FROM owner_approvals WHERE item_id = ?1",
            params![item_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((tool, args)) = call else {
        return Ok(());
    };
    // An argument list that cannot be read for a `host_run` card retires everything.
    match push_of(&tool, &args) {
        Pushed::NotAPush => Ok(()),
        Pushed::Branch(branch) => retire_branch_on(c, &branch, now),
        Pushed::Unknown => retire_all_on(c, now, "declined"),
    }
}

enum Pushed {
    NotAPush,
    /// Exactly `git push origin <branch>`.
    Branch(String),
    /// Some other form of `git push`, or a `host_run` call that cannot be read.
    Unknown,
}

fn push_of(tool: &str, args_json: &str) -> Pushed {
    if tool != "host_run" {
        return Pushed::NotAPush;
    }
    let Ok(args) = serde_json::from_str::<serde_json::Value>(args_json) else {
        return Pushed::Unknown;
    };
    let words: Option<Vec<&str>> = args
        .get("argv")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|w| w.as_str()).collect());
    let Some(words) = words else {
        return Pushed::Unknown;
    };
    // Only a plain name is a branch a rule could have been made for. A refspec (`a:b`, `:a`,
    // `HEAD:a`), `+a` or a flag in that place is some other kind of push: it retires every rule.
    if let ["git", "push", "origin", branch] = words.as_slice()
        && hq_core::publish_check::is_plain_branch_name(branch)
    {
        return Pushed::Branch((*branch).to_string());
    }
    let names_git = words
        .iter()
        .any(|w| w.rsplit('/').next().is_some_and(|b| b == "git"));
    // `sh -c "git push ..."` hides both words inside one.
    let mentions_push = words
        .iter()
        .any(|w| w.split_whitespace().any(|t| t == "push"));
    let mentions_git = names_git
        || words
            .iter()
            .any(|w| w.split_whitespace().any(|t| t == "git"));
    if mentions_git && mentions_push {
        Pushed::Unknown
    } else {
        Pushed::NotAPush
    }
}

/// Retires every live rule whose destination is `<project>:<branch>` for this branch, and the
/// approvals toward it, in every project.
fn retire_branch_on(c: &rusqlite::Connection, branch: &str, now: i64) -> Result<()> {
    let suffix = format!(":{branch}");
    c.execute(
        "UPDATE approval_rules SET removed_at = ?2, removed_why = 'declined'
         WHERE removed_at IS NULL
           AND length(destination) > length(?1) AND substr(destination, -length(?1)) = ?1",
        params![suffix, now],
    )?;
    c.execute(
        "DELETE FROM approval_rule_progress
         WHERE length(destination) > length(?1) AND substr(destination, -length(?1)) = ?1",
        params![suffix],
    )?;
    Ok(())
}

fn retire_all_on(c: &rusqlite::Connection, now: i64, why: &str) -> Result<()> {
    c.execute(
        "UPDATE approval_rules SET removed_at = ?1, removed_why = ?2 WHERE removed_at IS NULL",
        params![now, why],
    )?;
    c.execute("DELETE FROM approval_rule_progress", [])?;
    Ok(())
}

/// The live rules, for the owner's list.
pub fn list(db: &Database, now: i64) -> Result<Vec<Rule>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT id, project, tool, shape, destination, created_at, last_used_at, expires_at, uses,
                    review_at, kept_at
             FROM approval_rules WHERE removed_at IS NULL AND (expires_at > ?1 OR kept_at IS NOT NULL)
             ORDER BY project, shape, destination",
        )?;
        let rows = stmt.query_map(params![now], |r| {
            Ok(Rule {
                id: r.get(0)?,
                project: r.get(1)?,
                tool: r.get(2)?,
                shape: r.get(3)?,
                destination: r.get(4)?,
                created_at: r.get(5)?,
                last_used_at: r.get(6)?,
                expires_at: r.get(7)?,
                uses: r.get(8)?,
                review_at: r.get(9)?,
                kept_at: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// The owner removes rule `id`. True when a live one was removed. The row stays, marked removed.
pub fn revoke(db: &Database, id: i64, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE approval_rules SET removed_at = ?2, removed_why = 'revoked'
             WHERE id = ?1 AND removed_at IS NULL",
            params![id, now],
        )?;
        Ok(n > 0)
    })
}

/// The owner's "stop everything": removes every live rule. Returns how many. A rule is a standing
/// permission to leave HQ without a card, so it goes with the others; the owner makes it again by
/// approving the same thing three times.
pub fn revoke_every(db: &Database, now: i64) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE approval_rules SET removed_at = ?1, removed_why = 'stop_everything'
             WHERE removed_at IS NULL",
            params![now],
        )?)
    })
}

mod review;
pub use review::*;

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn key(project: &str, destination: &str) -> RuleKey {
        RuleKey::new(project, "host_run", "git push", destination)
    }

    fn earned(db: &Database, k: &RuleKey) {
        for _ in 0..APPROVALS_FOR_OFFER {
            record_approval(db, k, NOW).unwrap();
        }
    }

    #[test]
    fn a_rule_cannot_be_made_before_three_approvals() {
        let db = Database::open_memory().unwrap();
        let k = key("acme/widgets", "acme/widgets:feat-a");
        assert!(create(&db, &k, NOW).is_err());
        record_approval(&db, &k, NOW).unwrap();
        record_approval(&db, &k, NOW).unwrap();
        assert!(create(&db, &k, NOW).is_err());
        assert!(!covers(&db, &k, NOW).unwrap());
        record_approval(&db, &k, NOW).unwrap();
        create(&db, &k, NOW).unwrap();
        assert!(covers(&db, &k, NOW).unwrap());
    }

    #[test]
    fn approvals_of_one_destination_earn_nothing_for_another() {
        let db = Database::open_memory().unwrap();
        let a = key("acme/widgets", "acme/widgets:feat-a");
        earned(&db, &a);
        let other_branch = key("acme/widgets", "acme/widgets:feat-b");
        let other_project = key("acme/gadgets", "acme/gadgets:feat-a");
        assert!(create(&db, &other_branch, NOW).is_err());
        assert!(create(&db, &other_project, NOW).is_err());
    }

    #[test]
    fn a_rule_covers_exactly_its_project_tool_shape_and_destination() {
        let db = Database::open_memory().unwrap();
        let k = key("acme/widgets", "acme/widgets:feat-a");
        earned(&db, &k);
        create(&db, &k, NOW).unwrap();
        assert!(covers(&db, &k, NOW).unwrap());
        for other in [
            key("acme/gadgets", "acme/widgets:feat-a"),
            key("acme/widgets", "acme/widgets:feat-b"),
            key("acme/widgets", "acme/gadgets:feat-a"),
            RuleKey::new("acme/widgets", "bash", "git push", "acme/widgets:feat-a"),
            RuleKey::new(
                "acme/widgets",
                "host_run",
                "git push -u",
                "acme/widgets:feat-a",
            ),
        ] {
            assert!(!covers(&db, &other, NOW).unwrap(), "{other:?}");
            assert!(!use_rule(&db, &other, NOW).unwrap(), "{other:?}");
        }
    }

    #[test]
    fn a_rule_nobody_uses_lapses_and_a_use_keeps_it_alive() {
        let db = Database::open_memory().unwrap();
        let k = key("acme/widgets", "acme/widgets:feat-a");
        earned(&db, &k);
        create(&db, &k, NOW).unwrap();
        // A rule made before reviews existed has no review and only the idle lapse.
        db.with_conn(|c| {
            c.execute(
                "UPDATE approval_rules SET review_at = NULL, expires_at = ?1",
                params![NOW + IDLE_SECS],
            )?;
            Ok(())
        })
        .unwrap();
        let almost = NOW + IDLE_SECS - 1;
        assert!(covers(&db, &k, almost).unwrap());
        assert!(use_rule(&db, &k, almost).unwrap());
        // The use moved the end forward by a whole idle period.
        assert!(covers(&db, &k, almost + IDLE_SECS - 1).unwrap());
        assert!(!covers(&db, &k, almost + IDLE_SECS).unwrap());
        assert!(!use_rule(&db, &k, almost + IDLE_SECS).unwrap());
        assert!(list(&db, almost + IDLE_SECS).unwrap().is_empty());
        // A lapsed rule is made again, not doubled.
        create(&db, &k, almost + IDLE_SECS).unwrap();
        assert_eq!(list(&db, almost + IDLE_SECS).unwrap().len(), 1);
    }

    #[test]
    fn one_decline_removes_the_rule_and_what_earned_it_but_keeps_the_row() {
        let db = Database::open_memory().unwrap();
        let k = key("acme/widgets", "acme/widgets:feat-a");
        earned(&db, &k);
        create(&db, &k, NOW).unwrap();
        remove_on_decline(&db, &k, NOW + 5).unwrap();
        assert!(!covers(&db, &k, NOW + 5).unwrap());
        assert_eq!(approvals(&db, &k).unwrap(), 0);
        assert!(create(&db, &k, NOW + 6).is_err(), "must be earned again");
        // Removal is recorded for a later sync: the row is there, marked removed.
        let (removed_at, why): (Option<i64>, Option<String>) = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT removed_at, removed_why FROM approval_rules",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!(
            (removed_at, why.as_deref()),
            (Some(NOW + 5), Some("declined"))
        );
        // Earning it again makes a new live rule beside the tombstone.
        earned(&db, &k);
        create(&db, &k, NOW + 10).unwrap();
        assert!(covers(&db, &k, NOW + 10).unwrap());
    }

    #[test]
    fn revoking_takes_effect_for_the_next_call_and_is_listed() {
        let db = Database::open_memory().unwrap();
        let k = key("acme/widgets", "acme/widgets:feat-a");
        earned(&db, &k);
        create(&db, &k, NOW).unwrap();
        let rules = list(&db, NOW).unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].destination, "acme/widgets:feat-a");
        assert!(use_rule(&db, &k, NOW + 1).unwrap());
        assert_eq!(list(&db, NOW + 1).unwrap()[0].uses, 1);
        assert!(revoke(&db, rules[0].id, NOW + 2).unwrap());
        assert!(!revoke(&db, rules[0].id, NOW + 3).unwrap());
        assert!(!covers(&db, &k, NOW + 2).unwrap());
        assert!(!use_rule(&db, &k, NOW + 2).unwrap());
        assert!(list(&db, NOW + 2).unwrap().is_empty());
    }

    #[test]
    fn stop_everything_removes_every_rule() {
        let db = Database::open_memory().unwrap();
        for p in ["acme/a", "acme/b"] {
            let k = key(p, &format!("{p}:feat"));
            earned(&db, &k);
            create(&db, &k, NOW).unwrap();
        }
        assert_eq!(revoke_every(&db, NOW + 1).unwrap(), 2);
        assert!(list(&db, NOW + 1).unwrap().is_empty());
        assert_eq!(revoke_every(&db, NOW + 2).unwrap(), 0);
    }

    #[test]
    fn a_candidate_names_what_the_card_is_about() {
        let db = Database::open_memory().unwrap();
        let k = key("acme/widgets", "acme/widgets:feat-a");
        assert!(candidate(&db, "item-1").unwrap().is_none());
        put_candidate(&db, "item-1", &k, true, false, NOW).unwrap();
        let got = candidate(&db, "item-1").unwrap().unwrap();
        assert_eq!(got.key, k);
        assert!(got.countable && !got.offered);
        // A candidate alone is not a count and not a rule.
        assert_eq!(approvals(&db, &k).unwrap(), 0);
        assert!(!covers(&db, &k, NOW).unwrap());
    }

    #[test]
    fn a_store_that_cannot_be_read_is_an_error_never_a_yes() {
        let db = Database::open_memory().unwrap();
        let k = key("acme/widgets", "acme/widgets:feat-a");
        earned(&db, &k);
        create(&db, &k, NOW).unwrap();
        db.with_conn(|c| {
            c.execute_batch("DROP TABLE approval_rules")?;
            Ok(())
        })
        .unwrap();
        assert!(covers(&db, &k, NOW).is_err());
        assert!(use_rule(&db, &k, NOW).is_err());
        assert!(list(&db, NOW).is_err());
    }

    /// A card raised for `argv`, with or without a candidate, as the inbox holds it.
    fn declined_card(
        db: &Database,
        id: &str,
        tool: &str,
        argv: serde_json::Value,
        cand: Option<&RuleKey>,
    ) {
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO value_items (id, source_task, kind, title, body, state, created_at)
                 VALUES (?1, 'owner-approval', 'action_needed', 't', 'b', 'delivered', '2026-01-01T00:00:00Z')",
                params![id],
            )?;
            c.execute(
                "INSERT INTO owner_approvals (item_id, tool, args, why, tainted)
                 VALUES (?1, ?2, ?3, 'policy', 0)",
                params![id, tool, serde_json::json!({ "argv": argv }).to_string()],
            )?;
            Ok(())
        })
        .unwrap();
        if let Some(k) = cand {
            put_candidate(db, id, k, true, false, NOW).unwrap();
        }
    }

    fn two_rules(db: &Database) -> (RuleKey, RuleKey) {
        let (a, b) = (
            key("acme/widgets", "acme/widgets:feat-a"),
            key("acme/gadgets", "acme/gadgets:feat-b"),
        );
        for k in [&a, &b] {
            earned(db, k);
            create(db, k, NOW).unwrap();
        }
        (a, b)
    }

    #[test]
    fn a_decline_with_no_candidate_retires_the_rules_for_that_branch_in_every_project() {
        let db = Database::open_memory().unwrap();
        let (a, b) = two_rules(&db);
        // A sub-agent's, a driver's or an unreachable-computer card has no candidate.
        declined_card(
            &db,
            "c1",
            "host_run",
            serde_json::json!(["git", "push", "origin", "feat-a"]),
            None,
        );
        on_decline(&db, "c1", NOW + 1).unwrap();
        assert!(!covers(&db, &a, NOW + 1).unwrap());
        assert!(
            covers(&db, &b, NOW + 1).unwrap(),
            "another branch keeps its rule"
        );
        assert_eq!(approvals(&db, &a).unwrap(), 0);
    }

    #[test]
    fn a_decline_of_any_other_form_of_push_retires_every_rule_and_other_cards_none() {
        for argv in [
            serde_json::json!(["git", "push", "--force", "origin", "feat-a"]),
            serde_json::json!(["env", "git", "push", "origin", "feat-a"]),
            serde_json::json!(["sh", "-c", "git push origin feat-a"]),
            serde_json::json!(["/usr/bin/git", "push", "origin", "feat-z"]),
        ] {
            let db = Database::open_memory().unwrap();
            let (a, b) = two_rules(&db);
            declined_card(&db, "c1", "host_run", argv.clone(), None);
            on_decline(&db, "c1", NOW + 1).unwrap();
            assert!(
                !covers(&db, &a, NOW + 1).unwrap() && !covers(&db, &b, NOW + 1).unwrap(),
                "{argv}"
            );
        }
        let db = Database::open_memory().unwrap();
        let (a, b) = two_rules(&db);
        declined_card(
            &db,
            "c1",
            "host_run",
            serde_json::json!(["npm", "install"]),
            None,
        );
        declined_card(&db, "c2", "bash", serde_json::json!(["git", "push"]), None);
        on_decline(&db, "c1", NOW + 1).unwrap();
        on_decline(&db, "c2", NOW + 1).unwrap();
        assert!(covers(&db, &a, NOW + 1).unwrap() && covers(&db, &b, NOW + 1).unwrap());
    }

    #[test]
    fn a_decline_that_cannot_be_applied_exactly_retires_every_rule() {
        let db = Database::open_memory().unwrap();
        let (a, b) = two_rules(&db);
        declined_card(
            &db,
            "c1",
            "host_run",
            serde_json::json!(["git", "push", "origin", "feat-a"]),
            Some(&a),
        );
        // The candidate table cannot be read: the exact step fails, the fallback retires all.
        db.with_conn(|c| {
            c.execute_batch("DROP TABLE approval_rule_candidates")?;
            Ok(())
        })
        .unwrap();
        on_decline(&db, "c1", NOW + 1).unwrap();
        assert!(!covers(&db, &a, NOW + 1).unwrap() && !covers(&db, &b, NOW + 1).unwrap());
    }

    #[test]
    fn a_decline_is_not_done_when_nothing_could_be_retired() {
        let db = Database::open_memory().unwrap();
        two_rules(&db);
        declined_card(
            &db,
            "c1",
            "host_run",
            serde_json::json!(["git", "push", "origin", "x"]),
            None,
        );
        db.with_conn(|c| {
            c.execute_batch("DROP TABLE approval_rules")?;
            Ok(())
        })
        .unwrap();
        assert!(
            on_decline(&db, "c1", NOW + 1).is_err(),
            "the caller must not call it done"
        );
    }

    /// A decline of a refspec, a `+` push, `HEAD:` or an empty source is not a plain branch: it
    /// retires the rule for the branch it names by retiring every rule.
    #[test]
    fn a_decline_of_a_refspec_or_plus_push_does_not_leave_the_rule_for_that_branch() {
        for word in [
            "+feat-a",
            "HEAD:feat-a",
            "feat-a:feat-a",
            ":feat-a",
            "feat-a:main",
            "HEAD",
        ] {
            let db = Database::open_memory().unwrap();
            let (a, b) = two_rules(&db);
            declined_card(
                &db,
                "c1",
                "host_run",
                serde_json::json!(["git", "push", "origin", word]),
                None,
            );
            on_decline(&db, "c1", NOW + 1).unwrap();
            assert!(
                !covers(&db, &a, NOW + 1).unwrap(),
                "{word}: the feat-a rule survived"
            );
            assert!(
                !covers(&db, &b, NOW + 1).unwrap(),
                "{word}: and so, safely, did every other"
            );
        }
    }

    /// A card whose decline cannot remove its rule is not declined, on every path: the state
    /// change is undone with it, so the owner can say No again.
    #[test]
    fn a_decline_that_cannot_retire_its_rule_is_undone_on_every_path() {
        use crate::value_items;
        type Decline = fn(&Database, &str) -> Result<()>;
        let paths: [(&str, Decline); 4] = [
            ("token", |db, id| {
                value_items::record_engagement_by_token(db, id, "dismissed").map(|_| ())
            }),
            ("inbox", |db, id| {
                value_items::answer_by_id(db, id, "dismissed").map(|_| ())
            }),
            ("cli id", |db, id| {
                value_items::dismiss_by_id(db, id).map(|_| ())
            }),
            ("cli all", |db, _| {
                value_items::dismiss_all(db, None, None).map(|_| ())
            }),
        ];
        for (name, decline) in paths {
            let db = Database::open_memory().unwrap();
            let (a, _) = two_rules(&db);
            let id = "01234567-card-for-a-push";
            declined_card(
                &db,
                id,
                "host_run",
                serde_json::json!(["git", "push", "origin", "feat-a"]),
                None,
            );
            db.with_conn(|c| {
                c.execute_batch("DROP TABLE approval_rules; DROP TABLE approval_rule_progress")?;
                Ok(())
            })
            .unwrap();
            assert!(
                decline(&db, id).is_err(),
                "{name}: the failure must be reported"
            );
            let state: String = db
                .with_conn(|c| {
                    Ok(
                        c.query_row("SELECT state FROM value_items WHERE id = ?1", [id], |r| {
                            r.get(0)
                        })?,
                    )
                })
                .unwrap();
            assert_eq!(
                state, "delivered",
                "{name}: the decline was undone, not half done"
            );
            drop(a);
        }
    }

    /// `hq queue clear --all` is a decline of every card it dismisses.
    #[test]
    fn dismissing_everything_removes_the_rules_of_the_cards_it_dismisses() {
        let db = Database::open_memory().unwrap();
        let (a, b) = two_rules(&db);
        declined_card(
            &db,
            "c1",
            "host_run",
            serde_json::json!(["git", "push", "origin", "feat-a"]),
            Some(&a),
        );
        declined_card(
            &db,
            "c2",
            "host_run",
            serde_json::json!(["npm", "install"]),
            None,
        );
        assert_eq!(crate::value_items::dismiss_all(&db, None, None).unwrap(), 2);
        assert!(!covers(&db, &a, NOW + 1).unwrap(), "the card's rule went");
        assert!(
            covers(&db, &b, NOW + 1).unwrap(),
            "another branch's rule stays"
        );
        // Filtered to a kind that matches nothing: nothing is dismissed, no rule is touched.
        let (db, a) = {
            let db = Database::open_memory().unwrap();
            let (a, _) = two_rules(&db);
            declined_card(
                &db,
                "c1",
                "host_run",
                serde_json::json!(["git", "push", "origin", "feat-a"]),
                Some(&a),
            );
            (db, a)
        };
        let none = crate::value_items::dismiss_all(&db, Some(hq_core::types::ValueKind::Fyi), None)
            .unwrap();
        assert_eq!(none, 0);
        assert!(covers(&db, &a, NOW + 1).unwrap());
    }
}
