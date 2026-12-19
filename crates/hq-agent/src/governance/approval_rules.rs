//! Rules learned from the owner's approvals (`docs/security/APPROVAL_RULES.md`): the governance
//! half. It decides whether a rule covers one `host_run` call and, when the call has to ask,
//! remembers what the card is about so the owner's answer can count it.
//!
//! This layer never makes a rule. It reads rules (`hq_db::approval_rules::use_rule`) and writes
//! *candidates*: the project and destination it read from the computer for one card. Only the
//! owner's answer route turns a candidate into a count, a rule or a removal.
//!
//! Every failure means asking: a store that cannot be read, a repository `origin` that could not
//! be read, a check that held the push back.

use std::collections::HashMap;
use std::sync::Mutex;

use hq_db::approval_rules::{self, APPROVALS_FOR_OFFER, RuleKey};
use hq_tools::host_run::{self, outbound, rule};
use serde_json::Value;

use super::{OwnerApproval, TaintTracker};

/// What this turn read for a card it is about to raise. It is held in memory, per turn and per
/// call, and written to the store only when the card for that call is made, under that card's own
/// inbox item (`bind_candidate`). A call that leaves early, or never asks, leaves nothing behind
/// that a later card could inherit.
pub(super) struct Pending {
    key: RuleKey,
    countable: bool,
    offered: bool,
}

pub(super) type PendingMap = Mutex<HashMap<String, Pending>>;

/// What consulting the rules came to.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Consulted {
    /// No rule applies; the call asks as it would have. A candidate may have been recorded.
    Asks,
    /// A live rule covers exactly this project, shape and destination, and the outbound check is
    /// clean. The call runs with no card, for this repository only.
    Covered { project: String },
}

impl OwnerApproval {
    /// Whether this session may apply and earn rules: the chat's own session, not a sub-agent's
    /// copy of it.
    fn rules_on(&self) -> bool {
        !self.rules_off
    }
}

/// The rules' say on one call that is about to ask. `no_cover` is true when a rule may not cover
/// the call whatever it says (the push tripwire: a chat that read from a cloud account does not
/// push unasked; a read-only session; a call the policy puts to the owner), so it asks, and its
/// card is still remembered.
pub(super) async fn consult(
    approval: &OwnerApproval,
    taint: &TaintTracker,
    tool: &str,
    args: &Value,
    no_cover: bool,
) -> Consulted {
    // Nobody to ask, or a turn nobody typed: no rule applies and none is earned. A driver turn
    // steers a helper; a sub-agent's session has `rules_off`.
    if tool != host_run::TOOL {
        return Consulted::Asks;
    }
    // Whatever an earlier call of this turn left for this key is stale from here on.
    let card_key = approval.key(tool, args, None);
    approval.forget_pending(&card_key);
    if !approval.rules_on() || taint.is_unattended() || taint.is_driver_turn() {
        return Consulted::Asks;
    }
    let Some(candidate) = rule::candidate(args) else {
        consult_kind(approval, taint, args, card_key);
        return Consulted::Asks;
    };
    // The project and the verdict come from the computer. If it cannot say, the call asks.
    let Some((Some(project), verdict)) = outbound::check_rule_push(args).await else {
        return Consulted::Asks;
    };
    let key = RuleKey::new(
        &project,
        rule::TOOL,
        rule::SHAPE,
        &rule::destination(&project, &candidate.branch),
    );
    let now = chrono::Utc::now().timestamp();
    let clear = matches!(verdict, outbound::Verdict::Clear(_));
    if clear && !no_cover {
        match approval_rules::use_rule(&approval.db, &key, now) {
            Ok(true) => {
                // The tool asks the store once more right before it pushes.
                let (db, key) = (approval.db.clone(), key.clone());
                rule::vouch(args, move || {
                    approval_rules::covers(&db, &key, chrono::Utc::now().timestamp())
                        .unwrap_or(false)
                });
                return Consulted::Covered { project };
            }
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(%e, "owner approval: reading the rules failed; asking");
                return Consulted::Asks;
            }
        }
    }
    // Asking. Remember what this card is about. Only a call the check cleared, in a chat that
    // read no outside text, and a turn the owner typed, counts toward a rule; a decline still
    // removes one, whatever the card said.
    let countable = clear && !taint.is_hard_tainted() && !taint.is_not_typed();
    let offered = countable
        && approval_rules::approvals(&approval.db, &key)
            .map(|n| n >= APPROVALS_FOR_OFFER)
            .unwrap_or_else(|e| {
                tracing::warn!(%e, "owner approval: reading the rule counts failed; no offer");
                false
            });
    approval.hold_pending(
        card_key,
        Pending {
            key,
            countable,
            offered,
        },
    );
    Consulted::Asks
}

