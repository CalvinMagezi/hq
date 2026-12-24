//! Rules learned from the owner's approvals, the owner's half (`docs/security/APPROVAL_RULES.md`).
//! The answer route counts an approval, makes a rule when the owner chose "always allow this
//! here", and removes one on a decline; two routes list and revoke. All of it sits behind the
//! owner's web token. No tool, helper or connector names this module or `hq_db::approval_rules`'s
//! writers (`crates/hq-tools/tests/approval_rules_stay_with_the_owner.rs`).

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use hq_db::approval_rules::{self, RuleKey};
use serde_json::json;

use crate::WsState;
use crate::error::ApiError;

/// Makes the rule an owner's answer asked for. The one call to the store's `create` outside the
/// store: the callers are held by `hq-tools/tests/approval_rules_stay_with_the_owner.rs`.
pub(crate) fn make_rule(db: &hq_db::Database, key: &RuleKey) -> anyhow::Result<()> {
    approval_rules::create(db, key, chrono::Utc::now().timestamp())
}

/// The rule the owner's "always allow this here" on request `val_id` would make, or the reason it
/// cannot: this very card must have offered it, which the governance layer decided from the
/// computer's own reading and the count of the owner's earlier approvals when it made the card.
pub(crate) fn rule_to_make(db: &hq_db::Database, val_id: &str) -> Result<RuleKey, String> {
    let candidate = approval_rules::candidate(db, val_id)
        .map_err(|_| "the request could not be read".to_string())?
        .ok_or_else(|| "this request offers no rule".to_string())?;
    if !(candidate.offered && candidate.countable) {
        return Err("this request offers no rule".into());
    }
    Ok(candidate.key)
}

/// The `rule` object of an approval card that offers "always allow this here": the words for the
/// button, built from the candidate's own columns (`hq_core::rule_words`).
pub(crate) fn offer_json(shape: &str, project: &str, destination: &str) -> serde_json::Value {
    json!({
        "project": project,
        "destination": destination,
        "shape": shape,
        "what": hq_core::rule_words::what(shape, project, destination),
        "label": hq_core::rule_words::offer_label(shape, project, destination),
        "review_days": hq_core::rule_words::REVIEW_DAYS,
    })
}

/// What the owner's yes to request `val_id` means for rules. Called once per first answer, from
/// the answer route only.
///
/// - A yes counts one approval, when the card was countable (checked by the computer, in a chat
///   that had read no outside text, on a turn the owner typed).
/// - "Always allow this here" counts the yes here; the rule itself is made by `standing_allow`.
/// - A yes to a week-one review card keeps the rule it asks about for good.
///
/// Every failure is an error the route logs; nothing is made on a failure, so the call asks again.
pub(crate) fn note_answer(db: &hq_db::Database, val_id: &str) -> anyhow::Result<()> {
    if let Some(rule) = approval_rules::rule_of_item(db, val_id)? {
        let now = chrono::Utc::now().timestamp();
        if !approval_rules::keep_rule(db, rule, now)? {
            anyhow::bail!("that rule had already ended; three approvals earn it again");
        }
        return Ok(());
    }
    let Some(candidate) = approval_rules::candidate(db, val_id)? else {
        return Ok(());
    };
    if !candidate.countable {
        return Ok(());
    }
    let now = chrono::Utc::now().timestamp();
    approval_rules::record_approval(db, &candidate.key, now)?;
    Ok(())
}

/// The owner declined (or dismissed) request `val_id`: the rule it was about is removed, with
/// what earned it, whether or not the card had a candidate, and every rule goes if the exact one
/// cannot be told or removed. An error means a rule may have survived: the caller must say so.
pub(crate) fn note_decline(db: &hq_db::Database, val_id: &str) -> anyhow::Result<()> {
    approval_rules::on_decline(db, val_id, chrono::Utc::now().timestamp())
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| anyhow::anyhow!("rules task failed: {e}"))?
}

