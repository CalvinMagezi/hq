//! `agent_delegate { role }`: the role catalogue (`crate::roles`) chooses what the caller left
//! open. Anything the caller named wins over the role: the role fills in the purpose, command
//! policy, preferred agent and model, and puts its brief in front of the work. It never widens
//! anything: the policy still may not be wider than the delegator's, and the agent still has to
//! be one the delegator may start.

use anyhow::{Result, bail};
use serde_json::{Value, json};

use super::delegation::Delegation;
use crate::harness_session::Purpose;
use crate::roles::{Catalogue, Role};

/// The role a delegation was made with, and what it decided.
#[derive(Debug, Clone)]
pub struct RoleUse {
    pub role: Role,
    /// The fields the role filled in because the caller did not name them.
    pub filled: Vec<&'static str>,
    /// What happened to its lane and model preferences, for the reply.
    pub notes: Vec<String>,
}

impl RoleUse {
    pub fn to_json(&self) -> Value {
        json!({
            "name": self.role.name,
            "from": self.role.source.as_str(),
            "filled": self.filled,
            "notes": self.notes,
        })
    }
}

fn catalogue() -> Catalogue {
    hq_core::config::HqConfig::load()
        .map(|c| Catalogue::load(&c.vault_path))
        .unwrap_or_else(|_| Catalogue::builtin())
}

/// Fills the open fields of `request` from the role `name`. Refused when the role only reads and
/// the request asks it to write.
pub(super) fn apply(request: &mut Delegation, name: &str, roles: Option<&Catalogue>) -> Result<()> {
    let loaded;
    let cat = match roles {
        Some(c) => c,
        None => {
            loaded = catalogue();
            &loaded
        }
    };
    let role = cat.get(name)?.clone();
    if !role.writer {
        if !request.owns.is_empty() {
            bail!(
                "role \"{}\" only reads, so it cannot own paths; use a role that writes (one of: {}) or drop owns",
                role.name,
                writers(cat)
            );
        }
        if request.purpose == Some(Purpose::Code) {
            bail!(
                "role \"{}\" only reads, so its purpose cannot be code; use a role that writes (one of: {})",
                role.name,
                writers(cat)
            );
        }
    }
    let mut filled = Vec::new();
    if request.purpose.is_none() {
        request.purpose = Some(role.purpose);
        filled.push("purpose");
    }
    if request.policy.is_none() && role.policy.is_some() {
        request.policy.clone_from(&role.policy);
        filled.push("policy");
    }
    request.description = format!(
        "{}\n\n## Your role: {}\n{}",
        request.description.trim_end(),
        role.name,
        role.brief
    );
    filled.push("brief");
    request.role = Some(RoleUse {
        role,
        filled,
        notes: Vec::new(),
    });
    Ok(())
}

fn writers(cat: &Catalogue) -> String {
    cat.roles()
        .iter()
        .filter(|r| r.writer)
        .map(|r| r.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The agent the role prefers, when the caller named none: the first of its lanes the delegator
/// may start (its own agent, or one the owner opened to teams). `None` leaves the choice to the
/// caller's default.
pub(super) fn preferred_lane(
    request: &mut Delegation,
    own: &str,
    opened: &[String],
) -> Option<String> {
    let used = request.role.as_mut()?;
    if used.role.lanes.is_empty() {
        return None;
    }
    let same = |a: &str, b: &str| {
        hq_core::harness_alias::canonical_name(a) == hq_core::harness_alias::canonical_name(b)
    };
    let found = used
        .role
        .lanes
        .iter()
        .find(|l| same(l, own) || opened.iter().any(|o| same(o, l)))
        .cloned();
    match &found {
        Some(_) => used.filled.push("harness"),
        None => used.notes.push(format!(
            "none of the role's agents ({}) is one this team may start, so the usual choice was used",
            used.role.lanes.join(", ")
        )),
    }
    found
}

/// The role's model for `lane`, when the caller named none and the agent accepts it.
pub(super) fn model_for_lane(request: &mut Delegation, lane: &str) {
    if request.model.is_some() {
        return;
    }
    let Some(used) = request.role.as_mut() else {
        return;
    };
    let Some(model) = used.role.model_for(lane).map(str::to_string) else {
        return;
    };
    let ok = crate::harness_session::resolve(lane)
        .and_then(|h| h.with_model(Some(&model)))
        .is_ok();
    if ok {
        used.filled.push("model");
        request.model = Some(model);
    } else {
        used.notes.push(format!(
            "the role's model {model} is not one {lane} accepts, so it ran on its own default"
        ));
    }
}

/// A read-only role's policy that the delegator may not start (a lead on a policy the role's is
/// not within) falls back to `verifier`, which allows no command at all and so is within any.
/// Only a policy the role chose is changed: one the caller named is the caller's to get right,
/// and a role that writes keeps its own, so the start's own error names it.
pub(super) fn fit_policy(
    db: &std::sync::Arc<hq_db::Database>,
    request: &mut Delegation,
    parent: &str,
) {
    use hq_core::command_policy as cp;
    let Some(used) = request.role.as_mut() else {
        return;
    };
    if used.role.writer || !used.filled.contains(&"policy") {
        return;
    }
    let (Some(name), Some(theirs)) = (
        request.policy.clone(),
        crate::harness_session::policy::of(db, parent),
    ) else {
        return;
    };
    let configured = crate::harness_session::agent_host_config().command_policies;
    let within =
        |n: &str| matches!(cp::resolve(n, &configured), Ok(Some(p)) if p.no_wider_than(&theirs));
    if within(&name) || !within(cp::VERIFIER) {
        return;
    }
    used.notes.push(format!(
        "the role's '{name}' command policy is wider than the delegator's '{}', so it runs under '{}', which allows no command",
        theirs.name,
        cp::VERIFIER
    ));
    request.policy = Some(cp::VERIFIER.to_string());
}
