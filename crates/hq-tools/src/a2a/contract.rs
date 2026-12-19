//! The contract of a delegation: what the worker is to achieve, how anyone can tell it is done,
//! what to read first and where the result lands. Written before the work starts and stored in the
//! sub-task's description, so the lease, the heartbeat checkpoints, a resume and the verifier all
//! read the same words (`hq_memory::context_task::acceptance_of` finds the `Acceptance:` lines).
//!
//! A delegation with no done criteria is refused: a worker told only "look into X" has nothing to
//! stop at, and its lead nothing to check it against.

use serde_json::Value;

use super::sanitize;

/// Most criteria, inputs, and characters of one line.
const MAX_CRITERIA: usize = 8;
const MAX_LINE_CHARS: usize = 240;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Contract {
    /// One sentence: what the worker is for.
    pub objective: Option<String>,
    /// Checkable lines: the work is done when each holds.
    pub done_criteria: Vec<String>,
    /// Vault paths the worker reads first; they extend its scope when its delegator could read them.
    pub inputs: Vec<String>,
    /// Where the result must land: a vault note path, a branch, or both, as the delegator wrote it.
    pub deliverable: Option<String>,
}

fn line(text: &str) -> Option<String> {
    let clean: String = sanitize(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_LINE_CHARS)
        .collect();
    (!clean.is_empty()).then_some(clean)
}

/// A list argument given as an array of strings, one string, or lines of one string.
fn list(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().and_then(line))
            .collect(),
        Some(Value::String(text)) => text
            .lines()
            .map(|l| l.trim().trim_start_matches(['-', '*', ' ']))
            .filter_map(line)
            .collect(),
        _ => Vec::new(),
    }
}

impl Contract {
    pub fn from_args(args: &Value) -> Self {
        let text = |key: &str| args.get(key).and_then(Value::as_str).and_then(line);
        let mut done_criteria = list(args, "done_criteria");
        done_criteria.truncate(MAX_CRITERIA);
        let mut inputs: Vec<String> = list(args, "inputs");
        inputs.truncate(crate::harness_session::MAX_INPUTS);
        Self {
            objective: text("objective"),
            done_criteria,
            inputs,
            deliverable: text("deliverable"),
        }
    }

    /// Whether anyone can tell when the work is done: criteria were given, or the description
    /// carries an `Acceptance` or `Done when` section of its own.
    pub fn is_checkable(&self, description: &str) -> bool {
        !self.done_criteria.is_empty()
            || !hq_memory::context_task::acceptance_of(description).is_empty()
            || description
                .lines()
                .any(|l| l.trim().to_lowercase().starts_with("done when"))
    }

    /// The sub-task's description: the delegator's words, then the contract in the fixed shape the
    /// task record reads (`Acceptance:` lines, then inputs and deliverable).
    pub fn describe(&self, description: &str) -> String {
        let mut out = description.trim_end().to_string();
        if let Some(objective) = &self.objective {
            out.push_str(&format!("\n\nObjective: {objective}"));
        }
        if !self.done_criteria.is_empty() {
            out.push_str("\n\nAcceptance:");
            for item in &self.done_criteria {
                out.push_str(&format!("\n- {item}"));
            }
        }
        if !self.inputs.is_empty() {
            out.push_str(&format!("\n\nInputs: {}", self.inputs.join(", ")));
        }
        if let Some(deliverable) = &self.deliverable {
            out.push_str(&format!("\n\nDeliverable: {deliverable}"));
        }
        out
    }
}

pub const REFUSAL: &str = "a delegation needs done criteria: say how anyone can check the work is finished. \
     Pass `done_criteria` (a list of checkable lines) or put an `Acceptance:` section in the description. \
     Also useful: `objective` (one sentence), `inputs` (vault notes to read first) and `deliverable` \
     (the note path or branch the result must land at)";

