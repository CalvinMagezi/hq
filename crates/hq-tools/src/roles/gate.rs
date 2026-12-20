//! The formation gate: a team costs more than one helper (startup, a contract per part, a roll-up),
//! so before a lead forms one it checks the work can use it. Four questions, answered from the
//! parts the lead lists and nothing else, so the same plan always gets the same verdict:
//!
//! 1. **Decomposability.** Are there at least two parts?
//! 2. **Independence.** Can at least two of them start without waiting for another?
//! 3. **Read and write share.** Do the parts that write own paths no other writer owns (or each
//!    have a worktree), so they do not collide?
//! 4. **Value.** Did the lead say the result is worth more than a single helper's run?
//!
//! A failed gate is not an error: the answer is "run it as one helper", with the reasons.

use anyhow::{Result, bail};
use serde_json::{Value as Json, json};

use super::Catalogue;

/// Most parts one team is planned with. More is two teams.
pub const MOST_PARTS: usize = 8;

/// One part of the work, as the lead lists it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Part {
    pub title: String,
    pub role: String,
    /// Paths the part writes, relative to the shared folder.
    pub owns: Vec<String>,
    /// Titles of parts that must finish first.
    pub depends_on: Vec<String>,
    /// The part works on a worktree of its own.
    pub worktree: bool,
}

/// How much the lead says the result is worth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Worth {
    Low,
    Normal,
    High,
}

impl Worth {
    pub fn parse(text: &str) -> Result<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "" | "normal" | "medium" => Ok(Self::Normal),
            "low" => Ok(Self::Low),
            "high" => Ok(Self::High),
            other => bail!("value is low, normal or high, not \"{other}\""),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    /// True when a team is worth forming.
    pub team: bool,
    /// Why not, one line each. Empty when `team`.
    pub reasons: Vec<String>,
    /// Things to know either way.
    pub notes: Vec<String>,
    pub parts: usize,
    pub start_together: usize,
    pub writers: usize,
    pub readers: usize,
}

impl Verdict {
    pub fn to_json(&self) -> Json {
        json!({
            "verdict": if self.team { "team" } else { "one_helper" },
            "reasons": self.reasons,
            "notes": self.notes,
            "scores": {
                "parts": self.parts,
                "start_together": self.start_together,
                "writers": self.writers,
                "readers": self.readers,
            },
        })
    }
}

/// Scores `parts` against the four questions.
pub fn evaluate(roles: &Catalogue, parts: &[Part], worth: Worth) -> Result<Verdict> {
    let mut writes = Vec::with_capacity(parts.len());
    for p in parts {
        if p.title.trim().is_empty() {
            bail!("every part needs a title");
        }
        writes.push(roles.get(&p.role)?.writer);
    }
    let titles: Vec<String> = parts
        .iter()
        .map(|p| p.title.trim().to_ascii_lowercase())
        .collect();
    for p in parts {
        for d in &p.depends_on {
            if !titles.contains(&d.trim().to_ascii_lowercase()) {
                bail!(
                    "part \"{}\" waits for \"{d}\", which is not a part",
                    p.title
                );
            }
        }
    }
    let start_together = parts.iter().filter(|p| p.depends_on.is_empty()).count();
    let writers: Vec<&Part> = parts
        .iter()
        .zip(&writes)
        .filter(|(_, w)| **w)
        .map(|(p, _)| p)
        .collect();
    let mut reasons = Vec::new();
    let mut notes = Vec::new();
    if parts.len() < 2 {
        reasons.push("Decomposability: there is one part, so a team adds startup and a roll-up and no speed.".to_string());
    }
    if parts.len() > MOST_PARTS {
        reasons.push(format!(
            "Decomposability: {} parts is more than one team holds ({MOST_PARTS}); plan two teams, each with its own goal.",
            parts.len()
        ));
    }
    if parts.len() >= 2 && start_together < 2 {
        reasons.push("Independence: the parts form a chain, only one can start now, so one helper doing them in order is as fast.".to_string());
    }
    collisions(&writers, &mut reasons, &mut notes);
    if worth == Worth::Low {
        reasons.push("Value: the result is not worth more than one helper's run.".to_string());
    }
    let readers = parts.len() - writers.len();
    if writers.is_empty() && !parts.is_empty() {
        notes.push("Every part only reads: no collisions to plan for.".to_string());
    } else if readers == 0 && writers.len() > 1 {
        notes
            .push("Every part writes: plan who reviews, since no part checks another.".to_string());
    }
    Ok(Verdict {
        team: reasons.is_empty(),
        reasons,
        notes,
        parts: parts.len(),
        start_together,
        writers: writers.len(),
        readers,
    })
}

/// Writers that share a folder must own paths that do not meet; one with a worktree of its own
/// works apart, and its changes meet the others' only when they are folded together.
fn collisions(writers: &[&Part], reasons: &mut Vec<String>, notes: &mut Vec<String>) {
    let shared: Vec<&&Part> = writers.iter().filter(|p| !p.worktree).collect();
    if shared.len() >= 2 {
        for p in &shared {
            if p.owns.is_empty() {
                reasons.push(format!(
                    "Read and write share: \"{}\" writes in the shared folder and names no owns paths, so it would collide with the other writers; give it paths or a worktree.",
                    p.title
                ));
            }
        }
        for (i, a) in shared.iter().enumerate() {
            for b in &shared[i + 1..] {
                if !a.owns.is_empty()
                    && !b.owns.is_empty()
                    && crate::harness_session::checkout::overlap(&a.owns, &b.owns)
                {
                    reasons.push(format!(
                        "Read and write share: \"{}\" and \"{}\" own paths that meet; split the paths or run one after the other.",
                        a.title, b.title
                    ));
                }
            }
        }
    }
    if writers.iter().filter(|p| p.worktree).count() >= 2 {
        notes.push("Writers on separate worktrees meet when their branches are folded; give the team a branch (integrate) and keep their paths apart anyway.".to_string());
    }
}
