//! Team templates: three starting shapes for a team, each a small file the owner can edit
//! (`Agents/templates/<name>.md`, front matter below). A template names roles, not agents, so it
//! follows whatever the role catalogue says. It is a starting point the lead reads while it plans,
//! not a rule: nothing starts a team from a template by itself.
//!
//! ```text
//! ---
//! summary: When to use this shape.
//! members:
//!   - { role: explorer, up_to: 3, note: cheapest agent, read-only }
//!   - { role: writer, up_to: 1 }
//! rules: [Explorers write one note each, the writer cites them.]
//! integrate: false      # true: members work on one team branch (agent_delegate integrate)
//! fixer_rounds: 2       # most review-fix rounds, for a team that builds
//! ---
//! Free text: why this shape.
//! ```

use anyhow::{Result, bail};
use serde::Deserialize;
use std::path::Path;

use super::{Catalogue, FOLDER, Source, norm, split_front};

/// One place in a template.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Member {
    pub role: String,
    /// The most helpers in this place.
    #[serde(default = "one")]
    pub up_to: u32,
    #[serde(default)]
    pub note: String,
}

fn one() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    pub name: String,
    pub summary: String,
    pub members: Vec<Member>,
    pub rules: Vec<String>,
    /// Members build on one team branch, folded in as each reports done.
    pub integrate: bool,
    pub fixer_rounds: Option<u32>,
    pub why: String,
    pub source: Source,
}

#[derive(Deserialize, Default)]
struct Front {
    #[serde(default)]
    summary: String,
    #[serde(default)]
    members: Vec<Member>,
    #[serde(default)]
    rules: Vec<String>,
    #[serde(default)]
    integrate: bool,
    #[serde(default)]
    fixer_rounds: Option<u32>,
}

fn member(role: &str, up_to: u32, note: &str) -> Member {
    Member {
        role: role.into(),
        up_to,
        note: note.into(),
    }
}

/// The three templates that ship in code.
pub fn builtin_templates() -> Vec<Template> {
    let t = |name: &str,
             summary: &str,
             members: Vec<Member>,
             rules: &[&str],
             integrate,
             fixer_rounds,
             why: &str| Template {
        name: name.into(),
        summary: summary.into(),
        members,
        rules: rules.iter().map(|r| r.to_string()).collect(),
        integrate,
        fixer_rounds,
        why: why.into(),
        source: Source::Builtin,
    };
    vec![
        t(
            "research-squad",
            "Audits, market and technical research: several readers, one writer.",
            vec![
                member(
                    "explorer",
                    3,
                    "each takes one question, on the cheapest agent that can do it",
                ),
                member(
                    "writer",
                    1,
                    "writes the synthesis from the explorers' notes",
                ),
            ],
            &[
                "Explorers are read-only and write one result note each, in the team folder.",
                "The writer cites each note it uses by path and does not restate a finding it did not read.",
                "Run it only when the questions are independent of each other.",
            ],
            false,
            None,
            "Reading is the part that parallelises. Writing is one pair of hands, so the synthesis stays with one helper.",
        ),
        t(
            "build-pair",
            "One change in one repository: a builder, then a reviewer with fresh eyes.",
            vec![
                member("builder", 1, "owns the branch"),
                member(
                    "reviewer",
                    1,
                    "starts without the builder's history, on a different agent when one is free",
                ),
                member(
                    "fixer",
                    1,
                    "only if the review finds something; at most the round cap",
                ),
            ],
            &[
                "The reviewer reads the diff and the contract, not the builder's notes.",
                "Review-and-fix rounds stop at the cap; after that the lead asks the owner.",
            ],
            false,
            Some(2),
            "The pipeline already runs this way. The template puts it inside the team tree.",
        ),
        t(
            "feature-team",
            "A feature that splits into parts in one repository: builders on separate paths, one reviewer, one verifier.",
            vec![
                member("builder", 3, "each owns paths that no other builder owns"),
                member("reviewer", 1, "reads the folded team branch"),
                member("verifier", 1, "checks the whole against the done criteria"),
            ],
            &[
                "Builders work on one team branch (integrate); the lead publishes it once, as one pull request.",
                "Two builders with overlapping owns paths are one builder's job: merge the parts or run them in order.",
                "The verifier sees the contract and the result, not how it was made.",
            ],
            true,
            Some(2),
            "Parts that touch different files can be built at once. The branch and the single pull request keep the result reviewable.",
        ),
    ]
}

