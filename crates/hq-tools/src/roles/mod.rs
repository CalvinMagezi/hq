//! One role catalogue for helpers (audit 2026-12-19, finding 48 and 7.6).
//!
//! HQ named what a helper is for in five places: `SubagentType` (in-process sub-agents), `Purpose`
//! (harness sessions), command policies, the agent-definition verticals and the stack names. A role
//! is the one record they all map to: what the helper is for, the command policy it runs under,
//! whether it writes, which agents to prefer (in order) and the model each of them runs, and a
//! short brief that goes in front of the work.
//!
//! Roles ship in code, so a fresh install has them. The owner changes one, or adds one, with a file
//! `Agents/<role>.md` in the vault (front matter below, the body is the brief). A file with the name
//! of a built-in role replaces it. A file that does not parse is reported when its role is asked
//! for and never replaced silently by the built-in.
//!
//! ```text
//! ---
//! summary: Reads a lot, writes one note.
//! purpose: research          # code | review | research | monitor | general
//! policy: reviewer           # a command policy name; unset means the purpose's default
//! writer: false              # a role that does not write may not be given `owns`
//! lanes: [claude, codex]     # agents, most preferred first
//! models: { claude: sonnet } # per agent; a model is never carried to another agent
//! aliases: [scout]
//! ---
//! The brief: what this role does and how it reports.
//! ```

mod builtin;
pub mod gate;
pub mod templates;

use anyhow::{Result, bail};
use hq_core::types::SubagentType;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

use crate::harness_session::Purpose;

pub use builtin::builtin_roles;

/// The folder under the vault where the owner's role files live.
pub const FOLDER: &str = "Agents";

/// Where a role came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Builtin,
    Vault,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Builtin => "builtin",
            Source::Vault => "vault",
        }
    }
}

/// What a helper is for.
#[derive(Debug, Clone, PartialEq)]
pub struct Role {
    pub name: String,
    pub summary: String,
    pub purpose: Purpose,
    /// A command policy name; `None` leaves the choice to the purpose's default.
    pub policy: Option<String>,
    /// False for a role that only reads: it may not be given paths to own.
    pub writer: bool,
    /// Agents in order of preference. Empty leaves the choice to HQ's routing.
    pub lanes: Vec<String>,
    /// The model to run on each agent, by agent name.
    pub models: BTreeMap<String, String>,
    pub aliases: Vec<String>,
    /// Goes in front of the work, so the helper knows what its role expects of it.
    pub brief: String,
    pub source: Source,
}

impl Role {
    /// Whether `name` is this role's name or one of its aliases.
    pub fn answers_to(&self, name: &str) -> bool {
        let wanted = norm(name);
        norm(&self.name) == wanted || self.aliases.iter().any(|a| norm(a) == wanted)
    }

    /// The model this role runs on `lane`, if it names one.
    pub fn model_for(&self, lane: &str) -> Option<&str> {
        let want = hq_core::harness_alias::canonical_name(lane);
        self.models
            .iter()
            .find(|(k, _)| hq_core::harness_alias::canonical_name(k) == want)
            .map(|(_, v)| v.as_str())
    }
}

fn norm(text: &str) -> String {
    text.trim().to_ascii_lowercase()
}

#[derive(Deserialize, Default)]
struct Front {
    #[serde(default)]
    summary: String,
    #[serde(default)]
    purpose: Option<String>,
    #[serde(default)]
    policy: Option<String>,
    #[serde(default)]
    writer: Option<bool>,
    #[serde(default)]
    lanes: Vec<String>,
    #[serde(default)]
    models: BTreeMap<String, String>,
    #[serde(default)]
    aliases: Vec<String>,
}

/// Splits a note into its front matter and body. A file without front matter has an empty one.
pub(crate) fn split_front(raw: &str) -> Result<(serde_yaml::Value, String)> {
    let matter = gray_matter::Matter::<hq_vault::frontmatter::NoteYaml>::new();
    let parsed = matter.parse(raw);
    let front = match &parsed.data {
        Some(pod @ gray_matter::Pod::Hash(_)) => hq_vault::frontmatter::pod_to_yaml_value(pod),
        _ => serde_yaml::Value::Mapping(serde_yaml::Mapping::new()),
    };
    Ok((front, parsed.content.trim().to_string()))
}

