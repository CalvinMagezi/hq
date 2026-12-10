//! Work already done around an open task: other tasks that look like the same job, and pull
//! requests or commits other tasks produced after this one was written that name the same things.
//!
//! It exists for the old backlog. A task that waits for review or sits in a to-do list while the
//! work it describes was finished somewhere else (another task, a helper's pull request) costs the
//! owner a decision for nothing. This does not decide anything. It reads titles and link labels,
//! compares plain words, and returns at most a few candidates with the words they share, so a
//! reader can look. It never changes a task, adds a link, or calls a model, and the same database
//! gives the same answer every time.
//!
//! The comparison is deliberately strict (see [`MIN_SHARED_WORDS`] and [`MIN_COVERAGE`]): a wrong
//! "possibly done by" costs the reader a look, and a reader who is shown too many learns to ignore
//! all of them.

use std::collections::BTreeSet;

use super::*;

/// Candidates returned for one task.
pub const MAX_RELATED: usize = 4;
/// Most tasks of the same initiative compared for duplicates, newest first.
const MAX_SCAN_TASKS: i64 = 2_000;
/// Most links compared for "possibly done by", newest first.
const MAX_SCAN_LINKS: i64 = 3_000;
/// Words two texts must share to count as the same job.
pub const MIN_SHARED_WORDS: usize = 2;
/// Share of this task's own words a title or label must cover for "possibly done by".
pub const MIN_COVERAGE: f64 = 0.6;
/// Share of the combined words two titles must have in common for "possible duplicate".
pub const MIN_SIMILARITY: f64 = 0.6;
/// Words the reader is shown from a match.
const MAX_SHOWN_WORDS: usize = 5;
const MAX_TITLE_CHARS: usize = 120;

pub const RELATED_DUPLICATE: &str = "possible_duplicate";
pub const RELATED_DONE_BY: &str = "possibly_done_by";

/// Words that start most task titles or fill them without saying what the job is.
const FILLER: &[&str] = &[
    "the",
    "and",
    "for",
    "with",
    "from",
    "into",
    "that",
    "this",
    "its",
    "are",
    "was",
    "can",
    "should",
    "need",
    "needs",
    "when",
    "not",
    "all",
    "any",
    "per",
    "via",
    "than",
    "then",
    "add",
    "fix",
    "update",
    "make",
    "use",
    "new",
    "task",
    "tasks",
    "implement",
    "support",
    "handle",
    "improve",
    "check",
    "change",
    "changes",
    "remove",
    "create",
    "set",
    "get",
    "show",
    "work",
    "working",
    "some",
    "more",
    "also",
    "has",
    "have",
    "does",
    "doing",
    "done",
    "pull",
    "request",
    "merge",
    "merged",
    "commit",
    "branch",
    "main",
    "issue",
    "follow",
    "followup",
    "up",
];

/// One thing found beside a task.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RelatedWork {
    /// `possible_duplicate` or `possibly_done_by`.
    pub kind: &'static str,
    /// The other task's display id.
    pub task: String,
    pub title: String,
    pub status: String,
    /// For `possibly_done_by`: the link that matched (`pr` or `commit`) and what it points at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<RelatedVia>,
    /// The words the two share, so the reader can judge at a glance.
    pub shared: Vec<String>,
    /// 0 to 1, how much of the comparison matched. Only for ordering.
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RelatedVia {
    pub kind: String,
    #[serde(rename = "ref")]
    pub reference: String,
}

/// The distinctive words of a text: lower case, three letters or more, no filler, plurals and
/// common endings folded together.
pub fn words(text: &str) -> BTreeSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3 && !FILLER.contains(w))
        .map(stem)
        .filter(|w| w.chars().count() >= 3 && !FILLER.contains(&w.as_str()))
        .take(60)
        .collect()
}

fn stem(word: &str) -> String {
    let len = word.chars().count();
    for suffix in ["ing", "ed", "es", "s"] {
        if len > suffix.len() + 3
            && word.ends_with(suffix)
            && !(suffix == "s" && word.ends_with("ss"))
        {
            return word[..word.len() - suffix.len()].to_string();
        }
    }
    word.to_string()
}

