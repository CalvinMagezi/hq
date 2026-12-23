//! Work intake: landing what a source hands over. An [`Adapter`] reads one source and turns each
//! thing into an item with a plan made by rules (`hq_core::intake`); the [`Router`] lands it once:
//! a note, tasks the owner has not yet accepted, or a counted skip. No model is called here.
//!
//! Nothing lands twice, in three ways: the source's own id (`intake_items`), the same title and
//! date from another source (fingerprint), and a note or task that already exists (a note naming
//! the document or carrying the same date and title; a task with the same `external_id`).

pub mod calendar;
#[cfg(test)]
mod calendar_tests;
pub mod captions;
#[cfg(test)]
mod captions_tests;
pub mod gws;
pub mod meetings;
#[cfg(test)]
mod meetings_tests;
pub mod new_meeting;
#[cfg(test)]
mod new_meeting_tests;
mod router;
#[cfg(test)]
mod tests;

pub use router::{Adapter, Changes, Landed, PROPOSED_BY, Report, Router, run};

/// Proposed tasks from intake that the owner has not kept (lifted) or dropped (closed).
pub fn waiting_proposals(db: &hq_db::Database) -> anyhow::Result<usize> {
    use hq_db::tasks as t;
    let tagged = db.with_conn(|c| {
        t::list_tasks(
            c,
            &t::TaskFilter {
                tag: Some(t::TAG_PROPOSED.into()),
                ..Default::default()
            },
        )
    })?;
    Ok(tagged
        .iter()
        .filter(|task| {
            task.hold.as_deref() == Some(t::HOLD_PROPOSED) && task.status != t::STATUS_COMPLETE
        })
        .count())
}
