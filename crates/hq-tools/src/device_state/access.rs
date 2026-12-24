//! Who may read a machine's state, and the card an outside agent needs for it
//! (`docs/plans/host-state-tools.md`, slice S5).
//!
//! The owner's own chat, a paired device and the full key read with no card. Every other caller (an
//! agent's own key, a claude.ai connection, a scoped key) reads only what the owner approved on a
//! request card: the first ask files the card and answers `denied`, and once the owner approves,
//! the next ask turns that signed approval into a grant for one hour (`hq_db::machine_grants`).
//! Every ask by such a caller leaves an audit row, allowed or not. The card is built from the
//! cleaned actor id and the registry's own machine names, never from text the caller sent.

use chrono::Utc;
use hq_db::machine_grants::{self, ALL, Audit, Grant, Tier};
use hq_db::machines::Machine;
use hq_db::{Database, actors, approval_requests, value_items};
use serde_json::{Value, json};
use value_items::RequestState;

use super::{Ask, MAX_MACHINES, resolve};
use hq_core::types::{ValueItem, ValueKind};

const SOURCE: &str = "machine-read";
const KEY_PREFIX: &str = "machine-read:";
const KEY_SEP: char = '\u{1f}';
/// What an approved card is good for.
pub const GRANT_TTL_SECS: i64 = 60 * 60;
/// How long a card, and a decline, lasts.
const REQUEST_TTL_HOURS: i64 = 24;
/// Cards one caller may have waiting at once.
const MAX_WAITING_PER_CALLER: i64 = 3;
/// Longest machine name put on a card.
const MAX_NAME_CHARS: usize = 40;

/// Who is asking.
#[derive(Debug, PartialEq, Eq)]
pub enum Caller {
    /// The owner's chat, a paired device or the full key: no card.
    Owner,
    /// Anyone else, by actor id.
    Outside(String),
}

/// Reads the actor the transport set. A call with no actor is the owner's own chat (a native
/// session carries none); a caller cannot supply one, the gateway drops its copy.
pub fn classify(args: &Value) -> Caller {
    let Some(actor) = args.get(actors::ACTOR_ARG).and_then(Value::as_str) else {
        return Caller::Owner;
    };
    match actors::kind_of(actor) {
        Some(actors::Kind::OwnerDevice) => Caller::Owner,
        Some(actors::Kind::Env) if actor == actors::env("full") => Caller::Owner,
        // A helper, a connector, an agent key, a scoped key, or text that is no actor id at all.
        _ => Caller::Outside(actor.to_string()),
    }
}