fn clip(text: &str) -> String {
    text.chars().take(MAX_TITLE_CHARS).collect()
}

fn shown(shared: &BTreeSet<String>) -> Vec<String> {
    shared.iter().take(MAX_SHOWN_WORDS).cloned().collect()
}

/// Candidates for an open task: tasks of the same initiative with nearly the same title, and
/// pull requests or commits linked to other tasks after this one was created whose title or label
/// covers most of this task's words. A task that is archived or complete gets none. Tasks already
/// connected to this one (a dependency, a task link) and links this task already has are left out.
pub fn related_work(conn: &Connection, task_ref: &str, limit: usize) -> Result<Vec<RelatedWork>> {
    let Some(task) = get_task(conn, task_ref)? else {
        return Ok(Vec::new());
    };
    if task.archived_at.is_some() || task.status == STATUS_COMPLETE {
        return Ok(Vec::new());
    }
    let mine = words(&task.title);
    if mine.len() < 2 {
        return Ok(Vec::new());
    }
    let connected = connected_ids(conn, &task)?;
    let mut found = duplicates(conn, &task, &mine, &connected)?;
    found.extend(done_by(conn, &task, &mine, &connected)?);
    found.sort_by(|a, b| {
        (a.kind != RELATED_DUPLICATE)
            .cmp(&(b.kind != RELATED_DUPLICATE))
            .then(b.score.total_cmp(&a.score))
            .then(a.task.cmp(&b.task))
    });
    // One line per other task: the stronger reason wins.
    let mut seen = BTreeSet::new();
    found.retain(|r| seen.insert(r.task.clone()));
    found.truncate(limit.min(MAX_RELATED));
    Ok(found)
}

/// Ids (internal) of tasks already tied to this one: its parent, sub-tasks, dependencies,
/// dependents and tasks it links to or that link to it.
fn connected_ids(conn: &Connection, task: &Task) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    if let Some(parent) = &task.parent_task_id {
        out.insert(parent.clone());
    }
    for sql in [
        "SELECT id FROM tasks WHERE parent_task_id = ?1",
        "SELECT depends_on_task_id FROM task_dependencies WHERE task_id = ?1",
        "SELECT task_id FROM task_dependencies WHERE depends_on_task_id = ?1",
        "SELECT ref FROM task_links WHERE task_id = ?1 AND kind = 'task'",
        "SELECT task_id FROM task_links WHERE kind = 'task' AND ref = ?1",
    ] {
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([&task.id], |r| r.get::<_, String>(0))?;
        for id in rows {
            out.insert(id?);
        }
    }
    Ok(out)
}

fn duplicates(
    conn: &Connection,
    task: &Task,
    mine: &BTreeSet<String>,
    connected: &BTreeSet<String>,
) -> Result<Vec<RelatedWork>> {
    let mut stmt = conn.prepare(
        "SELECT id, display_id, title, status FROM tasks \
         WHERE initiative_id = ?1 AND id <> ?2 AND archived_at IS NULL \
         ORDER BY updated_at DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![task.initiative_id, task.id, MAX_SCAN_TASKS], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, display_id, title, status) = row?;
        if connected.contains(&id) {
            continue;
        }
        let theirs = words(&title);
        let shared: BTreeSet<String> = mine.intersection(&theirs).cloned().collect();
        let union = mine.union(&theirs).count();
        if shared.len() < MIN_SHARED_WORDS || union == 0 {
            continue;
        }
        let similarity = shared.len() as f64 / union as f64;
        if similarity < MIN_SIMILARITY {
            continue;
        }
        out.push(RelatedWork {
            kind: RELATED_DUPLICATE,
            task: display_id,
            title: clip(&title),
            status,
            via: None,
            shared: shown(&shared),
            score: similarity,
        });
    }
    Ok(out)
}