/// Reads one role file. `name` is the file's name without `.md`.
pub fn parse_role(name: &str, raw: &str) -> Result<Role> {
    let (front, body) = split_front(raw)?;
    let front: Front =
        serde_yaml::from_value(front).map_err(|e| anyhow::anyhow!("front matter: {e}"))?;
    let purpose = Purpose::parse_opt(front.purpose.as_deref())?.unwrap_or(Purpose::General);
    let writer = front
        .writer
        .unwrap_or(matches!(purpose, Purpose::Code | Purpose::General));
    let lanes: Vec<String> = front
        .lanes
        .iter()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if body.is_empty() {
        bail!("it has no brief: write what the role does under the front matter");
    }
    Ok(Role {
        name: norm(name),
        summary: front.summary.trim().to_string(),
        purpose,
        policy: front
            .policy
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty()),
        writer,
        lanes,
        models: front.models,
        aliases: front
            .aliases
            .iter()
            .map(|a| norm(a))
            .filter(|a| !a.is_empty())
            .collect(),
        brief: body,
        source: Source::Vault,
    })
}

/// The roles in force: the built-ins, with the owner's files laid over them.
#[derive(Debug, Clone)]
pub struct Catalogue {
    roles: Vec<Role>,
    /// Role files that did not parse: the file's role name and why.
    broken: Vec<(String, String)>,
}

impl Catalogue {
    /// Built-ins only.
    pub fn builtin() -> Self {
        Self {
            roles: builtin_roles(),
            broken: Vec::new(),
        }
    }

    /// The built-ins with `<vault>/Agents/<role>.md` laid over them. A missing folder is the
    /// built-ins alone.
    pub fn load(vault: &Path) -> Self {
        let mut cat = Self::builtin();
        let Ok(entries) = std::fs::read_dir(vault.join(FOLDER)) else {
            return cat;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() || path.extension().is_none_or(|e| e != "md") {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let read = std::fs::read_to_string(&path)
                .map_err(|e| anyhow::anyhow!("{e}"))
                .and_then(|raw| parse_role(name, &raw));
            match read {
                Ok(role) => {
                    cat.roles.retain(|r| r.name != role.name);
                    cat.roles.push(role);
                }
                Err(e) => cat.broken.push((norm(name), e.to_string())),
            }
        }
        cat.roles.sort_by(|a, b| a.name.cmp(&b.name));
        cat
    }

    pub fn roles(&self) -> &[Role] {
        &self.roles
    }

    pub fn names(&self) -> Vec<&str> {
        self.roles.iter().map(|r| r.name.as_str()).collect()
    }

    /// The role `name` asks for, by its name or an alias.
    pub fn get(&self, name: &str) -> Result<&Role> {
        let wanted = norm(name);
        if let Some((_, why)) = self.broken.iter().find(|(n, _)| *n == wanted) {
            bail!(
                "the role file {FOLDER}/{wanted}.md does not parse ({why}), so role \"{wanted}\" is not used; fix the file or leave role out"
            );
        }
        // A name beats an alias, so an owner's role named like another's alias still wins.
        self.roles
            .iter()
            .find(|r| norm(&r.name) == wanted)
            .or_else(|| self.roles.iter().find(|r| r.answers_to(&wanted)))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "unknown role \"{}\" (one of: {})",
                    name.trim(),
                    self.names().join(", ")
                )
            })
    }
}

// The vocabularies HQ already has, mapped to a role. Each `match` names every case, so a new
// `SubagentType` or `Purpose` does not compile until it says which role it is.

/// The role an in-process sub-agent type is. `General` is no role: it is the default, with every tool.
pub fn for_subagent_type(kind: &SubagentType) -> Option<&'static str> {
    match kind {
        SubagentType::General => None,
        SubagentType::Explorer => Some("explorer"),
        SubagentType::Planner => Some("planner"),
        SubagentType::Verifier => Some("verifier"),
        SubagentType::Coder => Some("builder"),
        SubagentType::Custom(_) => None,
    }
}

/// The role a harness session's purpose usually means.
pub fn for_purpose(purpose: Purpose) -> Option<&'static str> {
    match purpose {
        Purpose::Code => Some("builder"),
        Purpose::Review => Some("reviewer"),
        Purpose::Research => Some("explorer"),
        Purpose::Monitor | Purpose::General => None,
    }
}

/// The role an agent-definition vertical (the folder under `Agents/`) usually means.
pub fn for_vertical(vertical: &str) -> Option<&'static str> {
    match norm(vertical).as_str() {
        "engineering" => Some("builder"),
        "qa" => Some("verifier"),
        "research" => Some("explorer"),
        "content" => Some("writer"),
        _ => None,
    }
}

/// The role a command policy name is for.
pub fn for_policy(policy: &str) -> Option<&'static str> {
    match norm(policy).as_str() {
        hq_core::command_policy::BUILDER => Some("builder"),
        hq_core::command_policy::REVIEWER => Some("reviewer"),
        hq_core::command_policy::VERIFIER => Some("verifier"),
        hq_core::command_policy::READER => Some("explorer"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
