//! Telling the owner a task is done, once, and keeping a day's list in the Vault.
//!
//! The owner does not review tasks; they hear that work finished and look at the result. A
//! finished task that is the root of its tree (not a sub-step) raises one quiet inbox line saying
//! how it was checked and how to ask for it back. Every verified completion, sub-tasks included,
//! is also added to the day's note under `Notebooks/HQ/Done/`, which is searchable and never
//! pushes. Both are best-effort: a failure here never undoes a completion.

use hq_core::types::{ValueItem, ValueKind};
use hq_db::tasks as t;
use std::fmt::Write as _;
use std::path::Path;

/// The value source of a completion line.
pub const TASK_COMPLETED_SOURCE: &str = "task_completed";

/// Longest title copied into the line or the note.
const TITLE_CHARS: usize = 120;

/// One line of text from a title: whitespace collapsed, cut short, and nothing that could start a
/// markdown structure or smuggle a second line.
fn one_line(text: &str) -> String {
    let flat: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !matches!(c, '`' | '<' | '>' | '|' | '[' | ']'))
        .take(TITLE_CHARS)
        .collect();
    flat.trim().to_string()
}

/// The inbox line for a finished root task, or none for a sub-task, which is part of a larger
/// piece of work and is told once that work is done.
pub fn completion_item(task: &t::Task, how: &str) -> Option<ValueItem> {
    if task.parent_task_id.is_some() {
        return None;
    }
    let title = one_line(&task.title);
    let body = format!(
        "{} is done. {how}\nSay if it is wrong and HQ will reopen it.",
        task.display_id
    );
    Some(
        ValueItem::new(
            TASK_COMPLETED_SOURCE,
            ValueKind::Fyi,
            format!("Done: {title}"),
            body,
        )
        .with_dedup_key(format!("task-done-{}", task.id))
        .with_link(super::task_review_link(&task.id)),
    )
}

/// The day's note line for a finished task.
pub fn done_line(task: &t::Task, how: &str, hhmm: &str) -> String {
    format!(
        "- {hhmm} {}: {} ({})\n",
        task.display_id,
        one_line(&task.title),
        one_line(how)
    )
}

/// Adds a line to `Notebooks/HQ/Done/<day>.md`, creating the note with its heading first.
fn append_done_today(vault_path: &Path, day: &str, line: &str) -> std::io::Result<()> {
    let rel = format!("Notebooks/HQ/Done/{day}.md");
    let _held = hq_vault::note_lock::lock_note(&rel);
    let path = vault_path.join(&rel);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut text = if path.exists() {
        std::fs::read_to_string(&path)?
    } else {
        let mut head = String::new();
        let _ = write!(
            head,
            "---\ntitle: Done {day}\ncreated: {day}\n---\n\n# Done {day}\n\nWhat HQ finished and checked, in order. Say if one is wrong and it is reopened.\n\n"
        );
        head
    };
    text.push_str(line);
    std::fs::write(&path, text)
}

/// Best-effort: records a completion HQ made (a passing verdict, or a closed veto window). `how` is
/// a short fixed sentence about the evidence, never task text.
pub fn notify_completed(vault_path: &Path, task: &t::Task, how: &str) {
    let now = chrono::Utc::now();
    let line = done_line(task, how, &now.format("%H:%M").to_string());
    if let Err(e) = append_done_today(vault_path, &now.format("%Y-%m-%d").to_string(), &line) {
        tracing::warn!(error = %e, task_id = %task.id, "task-done: could not update the day's note");
    }
    let Some(item) = completion_item(task, how) else {
        return;
    };
    let emitted = hq_db::Database::open(&vault_path.join("_data").join("vault.db"))
        .and_then(|db| hq_db::value_items::emit(&db, &item).map(|_| ()));
    if let Err(e) = emitted {
        tracing::warn!(error = %e, task_id = %task.id, "task-done: could not raise the completion line");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(parent: Option<&str>, title: &str) -> t::Task {
        let db = hq_db::Database::open_memory().unwrap();
        db.with_conn(|c| {
            t::create_initiative(c, "in-1", "personal", None, "HQ", "hq", "HQ")?;
            if parent.is_some() {
                t::create_task(
                    c,
                    "tk-0",
                    "in-1",
                    &t::NewTask {
                        title: "parent",
                        created_by: "test",
                        ..Default::default()
                    },
                )?;
            }
            t::create_task(
                c,
                "tk-1",
                "in-1",
                &t::NewTask {
                    title,
                    created_by: "test",
                    parent_task_id: parent,
                    ..Default::default()
                },
            )
        })
        .unwrap()
    }

    #[test]
    fn a_root_task_gets_one_quiet_line_and_a_sub_task_none() {
        let how = "Merged and checked by CI.";
        let item = completion_item(&task(None, "Fix the export button"), how).unwrap();
        assert_eq!(item.title, "Done: Fix the export button");
        assert_eq!(item.kind, ValueKind::Fyi);
        assert!(item.body.contains("reopen"));
        assert_eq!(item.dedup_key.as_deref(), Some("task-done-tk-1"));
        assert!(completion_item(&task(Some("tk-0"), "step"), how).is_none());
    }

    #[test]
    fn a_title_cannot_start_markdown_or_a_second_line() {
        let line = done_line(
            &task(None, "x\n- [fake](http://e) `rm` <b>|y"),
            "ok",
            "09:05",
        );
        assert_eq!(line.matches('\n').count(), 1, "{line:?}");
        assert!(!line.contains('['), "{line:?}");
        assert!(
            line.starts_with("- 09:05 HQ-001: x - fake(http://e) rm by"),
            "{line:?}"
        );
    }

    #[test]
    fn the_days_note_is_created_once_and_appended() {
        let vault = tempfile::tempdir().unwrap();
        for n in 0..2 {
            let line = done_line(&task(Some("tk-0"), &format!("step {n}")), "ok", "10:00");
            append_done_today(vault.path(), "2026-12-03", &line).unwrap();
        }
        let text =
            std::fs::read_to_string(vault.path().join("Notebooks/HQ/Done/2026-12-03.md")).unwrap();
        assert_eq!(text.matches("# Done 2026-12-03").count(), 1);
        assert!(text.contains("step 0") && text.contains("step 1"));
    }

    #[test]
    fn the_line_is_the_owners_and_is_not_pushed() {
        use hq_db::inbox_prefs::{Audience, audience};
        assert_eq!(
            audience(TASK_COMPLETED_SOURCE, false, false),
            Audience::Owner
        );
        assert!(!hq_core::types::DEVICE_ONLY_SOURCES.contains(&TASK_COMPLETED_SOURCE));
    }
}
