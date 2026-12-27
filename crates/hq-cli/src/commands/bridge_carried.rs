//! What a hub sends beside the live copy because it lives in the config file and not in the vault:
//! the owner's folder privacy rules and the folders whose helpers run strict. A take-over adds them
//! to the config of the device becoming the HQ, so a move never opens a folder that was closed.
//!
//! Applying them can only narrow what may be read. Nothing here carries a grant, a key or a token.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Result, anyhow};
use hq_core::config::{EgressConfig, HqConfig, split_egress_rule};
use hq_tools::{config_edit::commit, task_lifecycle_settings::edit_config_text};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Carried {
    #[serde(default)]
    egress_rules: Vec<String>,
    #[serde(default)]
    strict_paths: Vec<String>,
}

impl Carried {
    pub(crate) fn from_config(config: &HqConfig) -> Self {
        Self {
            egress_rules: config.egress.rules.clone(),
            strict_paths: config.agent_host.sandbox.strict_paths.clone(),
        }
    }

    pub(crate) fn to_text(&self) -> Option<String> {
        serde_json::to_string(self).ok()
    }

    pub(crate) fn from_text(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }
}

/// Who may read `folder` under `rules`, or `None` when no rule covers it.
fn allowed(rules: &EgressConfig, folder: &str) -> Option<BTreeSet<String>> {
    let (_, names) = rules.rule_for(folder)?;
    Some(names.iter().map(|n| n.to_ascii_lowercase()).collect())
}

/// The rules under which a folder may be read only by someone both `own` and `theirs` allow. A
/// side with no rule for a folder sets no limit on it.
fn narrowest(own: &[String], theirs: &[String]) -> Vec<String> {
    let own = EgressConfig {
        rules: own.to_vec(),
    };
    let theirs = EgressConfig {
        rules: theirs.to_vec(),
    };
    let mut folders: Vec<String> = Vec::new();
    for line in own.rules.iter().chain(&theirs.rules) {
        let folder = split_egress_rule(line).0.to_string();
        if !folder.is_empty() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
        .iter()
        .filter_map(|folder| {
            let names = match (allowed(&own, folder), allowed(&theirs, folder)) {
                (Some(a), Some(b)) => a.intersection(&b).cloned().collect(),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => return None,
            };
            let names: Vec<String> = names.into_iter().collect();
            Some(match names.is_empty() {
                true => folder.clone(),
                false => format!("{folder} = {}", names.join(", ")),
            })
        })
        .collect()
}

fn list(items: &[String]) -> (String, serde_yaml::Value) {
    let value = serde_yaml::Value::Sequence(
        items
            .iter()
            .map(|i| serde_yaml::Value::String(i.clone()))
            .collect(),
    );
    // JSON is YAML, and quotes what a folder name may hold.
    (serde_json::to_string(items).unwrap_or_default(), value)
}

/// Adds `carried` to the config at `path`, narrowing only. Returns whether the file changed.
pub(crate) fn apply(path: &Path, carried: &Carried) -> Result<bool> {
    let config = HqConfig::load_from_path(path).unwrap_or_default();
    let mut edits: Vec<(&[&str], String, serde_yaml::Value)> = Vec::new();
    if !carried.egress_rules.is_empty() {
        let rules = narrowest(&config.egress.rules, &carried.egress_rules);
        if rules != config.egress.rules {
            let (text, value) = list(&rules);
            edits.push((&["egress", "rules"], text, value));
        }
    }
    let mut strict = config.agent_host.sandbox.strict_paths.clone();
    for folder in &carried.strict_paths {
        if !strict.contains(folder) {
            strict.push(folder.clone());
        }
    }
    if strict != config.agent_host.sandbox.strict_paths {
        let (text, value) = list(&strict);
        edits.push((&["agent_host", "sandbox", "strict_paths"], text, value));
    }
    if edits.is_empty() {
        return Ok(false);
    }
    let (content, _held) = hq_core::config::safe_write::open_for_edit(path)?;
    let text = edit_config_text(&content, &edits)?;
    commit(path, &text).map_err(|e| anyhow!("writing the config: {e}"))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| l.to_string()).collect()
    }

    #[test]
    fn a_move_never_lets_anyone_read_what_either_side_kept_from_them() {
        let own = rules(&["Notebooks/Work = anthropic, openai", "Family = local"]);
        let hubs = rules(&[
            "Notebooks/Work = anthropic",
            "Notebooks/Finances = anthropic",
            // A looser line under a folder the other side closed must not reopen it.
            "Family/Recipes = openai",
        ]);
        let merged = EgressConfig {
            rules: narrowest(&own, &hubs),
        };
        assert_eq!(
            allowed(&merged, "Notebooks/Work/plan.md").unwrap(),
            ["anthropic".to_string()].into()
        );
        assert_eq!(
            allowed(&merged, "Notebooks/Finances/x.md").unwrap(),
            ["anthropic".to_string()].into()
        );
        assert_eq!(
            allowed(&merged, "Family/Recipes/a.md").unwrap(),
            BTreeSet::new()
        );
        assert!(allowed(&merged, "Notebooks/Open/a.md").is_none());
    }

    #[test]
    fn carried_rules_reach_the_config_and_leave_the_rest_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "vault_path: /tmp/v\ndefault_model: kept\n").unwrap();
        let carried = Carried {
            egress_rules: rules(&["Finances = local", "Clients: \"A\" = anthropic"]),
            strict_paths: rules(&["~/clients/*"]),
        };
        let carried = Carried::from_text(&carried.to_text().unwrap()).unwrap();
        assert!(apply(&path, &carried).unwrap());
        let written = HqConfig::load_from_path(&path).unwrap();
        assert_eq!(written.default_model, "kept");
        assert_eq!(written.egress.rules.len(), 2);
        assert_eq!(
            written.agent_host.sandbox.strict_paths,
            rules(&["~/clients/*"])
        );
        assert!(
            !apply(&path, &carried).unwrap(),
            "a second time changes nothing"
        );
    }
}