/// A standing rule for one listed local kind of command in one folder on one computer, found
/// covering a call. Only this module reads the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindRule(RuleKey);

/// The rule that covers this `host_run` call as a listed kind in its folder, if there is one. A
/// call that is not a listed kind, and a store that cannot be read, have none.
pub fn kind_rule_covering(db: &hq_db::Database, args: &Value) -> Option<KindRule> {
    let kind = rule::kind_candidate(args)?;
    let key = RuleKey::new(&kind.project(), rule::TOOL, rule::KIND_SHAPE, &kind.label);
    approval_rules::covers(db, &key, chrono::Utc::now().timestamp())
        .unwrap_or_else(|e| {
            tracing::warn!(%e, "owner approval: reading the rules failed");
            false
        })
        .then_some(KindRule(key))
}

/// A call ran under `rule`: count the use and move its end forward (until the owner kept it).
pub fn note_kind_rule_use(db: &hq_db::Database, rule: &KindRule) {
    if let Err(e) = approval_rules::use_rule(db, &rule.0, chrono::Utc::now().timestamp()) {
        tracing::warn!(%e, "owner approval: counting a rule use failed");
    }
}

/// A listed local kind of command (`git commit` and three more) in one folder on one computer: the
/// card remembers what it is about so the owner's answer can count it. Nothing is covered here:
/// a rule that covers the kind is read by `OwnerApproval::command_cover`, next to the chat's own
/// command allow, with the same bounds. Only a turn the owner typed, in a chat that read no
/// outside text, counts.
fn consult_kind(approval: &OwnerApproval, taint: &TaintTracker, args: &Value, card_key: String) {
    let Some(kind) = rule::kind_candidate(args) else {
        return;
    };
    let key = RuleKey::new(&kind.project(), rule::TOOL, rule::KIND_SHAPE, &kind.label);
    let countable = !taint.is_hard_tainted() && !taint.is_not_typed();
    let offered = countable
        && approval_rules::approvals(&approval.db, &key)
            .map(|n| n >= APPROVALS_FOR_OFFER)
            .unwrap_or_else(|e| {
                tracing::warn!(%e, "owner approval: reading the rule counts failed; no offer");
                false
            });
    approval.hold_pending(
        card_key,
        Pending {
            key,
            countable,
            offered,
        },
    );
}

impl OwnerApproval {
    fn forget_pending(&self, card_key: &str) {
        if let Ok(mut all) = self.pending_rule.lock() {
            all.remove(card_key);
        }
    }

    fn hold_pending(&self, card_key: String, pending: Pending) {
        if let Ok(mut all) = self.pending_rule.lock() {
            all.insert(card_key, pending);
        }
    }

    /// The card for `card_key` was made as inbox item `item_id`: what this turn read for it is now
    /// that item's candidate. No candidate means no offer, no count and a decline that retires
    /// by what the card says (`approval_rules::on_decline`). Failing to write leaves none.
    pub(super) fn bind_candidate(&self, card_key: &str, item_id: &str) {
        let pending = self
            .pending_rule
            .lock()
            .ok()
            .and_then(|mut all| all.remove(card_key));
        let Some(p) = pending else { return };
        let now = chrono::Utc::now().timestamp();
        if let Err(e) =
            approval_rules::put_candidate(&self.db, item_id, &p.key, p.countable, p.offered, now)
        {
            tracing::warn!(%e, "owner approval: remembering a card's rule candidate failed");
        }
    }
}