/// Reads one template file. `name` is the file name without `.md`.
pub fn parse_template(name: &str, raw: &str) -> Result<Template> {
    let (front, body) = split_front(raw)?;
    let front: Front =
        serde_yaml::from_value(front).map_err(|e| anyhow::anyhow!("front matter: {e}"))?;
    if front.members.is_empty() {
        bail!("it names no members");
    }
    if front.members.iter().any(|m| m.up_to == 0) {
        bail!("a member with up_to 0 is no member");
    }
    Ok(Template {
        name: norm(name),
        summary: front.summary.trim().to_string(),
        members: front.members,
        rules: front.rules,
        integrate: front.integrate,
        fixer_rounds: front.fixer_rounds,
        why: body,
        source: Source::Vault,
    })
}

/// The templates in force, with the owner's files laid over the built-ins, and any file that did
/// not parse as `(name, why)`.
pub fn load(vault: &Path) -> (Vec<Template>, Vec<(String, String)>) {
    let mut all = builtin_templates();
    let mut broken = Vec::new();
    if let Ok(entries) = std::fs::read_dir(vault.join(FOLDER).join("templates")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() || path.extension().is_none_or(|e| e != "md") {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            match std::fs::read_to_string(&path)
                .map_err(|e| anyhow::anyhow!("{e}"))
                .and_then(|raw| parse_template(name, &raw))
            {
                Ok(t) => {
                    all.retain(|b| b.name != t.name);
                    all.push(t);
                }
                Err(e) => broken.push((norm(name), e.to_string())),
            }
        }
    }
    all.sort_by(|a, b| a.name.cmp(&b.name));
    (all, broken)
}

impl Template {
    /// What is wrong with this template against the catalogue: a member whose role is unknown.
    pub fn problems(&self, roles: &Catalogue) -> Vec<String> {
        self.members
            .iter()
            .filter_map(|m| {
                roles
                    .get(&m.role)
                    .err()
                    .map(|e| format!("member role \"{}\": {e}", m.role))
            })
            .collect()
    }

    /// The most helpers the template can hold at once.
    pub fn most_helpers(&self) -> u32 {
        self.members.iter().map(|m| m.up_to).sum()
    }

    /// A `plan.md` to fill in: the lead writes it into the team folder before it delegates.
    pub fn plan_skeleton(&self, goal: &str) -> String {
        let mut out = format!(
            "# Team plan: {}\n\nTemplate: {}\n\n",
            goal.trim(),
            self.name
        );
        out.push_str("## Done criteria\n\n- (what is checked, one line each)\n\n## Members\n\n");
        for m in &self.members {
            out.push_str(&format!(
                "- **{}**, up to {}: (title, owns or reads, deliverable path){}\n",
                m.role,
                m.up_to,
                if m.note.is_empty() {
                    String::new()
                } else {
                    format!(". {}", m.note)
                }
            ));
        }
        out.push_str("\n## Order\n\n- (which members wait for which)\n\n## Caps\n\n");
        out.push_str(&format!(
            "- Most helpers at once: {}\n",
            self.most_helpers()
        ));
        if let Some(rounds) = self.fixer_rounds {
            out.push_str(&format!("- Review and fix rounds: {rounds}\n"));
        }
        if self.integrate {
            out.push_str(
                "- One team branch (`agent_delegate` with `integrate: true`), one pull request\n",
            );
        }
        if !self.rules.is_empty() {
            out.push_str("\n## Rules\n\n");
            for r in &self.rules {
                out.push_str(&format!("- {r}\n"));
            }
        }
        out
    }
}