fn done_by(
    conn: &Connection,
    task: &Task,
    mine: &BTreeSet<String>,
    connected: &BTreeSet<String>,
) -> Result<Vec<RelatedWork>> {
    let own: BTreeSet<(String, String)> = {
        let mut stmt = conn.prepare(
            "SELECT kind, ref FROM task_links WHERE task_id = ?1 AND kind IN ('pr', 'commit')",
        )?;
        let rows = stmt.query_map([&task.id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<std::result::Result<_, _>>()?
    };
    let mut stmt = conn.prepare(
        "SELECT l.kind, l.ref, l.label, t.id, t.display_id, t.title, t.status \
         FROM task_links l JOIN tasks t ON t.id = l.task_id \
         WHERE l.kind IN ('pr', 'commit') AND l.task_id <> ?1 AND l.created_at >= ?2 \
           AND t.archived_at IS NULL \
         ORDER BY l.created_at DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![task.id, task.created_at, MAX_SCAN_LINKS], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
        ))
    })?;
    let mut best: std::collections::BTreeMap<String, RelatedWork> = Default::default();
    for row in rows {
        let (kind, reference, label, id, display_id, title, status) = row?;
        if connected.contains(&id) || own.contains(&(kind.clone(), reference.clone())) {
            continue;
        }
        // The producing task's title counts as much as the link's own label: a finish record's
        // label is often only a branch name.
        let theirs: BTreeSet<String> = words(&label).union(&words(&title)).cloned().collect();
        let shared: BTreeSet<String> = mine.intersection(&theirs).cloned().collect();
        let coverage = shared.len() as f64 / mine.len() as f64;
        if shared.len() < MIN_SHARED_WORDS || coverage < MIN_COVERAGE {
            continue;
        }
        let candidate = RelatedWork {
            kind: RELATED_DONE_BY,
            task: display_id.clone(),
            title: clip(&title),
            status,
            via: Some(RelatedVia { kind, reference }),
            shared: shown(&shared),
            score: coverage,
        };
        match best.get(&display_id) {
            Some(old) if old.score >= candidate.score => {}
            _ => {
                best.insert(display_id, candidate);
            }
        }
    }
    Ok(best.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::super::tests::{new_task, setup};
    use super::*;

    fn titled(db: &crate::pool::Database, id: &str, initiative: &str, title: &str) -> Task {
        db.with_conn(|c| create_task(c, id, initiative, &new_task(title, &[])))
            .unwrap()
    }

    fn related(db: &crate::pool::Database, id: &str) -> Vec<RelatedWork> {
        db.with_conn(|c| related_work(c, id, MAX_RELATED)).unwrap()
    }

    fn link(db: &crate::pool::Database, task: &str, kind: &str, reference: &str, label: &str) {
        db.with_conn(|c| add_task_link(c, task, kind, reference, label, None, "test").map(|_| ()))
            .unwrap();
    }

    #[test]
    fn words_drop_filler_and_fold_plurals() {
        let w = words("Add the Dark-mode toggles for Settings");
        assert!(w.contains("dark") && w.contains("mode") && w.contains("toggl"));
        assert!(!w.contains("the") && !w.contains("add"));
        assert_eq!(words("login"), words("Logins"));
        // Short words and numbers do not count as a job.
        assert!(words("fix it up").is_empty());
    }

    #[test]
    fn a_near_identical_title_in_the_same_initiative_is_a_possible_duplicate() {
        let (db, init) = setup();
        titled(&db, "a", &init, "Add dark mode toggle");
        titled(&db, "b", &init, "Dark mode toggle for settings page");
        let found = related(&db, "a");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].kind, RELATED_DUPLICATE);
        assert_eq!(found[0].task, "AGENT-HQ-002");
        assert!(found[0].shared.contains(&"dark".to_string()));
    }

    #[test]
    fn different_jobs_that_share_one_word_are_left_alone() {
        let (db, init) = setup();
        titled(&db, "a", &init, "Fix login crash on Android");
        titled(&db, "b", &init, "Fix login page copy");
        titled(&db, "c", &init, "Android build cache");
        assert!(related(&db, "a").is_empty());
    }

    #[test]
    fn another_initiative_is_not_compared_for_duplicates() {
        let (db, init) = setup();
        db.with_conn(|c| create_initiative(c, "in-2", "personal", None, "Other", "other", "OTHER"))
            .unwrap();
        titled(&db, "a", &init, "Add dark mode toggle");
        titled(&db, "b", "in-2", "Add dark mode toggle");
        assert!(related(&db, "a").is_empty());
    }

    #[test]
    fn a_pull_request_linked_to_another_task_later_is_possibly_what_did_it() {
        let (db, init) = setup();
        titled(&db, "a", &init, "Rotate the stale relay tokens weekly");
        titled(&db, "b", &init, "Helper worktree cleanup");
        link(&db, "b", "pr", "owner/repo#41", "Rotate stale relay tokens");
        let found = related(&db, "a");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].kind, RELATED_DONE_BY);
        assert_eq!(found[0].task, "AGENT-HQ-002");
        let via = found[0].via.as_ref().unwrap();
        assert_eq!(via.kind, "pr");
        assert!(via.reference.contains("41"));
    }

    #[test]
    fn a_link_that_names_only_part_of_the_job_is_not_enough() {
        let (db, init) = setup();
        titled(&db, "a", &init, "Rotate stale relay tokens weekly");
        titled(&db, "b", &init, "Unrelated cleanup");
        link(&db, "b", "pr", "owner/repo#41", "Relay docs");
        assert!(related(&db, "a").is_empty());
    }

    #[test]
    fn a_link_made_before_the_task_existed_cannot_have_done_it() {
        let (db, init) = setup();
        titled(&db, "b", &init, "Unrelated cleanup");
        link(&db, "b", "pr", "owner/repo#41", "Rotate stale relay tokens");
        // The task is created after the link; push its creation time forward to be sure of the order.
        titled(&db, "a", &init, "Rotate stale relay tokens");
        db.with_conn(|c| {
            c.execute(
                "UPDATE tasks SET created_at = datetime('now', '+1 day') WHERE id = 'a'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(related(&db, "a").is_empty());
    }

    #[test]
    fn a_task_that_already_has_the_link_or_is_tied_to_the_other_is_left_out() {
        let (db, init) = setup();
        titled(&db, "a", &init, "Rotate stale relay tokens");
        titled(&db, "b", &init, "Rotate stale relay tokens weekly");
        titled(&db, "c", &init, "Cleanup");
        link(&db, "c", "pr", "owner/repo#41", "Rotate stale relay tokens");
        assert_eq!(related(&db, "a").len(), 2);
        // The same pull request is already on this task: nothing to point at.
        link(&db, "a", "pr", "owner/repo#41", "Rotate stale relay tokens");
        assert_eq!(related(&db, "a").len(), 1);
        // A dependency between the two means somebody already related them.
        db.with_conn(|c| add_dependency(c, "a", "b", "test"))
            .unwrap();
        assert!(related(&db, "a").is_empty());
    }

    #[test]
    fn finished_archived_and_thin_tasks_get_nothing() {
        let (db, init) = setup();
        titled(&db, "a", &init, "Rotate stale relay tokens");
        titled(&db, "b", &init, "Rotate stale relay tokens weekly");
        assert_eq!(related(&db, "a").len(), 1);
        db.with_conn(|c| {
            update_task(
                c,
                "a",
                &TaskPatch {
                    status: Some(STATUS_COMPLETE.into()),
                    ..Default::default()
                },
                None,
            )
        })
        .unwrap();
        assert!(related(&db, "a").is_empty());
        // One distinctive word is too little to compare.
        titled(&db, "c", &init, "Fix tokens");
        titled(&db, "d", &init, "Tokens");
        assert!(related(&db, "c").is_empty());
        assert!(related(&db, "missing").is_empty());
    }

    #[test]
    fn a_duplicate_outranks_a_link_match_and_each_task_is_listed_once() {
        let (db, init) = setup();
        titled(&db, "a", &init, "Rotate stale relay tokens");
        titled(&db, "b", &init, "Rotate stale relay tokens weekly");
        link(&db, "b", "pr", "owner/repo#41", "Rotate stale relay tokens");
        let found = related(&db, "a");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, RELATED_DUPLICATE);
    }
}