/// `GET /api/approval-rules`: the live rules, for the owner to review.
pub(crate) async fn list_handler(State(state): State<Arc<WsState>>) -> Response {
    let now = chrono::Utc::now().timestamp();
    let db = state.db.clone();
    match blocking(move || approval_rules::list(&db, now)).await {
        Ok(rules) => Json(json!({ "rules": rules })).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// `DELETE /api/approval-rules/{id}`: the rule is removed and the next such call asks again.
pub(crate) async fn revoke_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<i64>,
) -> Response {
    let now = chrono::Utc::now().timestamp();
    let db = state.db.clone();
    match blocking(move || approval_rules::revoke(&db, id, now)).await {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => ApiError::not_found().into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::types::{ValueItem, ValueKind};
    use hq_db::Database;
    use hq_db::approval_rules::APPROVALS_FOR_OFFER;

    const PROJECT: &str = "acme/widgets";

    /// The owner's yes as the answer route applies it: counted, then the rule when they chose it.
    fn answer(db: &Database, id: &str, always: bool) -> anyhow::Result<()> {
        note_answer(db, id)?;
        match rule_to_make(db, id) {
            Ok(key) if always => {
                crate::standing_allow::grant(db, &crate::standing_allow::Standing::Rule(key))
            }
            _ => Ok(()),
        }
    }

    fn key() -> RuleKey {
        RuleKey::new(PROJECT, "host_run", "git push", "acme/widgets:feat-a")
    }

    /// One card for the push, as the governance layer leaves it: an approval item, the call, and
    /// the candidate. `chat` names the chat in the approval key, `n` makes the card its own.
    fn card(db: &Database, chat: &str, n: u32, countable: bool, offered: bool) -> String {
        let dedup = format!("owner-approval:{chat}:host_run:digest-{n}");
        let item = ValueItem::new("owner-approval", ValueKind::ActionNeeded, "t", "b")
            .with_dedup_key(&dedup);
        let id = item.id.clone();
        hq_db::value_items::emit(db, &item).unwrap();
        let call = serde_json::json!({
            "host": "mac", "cwd": "/w", "argv": ["git", "push", "origin", "feat-a"]
        });
        hq_db::owner_approvals::record(db, &id, "host_run", &call).unwrap();
        hq_db::approval_rules::put_candidate(db, &id, &key(), countable, offered, 1_800_000_000)
            .unwrap();
        id
    }

    fn live(db: &Database) -> usize {
        hq_db::approval_rules::list(db, chrono::Utc::now().timestamp())
            .unwrap()
            .len()
    }

    /// The offer comes after three approvals, from any turn or chat: counts are the project's.
    #[test]
    fn three_approvals_in_any_turns_or_chats_earn_the_offer_and_the_owner_makes_the_rule() {
        let db = Database::open_memory().unwrap();
        // Two turn ids of one chat and a second chat; the key names the chat, not the turn.
        for (n, chat) in ["web:t1", "web:t1", "web:t2"].into_iter().enumerate() {
            let id = card(&db, chat, n as u32, true, false);
            answer(&db, &id, false).unwrap();
        }
        assert_eq!(
            hq_db::approval_rules::approvals(&db, &key()).unwrap(),
            APPROVALS_FOR_OFFER
        );
        assert_eq!(live(&db), 0, "approving is not making a rule");
        // The fourth card offers it; the owner's "always allow this here" makes it.
        let fourth = card(&db, "web:t1", 3, true, true);
        assert!(rule_to_make(&db, &fourth).is_ok());
        answer(&db, &fourth, true).unwrap();
        assert_eq!(live(&db), 1);
        let rules = hq_db::approval_rules::list(&db, chrono::Utc::now().timestamp()).unwrap();
        assert_eq!(
            (rules[0].project.as_str(), rules[0].destination.as_str()),
            (PROJECT, "acme/widgets:feat-a")
        );
    }

    /// Requirement 3, the route side: a rule cannot be made from a card that did not offer one, or
    /// from a plain yes, however the request is worded.
    #[test]
    fn a_rule_is_made_only_from_a_card_that_offered_it_and_only_by_that_choice() {
        let db = Database::open_memory().unwrap();
        let unoffered = card(&db, "web:t1", 0, true, false);
        assert!(rule_to_make(&db, &unoffered).is_err());
        let uncountable = card(&db, "web:t1", 1, false, true);
        assert!(rule_to_make(&db, &uncountable).is_err());
        // Not even an offered card: a plain yes counts, and makes nothing.
        let offered = card(&db, "web:t1", 2, true, true);
        answer(&db, &offered, false).unwrap();
        assert_eq!(live(&db), 0);
        // And a "make it" on a card whose count is short makes nothing either (the store checks).
        answer(&db, &offered, true).unwrap_err();
        assert_eq!(live(&db), 0);
        // A request that is not an approval at all.
        assert!(rule_to_make(&db, "val_nope").is_err());
    }

    /// A card that was not countable (the check held the push back, or the chat had read outside
    /// text) counts nothing when approved.
    #[test]
    fn an_approval_of_an_uncountable_card_counts_nothing() {
        let db = Database::open_memory().unwrap();
        for n in 0..5 {
            let id = card(&db, "web:t1", n, false, false);
            answer(&db, &id, false).unwrap();
        }
        assert_eq!(hq_db::approval_rules::approvals(&db, &key()).unwrap(), 0);
    }

    /// One decline removes the rule, on whichever channel it is given: the route's own call, the
    /// inbox answer, the token link and the terminal all reach `record_for_item_on`.
    #[test]
    fn one_decline_removes_the_rule_whichever_way_it_is_given() {
        for channel in ["route", "answer_by_id", "dismiss_by_id"] {
            let db = Database::open_memory().unwrap();
            for n in 0..3 {
                let id = card(&db, "web:t1", n, true, false);
                answer(&db, &id, false).unwrap();
            }
            let fourth = card(&db, "web:t1", 3, true, true);
            answer(&db, &fourth, true).unwrap();
            assert_eq!(live(&db), 1, "{channel}");
            // A later card for the same destination (the rule lapsed in a chat, or a check held it).
            let later = card(&db, "web:t2", 4, true, false);
            match channel {
                "route" => note_decline(&db, &later).unwrap(),
                "answer_by_id" => {
                    hq_db::value_items::answer_by_id(&db, &later, "dismissed").unwrap();
                }
                _ => assert!(hq_db::value_items::dismiss_by_id(&db, &later).unwrap()),
            }
            assert_eq!(live(&db), 0, "{channel}: the decline removed the rule");
            assert_eq!(
                hq_db::approval_rules::approvals(&db, &key()).unwrap(),
                0,
                "{channel}: and what earned it"
            );
        }
    }

    /// Stop everything removes every rule, and the removal is recorded for a later sync.
    #[test]
    fn stop_everything_removes_rules_and_keeps_the_record_of_the_removal() {
        let db = Database::open_memory().unwrap();
        for n in 0..3 {
            let id = card(&db, "web:t1", n, true, false);
            answer(&db, &id, false).unwrap();
        }
        let fourth = card(&db, "web:t1", 3, true, true);
        answer(&db, &fourth, true).unwrap();
        assert_eq!(live(&db), 1);
        let report = crate::stop_everything::run(&db);
        assert_eq!(report.approval_rules, 1);
        assert_eq!(live(&db), 0);
        let why: String = db
            .with_conn(|c| {
                Ok(c.query_row("SELECT removed_why FROM approval_rules", [], |r| r.get(0))?)
            })
            .unwrap();
        assert_eq!(why, "stop_everything");
    }

    /// A card with no candidate (a sub-agent's, a driver's, one raised when the computer could not
    /// be read) offers nothing, counts nothing, and its decline still removes the rule.
    #[test]
    fn a_card_with_no_candidate_offers_nothing_and_its_decline_still_removes_the_rule() {
        let db = Database::open_memory().unwrap();
        for n in 0..3 {
            let id = card(&db, "web:t1", n, true, false);
            answer(&db, &id, false).unwrap();
        }
        let offered = card(&db, "web:t1", 3, true, true);
        answer(&db, &offered, true).unwrap();
        assert_eq!(live(&db), 1);
        // The next card for the very same call (same key) is another item with no row.
        let bare = card_without_candidate(&db, "web:t1", 3);
        assert!(rule_to_make(&db, &bare).is_err(), "it inherits no offer");
        answer(&db, &bare, true).unwrap();
        assert_eq!(
            hq_db::approval_rules::approvals(&db, &key()).unwrap(),
            APPROVALS_FOR_OFFER + 1,
            "and counts nothing"
        );
        for channel in ["route", "answer_by_id", "dismiss_by_id"] {
            let db = Database::open_memory().unwrap();
            for n in 0..3 {
                let id = card(&db, "web:t1", n, true, false);
                answer(&db, &id, false).unwrap();
            }
            answer(&db, &card(&db, "web:t1", 3, true, true), true).unwrap();
            assert_eq!(live(&db), 1);
            let bare = card_without_candidate(&db, "web:t2", 9);
            match channel {
                "route" => note_decline(&db, &bare).unwrap(),
                "answer_by_id" => {
                    hq_db::value_items::answer_by_id(&db, &bare, "dismissed").unwrap();
                }
                _ => assert!(hq_db::value_items::dismiss_by_id(&db, &bare).unwrap()),
            }
            assert_eq!(live(&db), 0, "{channel}");
        }
    }

    fn card_without_candidate(db: &Database, chat: &str, n: u32) -> String {
        let dedup = format!("owner-approval:{chat}:host_run:digest-{n}");
        let item = ValueItem::new("owner-approval", ValueKind::ActionNeeded, "t", "b")
            .with_dedup_key(&dedup);
        let id = item.id.clone();
        hq_db::value_items::emit(db, &item).unwrap();
        let call = serde_json::json!({
            "host": "mac", "cwd": "/w", "argv": ["git", "push", "origin", "feat-a"]
        });
        hq_db::owner_approvals::record(db, &id, "host_run", &call).unwrap();
        id
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;
    use hq_db::Database;
    use hq_db::approval_rules::{APPROVALS_FOR_OFFER, REVIEW_SECS};

    fn kind_key() -> RuleKey {
        RuleKey::new("laptop:/work/app", "host_run", "workspace", "git commit")
    }

    /// A rule made from a streak, the week up, and the review card raised for it.
    fn reviewed(db: &Database) -> (String, i64) {
        let now = chrono::Utc::now().timestamp();
        for _ in 0..APPROVALS_FOR_OFFER {
            approval_rules::record_approval(db, &kind_key(), now).unwrap();
        }
        approval_rules::create(db, &kind_key(), now).unwrap();
        let id = approval_rules::list(db, now).unwrap()[0].id;
        let pass = approval_rules::run_pass(db, now + REVIEW_SECS).unwrap();
        assert_eq!(pass.asked, 1);
        let item = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT id FROM value_items WHERE source_task = ?1",
                    [approval_rules::ITEM_SOURCE],
                    |r| r.get::<_, String>(0),
                )?)
            })
            .unwrap();
        (item, id)
    }

    #[test]
    fn the_card_button_names_the_kind_the_folder_and_the_computer() {
        let offer = offer_json("workspace", "laptop:/work/app", "git commit");
        assert_eq!(
            offer["label"],
            "Always allow git commit in /work/app on laptop"
        );
        assert_eq!(offer["review_days"], 7);
        let push = offer_json("git push", "acme/widgets", "acme/widgets:feat-a");
        assert_eq!(push["label"], "Always allow pushing acme/widgets:feat-a");
    }

    #[test]
    fn a_yes_to_the_review_keeps_the_rule_and_the_week_ends() {
        let db = Database::open_memory().unwrap();
        let (item, _) = reviewed(&db);
        let week = chrono::Utc::now().timestamp() + REVIEW_SECS;
        note_answer(&db, &item).unwrap();
        let far = week + 365 * 24 * 60 * 60;
        assert!(approval_rules::covers(&db, &kind_key(), far).unwrap());
        // Counted as no approval toward a rule: a review is not a streak.
        assert_eq!(
            approval_rules::approvals(&db, &kind_key()).unwrap(),
            APPROVALS_FOR_OFFER
        );
    }

    #[test]
    fn a_no_to_the_review_resets_the_rule_and_the_streak() {
        let db = Database::open_memory().unwrap();
        let (item, _) = reviewed(&db);
        note_decline(&db, &item).unwrap();
        let week = chrono::Utc::now().timestamp() + REVIEW_SECS;
        assert!(!approval_rules::covers(&db, &kind_key(), week).unwrap());
        assert_eq!(approval_rules::approvals(&db, &kind_key()).unwrap(), 0);
    }

    #[test]
    fn a_yes_after_the_rule_already_ended_says_so_and_keeps_nothing() {
        let db = Database::open_memory().unwrap();
        let (item, id) = reviewed(&db);
        approval_rules::reset_rule(&db, id, chrono::Utc::now().timestamp(), "revoked").unwrap();
        assert!(note_answer(&db, &item).is_err());
    }
}
