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

use hq_db::approval_rules::{self, APPROVALS_FOR_OFFER, RuleKey};
use hq_tools::host_run::{self, outbound, rule};
use serde_json::Value;

use super::{OwnerApproval, TaintTracker};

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
    if tool != host_run::TOOL
        || !approval.rules_on()
        || taint.is_unattended()
        || taint.is_driver_turn()
    {
        return Consulted::Asks;
    }
    let Some(candidate) = rule::candidate(args) else {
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
            Ok(true) => return Consulted::Covered { project },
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
    let card_key = approval.key(tool, args, None);
    if let Err(e) =
        approval_rules::put_candidate(&approval.db, &card_key, &key, countable, offered, now)
    {
        tracing::warn!(%e, "owner approval: remembering a card's rule candidate failed");
    }
    Consulted::Asks
}
