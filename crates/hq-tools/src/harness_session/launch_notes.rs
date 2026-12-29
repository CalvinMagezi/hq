//! What a starting helper is given from the vault: the notes its task names, and how the same
//! kind of problem was solved before.

use std::sync::Arc;

use anyhow::Result;
use hq_db::Database;

use super::launch::Launch;

/// The vault notes and folders the task's own text names (and the `extra` paths), with the task
/// opened to read exactly those through `context_read`; the result is the part of the brief that
/// carries them. Nothing found, or no readable vault, is an empty string: a brief only gains.
pub(super) fn task_notes_for(
    db: &Arc<Database>,
    task: &str,
    goal: &str,
    extra: &[String],
) -> String {
    let Ok(cfg) = hq_core::config::HqConfig::load_cached() else {
        return String::new();
    };
    let mut linked: Vec<String> = db
        .with_conn(|c| hq_db::tasks::list_task_links(c, task))
        .map(|links| {
            links
                .into_iter()
                .filter(|l| l.kind == hq_db::tasks::LINK_VAULT_NOTE)
                .map(|l| l.reference)
                .collect()
        })
        .unwrap_or_default();
    linked.extend_from_slice(extra);
    let notes = super::task_notes::referenced(&cfg.vault_path, &linked, goal);
    let mut folders = super::task_notes::named_folders(&cfg.vault_path, goal);
    folders.extend(super::task_notes::mark_scope(db, task, &notes, &folders));
    format!(
        "{}{}",
        super::task_notes::section(&notes),
        super::task_notes::folders_section(&folders)
    )
}

/// The task's stored text, for a prompt that does not already say it. A model that starts a helper
/// on a task often writes one line of its own, and the helper then never learns what the task asks
/// for. Only for a root helper (a lead scopes its workers' prompts itself), and never on a start the
/// owner approved on a card, which types only what the card showed.
fn stored_task_note(l: &Launch<'_>, prompt: &str, task: &hq_db::tasks::Task) -> Option<String> {
    if l.parent.is_some() || l.one_shot.is_some() || super::tainted_launch::approved_active() {
        return None;
    }
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let (said, description) = (flat(prompt), task.description.trim());
    if description.split("\n\n").all(|p| said.contains(&flat(p))) {
        return None;
    }
    Some(format!(
        "[HQ task note: this session works on HQ task {}, \"{}\". Its stored text follows. Where the \
         message above and this differ, the message above wins.]\n\n{description}",
        task.display_id, task.title
    ))
}

/// The brief of a helper whose caller wrote it (not narrowed): `context_read` is opened for what
/// the task names, a first start is given the task's stored text where the prompt left it out, and
/// told where the same thing was solved before.
pub(super) fn open(
    db: &Arc<Database>,
    l: &Launch<'_>,
    own: Option<String>,
) -> Result<Option<String>> {
    if l.resuming {
        return Ok(own);
    }
    let task = match l.mission_id {
        Some(task) => Some((task, db.with_conn(|c| hq_db::tasks::get_task(c, task))?)),
        None => None,
    };
    let about = task
        .as_ref()
        .and_then(|(_, t)| t.as_ref().map(|t| t.title.clone()))
        .or_else(|| {
            own.as_deref()
                .and_then(|p| p.lines().next())
                .map(str::to_string)
        });
    let solved = about.and_then(|about| {
        let cfg = hq_core::config::HqConfig::load_cached().ok()?;
        crate::solution_notes::pointers(&cfg.vault_path, &about)
    });
    if let Some((id, _)) = task
        && let Some(goal) = db.with_conn(|c| Ok(super::origin::task_goal(c, id)))?
    {
        let paths = solved.as_ref().map(|(_, p)| p.as_slice()).unwrap_or(&[]);
        task_notes_for(db, id, &goal, paths);
    }
    let own = own.map(|p| {
        if p.trim().is_empty() {
            return p;
        }
        let note = task
            .as_ref()
            .and_then(|(_, t)| t.as_ref())
            .and_then(|t| stored_task_note(l, &p, t));
        let solved = solved.as_ref().map(|(block, _)| block.clone());
        [Some(p), note, solved]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n\n")
    });
    Ok(own)
}
