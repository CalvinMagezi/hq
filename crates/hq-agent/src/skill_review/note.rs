//! The review's second product: a solution note (`hq_tools::solution_notes`). A skill is a
//! procedure; a note is what was found out, so the next time does not start from nothing. It
//! rides on the same model call as the skill changes.

use std::path::Path;

use anyhow::{Result, bail};
use hq_core::types::{ChatMessage, MessageRole, ValueItem, ValueKind};
use hq_tools::solution_notes::{self, Solution, Writer};
use serde::Deserialize;

use super::{Applied, Change, VALUE_SOURCE};

/// Room for the last answer, where a finished piece of work says what it found.
pub(super) const FINAL_ANSWER_CHARS: usize = 4_000;
const ON_FILE_LISTED: usize = 30;
const ACTOR: &str = "hq:skill_review";
const SAID_BY: &str = "HQ from its own work";
/// A turn that used one of these has already put something in the vault.
const NOTE_TOOLS: [&str; 5] = [
    "vault_note",
    "vault_write_note",
    "vault_append_note",
    "vault_patch_section",
    "context_note_write",
];

pub(super) const INSTRUCTION: &str = "\n\nAlso keep solutions. When this session worked something \
out that would otherwise have to be worked out again (a cause found and fixed, a setup that now \
works, a research conclusion or a decision with its reasons), add one op:\n\
{\"op\":\"note\",\"title\":\"the problem, in the words someone would have it in\",\
\"summary\":\"one line: what worked\",\"content\":\"markdown: the problem, what was wrong, what \
worked, what to watch for\",\"answers\":[\"how the owner would ask about it\"],\
\"project\":\"project folder name or omit\",\"path\":\"solution on file this adds to, or omit\",\
\"reason\":\"...\"}\n\
No note for routine requests, lookups, unfinished work, or anything already saved to the vault. \
If a listed solution covers it, set path and write only what is new. A problem solved a second \
time is a procedure that repeats: also patch or create the skill for it. Write only what the \
session showed, with no private facts about people and no secrets.";

#[derive(Debug, Deserialize)]
pub(super) struct NoteOp {
    title: String,
    #[serde(default)]
    summary: String,
    content: String,
    #[serde(default)]
    answers: Vec<String>,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    reason: String,
}

/// Whether the turn that led to this review already wrote a note itself.
pub(super) fn turn_wrote_one(messages: &[ChatMessage]) -> bool {
    let turn = messages
        .iter()
        .rposition(|m| m.role == MessageRole::User)
        .map_or(messages, |i| &messages[i..]);
    turn.iter().flat_map(|m| &m.tool_calls).any(|call| {
        // Also through a gateway or `run_steps`, which name the tool in the arguments.
        let args = call.arguments.to_string();
        NOTE_TOOLS
            .iter()
            .any(|t| call.name == *t || args.contains(&format!("\"{t}\"")))
    })
}

/// The list the model checks before it writes a second note about one thing.
pub(super) fn on_file_section(vault: &Path) -> String {
    let lines: String = solution_notes::on_file(vault)
        .iter()
        .take(ON_FILE_LISTED)
        .map(|n| format!("- {}: {} (solved {} times)\n", n.path, n.title, n.times))
        .collect();
    let lines = if lines.is_empty() {
        "(none)\n".to_string()
    } else {
        lines
    };
    format!("## Solutions on file\n{lines}")
}

pub(super) fn keep(
    vault: &Path,
    db: Option<&hq_db::Database>,
    session_id: &str,
    op: NoteOp,
) -> Result<Applied> {
    let solution = Solution {
        title: op.title,
        summary: op.summary,
        content: op.content,
        answers: op.answers,
        area: op.project,
        path: op.path,
    };
    let writer = Writer {
        actor: ACTOR,
        session_id: Some(session_id),
        task_id: None,
        said_by: SAID_BY,
    };
    let Some(saved) = solution_notes::save(db, vault, &solution, &writer)? else {
        bail!(
            "solution note {:?} not kept (repeat, limit or unfit text)",
            solution.title
        );
    };
    Ok(Applied {
        name: saved.title,
        change: Change::Noted,
        reason: hq_core::redact::redact_secrets(op.reason.trim()),
        held: false,
        flags: Vec::new(),
        why_held: Vec::new(),
        excerpt: String::new(),
        sha: String::new(),
        path: Some(saved.path),
    })
}

/// One quiet FYI per note kept, carrying the note.
pub(super) fn notify(vault: &Path, noted: &Applied) {
    let Some(path) = &noted.path else {
        return;
    };
    let day = chrono::Utc::now().format("%Y-%m-%d");
    let item = ValueItem::new(
        VALUE_SOURCE,
        ValueKind::Fyi,
        format!("Kept how it was solved: {}", noted.name),
        format!("{path}\nDelete the note if it is not worth keeping."),
    )
    .with_file(path)
    .with_dedup_key(format!("{day}:{path}"));
    if let Err(e) = hq_db::value_items::emit_at(vault, &item) {
        tracing::warn!(%e, "solution note: notice failed");
    }
}
