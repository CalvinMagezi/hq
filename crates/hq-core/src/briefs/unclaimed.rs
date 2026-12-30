//! The morning brief's work with no claim: pull requests that name a task nobody held, and how
//! many name no task.

use super::*;

/// A pull request that names a task nobody, or somebody else, held. Ids only.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UnclaimedRef {
    /// `owner/repo#12`.
    pub pr: String,
    pub task_id: String,
    pub display_id: String,
}

pub(super) fn unclaimed(s: &Signals) -> Option<Group> {
    let rows = s
        .unclaimed
        .iter()
        .map(|u| {
            row(
                format!("unclaimed:{}:{}", u.pr, u.display_id),
                format!(
                    "{} has work on {} with no claim",
                    one_line(&u.pr),
                    u.display_id
                ),
                Some(&format!("task:{}", u.task_id)),
            )
        })
        .collect();
    group(Section::Unclaimed, rows)
}

pub(super) fn unnamed_row(s: &Signals) -> Option<Row> {
    let text = match s.unnamed_prs {
        0 => return None,
        1 => "1 pull request names no task".to_string(),
        n => format!("{n} pull requests name no task"),
    };
    Some(row(
        format!("unclaimed:unnamed:{}", s.unnamed_prs),
        text,
        None,
    ))
}