/// The part of a worker's first prompt that tells it where the team's notes are and where its
/// result goes. `folder` is the team's vault folder, `deliverable` the path it was given or the
/// default one beside the team's other notes.
pub fn prompt_tail(folder: Option<&str>, deliverable: &str, refused: &[String]) -> String {
    let mut out = String::new();
    if let Some(folder) = folder {
        out.push_str(&format!(
            "\n\nYour team shares the vault folder {folder}/. context_orient shows your task, your team's goal and what each teammate last checkpointed; \
             context_read and context_search read the notes in your scope; context_note_write adds a note there."
        ));
    }
    out.push_str(&format!(
        "\nYour deliverable is {deliverable}. Save it there before you finish, and save a checkpoint with task_heartbeat (summary, next_step, open_questions) at each stopping point: your lead reads it with task_history while you work."
    ));
    if !refused.is_empty() {
        out.push_str(&format!(
            "\nThese inputs were not opened to you because your delegator could not read them itself: {}.",
            refused.join(", ")
        ));
    }
    out
}

/// What a worker that writes in its delegator's folder is told about the paths it owns: the only
/// places it writes, and the places nobody else writes, its delegator included.
pub fn owns_tail(owns: &[String]) -> String {
    if owns.is_empty() {
        return String::new();
    }
    format!(
        "\nYou share your delegator's folder and own these paths in it: {}. Write only inside them. Nobody else writes there while you run, your delegator included; if the work needs a file outside them, ask your delegator with agent_message_send.",
        owns.join(", ")
    )
}

/// What the delegator is told back: the paths now belong to the worker.
pub fn owns_note(owns: &[String]) -> String {
    format!(
        "{} now belong to the worker while it runs: do not edit inside them. HQ flags an edit of yours there in your turn record, and the pre-edit hook of `hq space` warns you where it runs.",
        owns.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn criteria_come_from_a_list_or_lines_and_are_kept_short() {
        let a = Contract::from_args(
            &json!({ "done_criteria": ["tests pass", "  ", "docs   updated"] }),
        );
        assert_eq!(a.done_criteria, ["tests pass", "docs updated"]);
        let b = Contract::from_args(&json!({ "done_criteria": "- one\n* two\n\nthree" }));
        assert_eq!(b.done_criteria, ["one", "two", "three"]);
        let long = Contract::from_args(&json!({ "objective": "x".repeat(1000) }));
        assert_eq!(long.objective.unwrap().chars().count(), MAX_LINE_CHARS);
    }

    #[test]
    fn a_delegation_with_nothing_to_check_is_not_checkable() {
        let none = Contract::default();
        assert!(!none.is_checkable("Look into the flaky test."));
        assert!(none.is_checkable("Fix it.\n\nAcceptance: the test passes ten times"));
        assert!(none.is_checkable("Fix it.\nDone when the test passes"));
        let given = Contract::from_args(&json!({ "done_criteria": ["it passes"] }));
        assert!(given.is_checkable("Look into it."));
    }

    #[test]
    fn owned_paths_are_told_to_both_sides_and_nothing_is_said_without_any() {
        assert_eq!(owns_tail(&[]), "");
        let owns = vec!["src/auth".to_string(), "docs/auth.md".to_string()];
        let worker = owns_tail(&owns);
        assert!(worker.contains("src/auth, docs/auth.md") && worker.contains("delegator included"));
        assert!(owns_note(&owns).contains("do not edit inside them"));
    }

    #[test]
    fn the_contract_is_written_where_the_task_record_reads_acceptance() {
        let c = Contract::from_args(&json!({
            "objective": "Find why CI is slow",
            "done_criteria": ["a note names the slowest step", "a fix is proposed"],
            "inputs": ["Notebooks/Teams/t/brief.md"],
            "deliverable": "Notebooks/Teams/t/ci.md",
        }));
        let text = c.describe("Audit CI.");
        assert_eq!(
            hq_memory::context_task::acceptance_of(&text),
            ["a note names the slowest step", "a fix is proposed"]
        );
        assert!(text.contains("Inputs: Notebooks/Teams/t/brief.md"));
        assert!(text.ends_with("Deliverable: Notebooks/Teams/t/ci.md"));
    }
}
