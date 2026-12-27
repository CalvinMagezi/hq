//! The Scorecard: one vault note (`HQ/Scorecard.md`) that says, from counts alone, whether HQ is
//! getting better at the things the weekend plan cares about, and against its previous run.
//!
//! Counts only. Nothing here reads the words of a chat message, a note body, a task title or a
//! command: every number is an aggregate over the ledger, the inbox, the helper registry, the tool
//! log, the task history, who wrote in the chat and when, and the skills audit file. A measure with no source yet says "not measured" and why, never a guess.
//!
//! The pieces: [`sources`] turns the database into [`Measure`]s, this file orders them, compares
//! them with the last run and renders the note. The previous runs ride inside the note itself
//! (a JSON comment at its end), so there is no table of its own and a restored vault keeps its
//! history. `hq scorecard` and the daily daemon task both end in [`refresh`].

pub mod review;
mod sources;

use std::path::PathBuf;

use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_core::types::Note;
use hq_db::Database;
use hq_vault::VaultClient;
use serde::{Deserialize, Serialize};

pub use sources::Inputs;

/// Where the note lives in the vault.
pub const NOTE_PATH: &str = "HQ/Scorecard.md";
/// Runs kept inside the note for the trend.
const HISTORY_RUNS: usize = 30;
const STATE_OPEN: &str = "<!-- hq-scorecard-state ";
const STATE_CLOSE: &str = " -->";

/// Which way is better for a measure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Better {
    Up,
    Down,
    /// Churn is healthy in a band; the trend is shown without a verdict.
    Neither,
}

/// What a measure's number counts, for printing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Percent,
    Count,
    Minutes,
    Ratio,
}

impl Unit {
    fn show(self, v: f64) -> String {
        match self {
            Unit::Percent => format!("{v:.1}%"),
            Unit::Count => format!("{v:.0}"),
            Unit::Minutes => format!("{v:.0} min"),
            Unit::Ratio => format!("{v:.2}"),
        }
    }
}

/// One line of the card. `value` is `None` when it could not be measured; `note` then says why,
/// and otherwise says exactly what was counted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measure {
    pub id: String,
    pub label: String,
    pub unit: Unit,
    pub better: Better,
    pub value: Option<f64>,
    pub note: String,
}

impl Measure {
    pub fn new(
        id: &str,
        label: &str,
        unit: Unit,
        better: Better,
        value: f64,
        note: String,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            unit,
            better,
            value: Some(value),
            note,
        }
    }

    /// A measure with no data to read yet. `why` is shown in place of the number.
    pub fn not_measured(id: &str, label: &str, unit: Unit, better: Better, why: &str) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            unit,
            better,
            value: None,
            note: why.into(),
        }
    }
}

/// All measures at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub at: DateTime<Utc>,
    pub window_days: i64,
    pub measures: Vec<Measure>,
}

/// Read every measure now.
pub fn collect(db: &Database, inputs: &Inputs) -> Snapshot {
    Snapshot {
        at: inputs.now,
        window_days: inputs.window_days,
        measures: sources::all(db, inputs),
    }
}

/// How a value moved since the run before.
fn trend(m: &Measure, before: Option<&Measure>) -> String {
    let (Some(now), Some(then)) = (m.value, before.and_then(|b| b.value)) else {
        return "first reading".into();
    };
    let delta = now - then;
    if delta.abs() < 0.05 {
        return "same".into();
    }
    let arrow = if delta > 0.0 { "up" } else { "down" };
    let verdict = match (m.better, delta > 0.0) {
        (Better::Up, true) | (Better::Down, false) => ", better",
        (Better::Up, false) | (Better::Down, true) => ", worse",
        (Better::Neither, _) => "",
    };
    format!("{arrow} {}{verdict}", m.unit.show(delta.abs()))
}

/// The note text for `now` against the runs before it, ending with the state the next run reads.
pub fn render(now: &Snapshot, history: &[Snapshot]) -> String {
    let before = history.last();
    let mut out = String::new();
    out.push_str("# HQ Scorecard\n\n");
    out.push_str(&format!(
        "Updated {} UTC. Every number is a count over the last {} days; no chat text is read. \
         \"Not measured\" means there is no source for it yet, not that it is zero.\n\n",
        now.at.format("%Y-%m-%d %H:%M"),
        now.window_days
    ));
    out.push_str("| Measure | Now | Before | Change | What is counted |\n|---|---|---|---|---|\n");
    for m in &now.measures {
        let prev = before.and_then(|s| s.measures.iter().find(|b| b.id == m.id));
        let shown = m
            .value
            .map_or("not measured".to_string(), |v| m.unit.show(v));
        let was = prev
            .and_then(|b| b.value)
            .map_or("-".to_string(), |v| m.unit.show(v));
        let change = if m.value.is_some() {
            trend(m, prev)
        } else {
            "-".into()
        };
        out.push_str(&format!(
            "| {} | {shown} | {was} | {change} | {} |\n",
            m.label,
            m.note.replace('|', "/")
        ));
    }
    out.push_str(
        "\nChecked on every pull request instead (a failing check blocks the merge): every \
         documented capability is reachable from the phone, every refusal names a next step, the \
         phone's per-turn prompt and tool bytes stay inside their budgets, and each pull request \
         reports lines added against removed.\n",
    );
    let mut kept: Vec<&Snapshot> = history.iter().collect();
    kept.push(now);
    let skip = kept.len().saturating_sub(HISTORY_RUNS);
    let state = serde_json::to_string(&kept[skip..]).unwrap_or_else(|_| "[]".into());
    out.push_str(&format!("\n{STATE_OPEN}{state}{STATE_CLOSE}\n"));
    out
}

/// The earlier runs kept inside a note, oldest first. Anything unreadable counts as no history.
pub fn history_in(text: &str) -> Vec<Snapshot> {
    let Some(start) = text.rfind(STATE_OPEN) else {
        return Vec::new();
    };
    let body = &text[start + STATE_OPEN.len()..];
    let Some(end) = body.find(STATE_CLOSE) else {
        return Vec::new();
    };
    serde_json::from_str(&body[..end]).unwrap_or_default()
}

/// Read the measures, add them to the note's history and write the note. Returns the snapshot.
pub fn refresh(db: &Database, vault: &VaultClient, inputs: &Inputs) -> Result<Snapshot> {
    let now = collect(db, inputs);
    let history = vault
        .read_note(NOTE_PATH)
        .map(|n| history_in(&n.content))
        .unwrap_or_default();
    let content = render(&now, &history);
    let note = Note {
        title: "HQ Scorecard".into(),
        content,
        path: NOTE_PATH.into(),
        frontmatter: [(
            "type".to_string(),
            serde_yaml::Value::String("scorecard".into()),
        )]
        .into_iter()
        .collect(),
        note_type: None,
        tags: vec!["hq".into()],
        pinned: false,
        source: None,
        embedding_status: None,
        created_at: None,
        updated_at: None,
        modified_at: inputs.now,
    };
    vault.write_note(NOTE_PATH, &note)?;
    Ok(now)
}

/// The vault's skills folder, where the audit trail lives.
pub fn skills_dir(vault_path: &std::path::Path) -> PathBuf {
    vault_path.join("skills")
}

#[cfg(test)]
mod tests;