/// What an outside caller's ask comes to.
#[derive(Debug, PartialEq)]
pub enum Decision {
    /// Allowed: answer with these groups.
    Allowed(Vec<&'static str>),
    /// Refused, with the answer to give.
    Denied(Value),
}

fn denied(request: &str, why: &str) -> Value {
    json!({ "status": "denied", "needs": "owner", "request": request, "why": why })
}

fn display(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect()
}

/// The tier an ask needs.
fn needed(groups: &[&str]) -> Tier {
    if groups.iter().all(|g| Tier::Basic.groups().contains(g)) {
        Tier::Basic
    } else {
        Tier::Detail
    }
}

fn covered(grants: &[Grant], machine: &str, tier: Tier) -> bool {
    grants
        .iter()
        .any(|g| g.covers(machine) && (g.tier == Tier::Detail || tier == Tier::Basic))
}

fn key_for(actor: &str, machine: &str, tier: Tier) -> String {
    format!(
        "{KEY_PREFIX}{actor}{KEY_SEP}{machine}{KEY_SEP}{}",
        tier.word()
    )
}

fn audit(db: &Database, actor: &str, machine: &str, groups: &[&str], fresh: bool, outcome: &str) {
    let row = Audit {
        at: Utc::now().timestamp(),
        actor: actors::kind_of(actor)
            .map(|_| actor.chars().take(80).collect())
            .unwrap_or_else(|| "unknown".into()),
        machine: machine.chars().take(MAX_NAME_CHARS).collect(),
        groups: groups.join(","),
        fresh,
        outcome: outcome.into(),
    };
    if let Err(e) = machine_grants::record_audit(db, &row) {
        tracing::warn!(error = %e, "could not record a machine read");
    }
}

/// Decides one outside ask. `all` is the registry now.
pub fn authorize(db: &Database, actor: &str, ask: &Ask, all: &[Machine]) -> Decision {
    let now = Utc::now().timestamp();
    let tier = needed(&ask.groups);
    // The machine the grant has to cover: one of the registry's own ids, or every machine.
    let target = match ask.host.as_deref() {
        Some("all") => ALL.to_string(),
        Some(want) => match resolve(all, want) {
            Ok(m) => m.id.clone(),
            Err(_) => {
                audit(
                    db,
                    actor,
                    "unknown",
                    &ask.groups,
                    ask.fresh,
                    "unknown_machine",
                );
                return Decision::Denied(json!({
                    "status": "unknown_machine",
                    "why": "HQ has no reading for that machine, or more than one machine matches.",
                }));
            }
        },
        None => super::this_device(crate::machines::on_phone_hub()).to_string(),
    };
    let grants = machine_grants::active_for(db, actor, now).unwrap_or_default();
    if covered(&grants, &target, tier) {
        audit(db, actor, &target, &ask.groups, ask.fresh, "allowed");
        return Decision::Allowed(ask.groups.clone());
    }
    // A card the owner has just approved becomes a grant now.
    let key = key_for(actor, &target, tier);
    if spend_approval(db, &key) {
        let machines = [target.clone()];
        if machine_grants::grant(db, actor, &machines, tier, now, GRANT_TTL_SECS).is_ok() {
            audit(db, actor, &target, &ask.groups, ask.fresh, "allowed");
            return Decision::Allowed(ask.groups.clone());
        }
    }
    let outcome = if grants.is_empty() {
        "no_grant"
    } else {
        "not_covered"
    };
    audit(db, actor, &target, &ask.groups, ask.fresh, outcome);
    Decision::Denied(refusal(db, &key, || {
        file_request(db, actor, &target, tier, all)
    }))
}

/// The answer to an ask that has no approval: what the card for `key` stands at, filing it when
/// none is open.
fn refusal(db: &Database, key: &str, file: impl FnOnce() -> Result<(), String>) -> Value {
    let state = match value_items::latest_engagement_by_dedup(db, key) {
        Ok(latest) => RequestState::from_latest(latest, chrono::Utc::now()),
        Err(_) => return denied("unavailable", "The request could not be checked."),
    };
    match state {
        RequestState::Declined => denied(
            "declined",
            "The owner declined this. Do not ask again; ask the owner what they want instead.",
        ),
        RequestState::Wait => denied(
            "waiting",
            "A request is already waiting for the owner. Ask again after they answer.",
        ),
        RequestState::Ask => match file() {
            Ok(()) => denied(
                "filed",
                "The owner has been asked. Ask again after they approve.",
            ),
            Err(why) => denied("not_filed", &why),
        },
    }
}

const APPS_KEY_PREFIX: &str = "machine-apps:";

/// An app list is asked about each time: a signed approval is spent on the one ask that follows
/// and makes no grant. `Ok` means this ask may be answered.
pub fn authorize_apps(
    db: &Database,
    actor: &str,
    machine: &Machine,
    kind: &str,
) -> Result<(), Value> {
    let key = format!(
        "{APPS_KEY_PREFIX}{actor}{KEY_SEP}{}{KEY_SEP}{kind}",
        machine.id
    );
    let groups = format!("apps:{kind}");
    if spend_approval(db, &key) {
        audit(db, actor, &machine.id, &[groups.as_str()], false, "allowed");
        return Ok(());
    }
    audit(
        db,
        actor,
        &machine.id,
        &[groups.as_str()],
        false,
        "no_grant",
    );
    Err(refusal(db, &key, || {
        let prefix = format!("{APPS_KEY_PREFIX}{actor}{KEY_SEP}");
        let waiting = value_items::count_waiting_with_prefix(db, &prefix).unwrap_or(i64::MAX);
        if waiting >= MAX_WAITING_PER_CALLER {
            return Err("Requests from this caller are already waiting for the owner.".into());
        }
        let who = display(actor);
        let what = display(&machine.name);
        let mut item = ValueItem::new(
            SOURCE,
            ValueKind::ActionNeeded,
            format!("Let {who} see the {kind} apps on {what}?"),
            format!(
                "\"{who}\" asks for the names of the {kind} apps on {what}, once. Names only: \
                 nothing inside an app and never whether one is open now. Approving answers this \
                 one ask. Dismiss to refuse. If you did not expect this, dismiss it."
            ),
        )
        .with_dedup_key(key.clone());
        item.expires_at = Some(chrono::Utc::now() + chrono::Duration::hours(REQUEST_TTL_HOURS));
        approval_requests::file(db, &item)
            .map(|_| ())
            .map_err(|_| "The request could not be filed.".to_string())
    }))
}

/// Whether the owner has signed an approval for `key` that no call has used yet; uses it up.
fn spend_approval(db: &Database, key: &str) -> bool {
    if !value_items::is_signed_approval(db, key).unwrap_or(false) {
        return false;
    }
    let unspent = value_items::latest_engagement_by_dedup(db, key)
        .ok()
        .flatten()
        .is_some_and(|l| {
            l.engagement.as_deref() == Some("approved")
                && l.expires_at.is_none_or(|at| at > chrono::Utc::now())
        });
    unspent && value_items::consume_approval(db, key).unwrap_or(false)
}

fn file_request(
    db: &Database,
    actor: &str,
    target: &str,
    tier: Tier,
    all: &[Machine],
) -> Result<(), String> {
    let prefix = format!("{KEY_PREFIX}{actor}{KEY_SEP}");
    let waiting = value_items::count_waiting_with_prefix(db, &prefix).unwrap_or(i64::MAX);
    if waiting >= MAX_WAITING_PER_CALLER {
        return Err("Requests from this caller are already waiting for the owner.".into());
    }
    let what = if target == ALL {
        let names: Vec<String> = all
            .iter()
            .take(MAX_MACHINES)
            .map(|m| display(&m.name))
            .collect();
        format!("every machine ({})", names.join(", "))
    } else {
        all.iter()
            .find(|m| m.id == target)
            .map(|m| display(&m.name))
            .unwrap_or_else(|| display(target))
    };
    let groups = match tier {
        Tier::Basic => "battery and charger, storage, memory and network",
        Tier::Detail => {
            "battery and charger, storage, memory, network, load, heat, uptime and the helper programs installed"
        }
    };
    let who = display(actor);
    let mut item = ValueItem::new(
        SOURCE,
        ValueKind::ActionNeeded,
        format!("Let {who} see how {what} is?"),
        format!(
            "\"{who}\" asks to read the {groups} of {what} for one hour. Numbers only: no app list, \
             no file, no place. Approving lets it ask again for one hour. Dismiss to refuse. If you \
             did not expect this, dismiss it."
        ),
    )
    .with_dedup_key(key_for(actor, target, tier));
    item.expires_at = Some(chrono::Utc::now() + chrono::Duration::hours(REQUEST_TTL_HOURS));
    approval_requests::file(db, &item)
        .map(|_| ())
        .map_err(|_| "The request could not be filed.".to_string())
}

#[cfg(test)]
mod tests;
