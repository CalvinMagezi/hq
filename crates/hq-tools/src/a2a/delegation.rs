//! What a delegator asks for: the work, and which agent, model and role should do it.

use anyhow::{Result, bail};
use serde_json::Value;

use super::contract::{self, Contract};
use super::{SPAWN_TITLE_CHARS, sanitize};
use crate::harness_session::Purpose;
use crate::harness_session::weight::{self, Signals, Weight, Work};
use hq_tool_api::util::arg_str;

/// What a delegator asks for: the work, and which agent, model and role should do it.
#[derive(Debug, Clone, Default)]
pub struct Delegation {
    pub title: String,
    pub description: String,
    /// Empty means the delegator's own agent.
    pub harness: String,
    pub model: Option<String>,
    pub purpose: Option<Purpose>,
    /// A worktree of its own: `true` is a branch named for its sub-task.
    pub worktree: DelegatedTree,
    /// Paths it writes to in the delegator's folder.
    pub owns: Vec<String>,
    /// The command policy it runs under: no wider than the delegator's.
    pub policy: Option<String>,
    /// What it is to achieve, how that is checked, what to read first, where the result lands.
    pub contract: Contract,
    /// The delegator asked to hear once, when its whole team has settled, instead of once per
    /// finished turn of each worker (`report: "when_settled"`).
    pub report_when_settled: bool,
    /// The role it was asked to be, with the fields the role filled in (`role` argument).
    pub role: Option<super::role::RoleUse>,
    /// Fold its finished work into the team's one integration branch (`team_branch`).
    pub integrate: bool,
    /// How demanding the caller said the work is; otherwise judged from the brief.
    pub weight: Option<Weight>,
}

/// Where a delegated session writes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DelegatedTree {
    /// In the delegator's folder.
    #[default]
    Shared,
    /// A worktree on a branch named for its sub-task (`hq/<task id>`).
    ForTask,
    /// A worktree on the branch or commit the delegator named.
    Base(crate::agent_host::WorktreeBase),
}

impl DelegatedTree {
    fn from_args(args: &Value) -> Result<Self> {
        match args.get("worktree") {
            None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(Self::Shared),
            Some(Value::Bool(true)) => Ok(Self::ForTask),
            Some(_) => Ok(crate::harness_session::checkout::parse_worktree(args)?
                .map_or(Self::Shared, Self::Base)),
        }
    }

    fn is_detached(&self) -> bool {
        matches!(
            self,
            Self::Base(crate::agent_host::WorktreeBase::Detached(_))
        )
    }

    pub(super) fn base(&self, task_display_id: &str) -> Option<crate::agent_host::WorktreeBase> {
        match self {
            Self::Shared => None,
            Self::ForTask => Some(crate::agent_host::WorktreeBase::Branch {
                name: format!("hq/{}", task_display_id.to_lowercase()),
                from: None,
            }),
            Self::Base(b) => Some(b.clone()),
        }
    }
}

impl Delegation {
    pub fn from_args(args: &Value) -> Result<Self> {
        Self::from_args_with(args, None)
    }

    /// As [`Self::from_args`], reading roles from `roles` instead of the owner's vault (tests).
    pub fn from_args_with(args: &Value, roles: Option<&crate::roles::Catalogue>) -> Result<Self> {
        let mut request = Self {
            title: sanitize(&arg_str(args, "title"))
                .chars()
                .take(SPAWN_TITLE_CHARS)
                .collect(),
            description: sanitize(&arg_str(args, "description")),
            harness: arg_str(args, "harness").trim().to_string(),
            model: Some(arg_str(args, "model").trim().to_string()).filter(|m| !m.is_empty()),
            purpose: Purpose::parse_opt(args.get("purpose").and_then(Value::as_str))?,
            worktree: DelegatedTree::from_args(args)?,
            owns: crate::harness_session::checkout::parse_owns(args)?,
            policy: crate::harness_session::policy::parse(args),
            contract: Contract::from_args(args),
            report_when_settled: report_when_settled(args)?,
            role: None,
            integrate: args.get("integrate").and_then(Value::as_bool) == Some(true),
            weight: args
                .get("weight")
                .and_then(Value::as_str)
                .and_then(Weight::parse),
        };
        if request.title.trim().is_empty() || request.description.trim().is_empty() {
            bail!("a delegation needs a title and a description");
        }
        if !request.contract.is_checkable(&request.description) {
            bail!(contract::REFUSAL);
        }
        let role = arg_str(args, "role");
        if !role.trim().is_empty() {
            super::role::apply(&mut request, role.trim(), roles)?;
        }
        if request.integrate && request.worktree.is_detached() {
            bail!("integrate needs the worker on a branch, not a detached checkout");
        }
        Ok(request)
    }

    /// How heavy the work is, judged as a start from chat is, so a large piece handed on goes to an
    /// agent trusted with it.
    pub(super) fn work(&self) -> Work {
        let criteria: usize = self
            .contract
            .done_criteria
            .iter()
            .map(|c| c.chars().count())
            .sum();
        weight::assess(&Signals {
            purpose: self.purpose,
            hint: self.weight,
            brief_chars: self.description.chars().count() + criteria,
            owns: self.owns.len(),
            review: None,
        })
    }
}

/// `report: "when_settled"` opts the team into one message at the end; `"each_turn"` or nothing
/// keeps a message per finished turn.
fn report_when_settled(args: &Value) -> Result<bool> {
    match arg_str(args, "report").trim() {
        "" | "each_turn" => Ok(false),
        "when_settled" => Ok(true),
        other => bail!("report must be \"when_settled\" or \"each_turn\", not \"{other}\""),
    }
}
