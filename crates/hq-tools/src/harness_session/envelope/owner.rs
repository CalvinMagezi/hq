//! The owner's Pause and Resume for one helper or a whole team (`docs/security/JOB_ENVELOPES.md`).
//!
//! Only the owner's authenticated web routes call these. No tool, helper or connector names them,
//! and a test in `hq-web` (`envelope_api`) fails if one does: pausing narrows what a helper may do,
//! but resuming widens it back, so resume is the owner's alone.
//!
//! Pausing a helper also pauses and stops the helpers started for it, exactly as stopping it
//! already stops them, and one Resume on the lead brings the whole team back.

use super::*;

/// Longest team chain walked, far above any real team depth.
const MAX_DEPTH: usize = 8;

/// The running helpers started for `root`, and theirs.
fn descendants(db: &Database, root: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut frontier = vec![root.to_string()];
    for _ in 0..MAX_DEPTH {
        let mut next = Vec::new();
        for parent in &frontier {
            let kids = db
                .with_conn(|c| registry::running_children(c, parent))
                .unwrap_or_default();
            next.extend(kids.into_iter().map(|k| k.id));
        }
        out.extend(next.iter().cloned());
        frontier = next;
        if frontier.is_empty() {
            break;
        }
    }
    out
}

/// What a Pause did: the helpers now paused (the one asked about first) and any that could not be
/// stopped yet (the sweep keeps trying; they are paused all the same).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Paused {
    pub paused: Vec<String>,
    pub not_stopped: Vec<String>,
}

/// Pauses `session` and its team, then stops what runs. The pause is recorded first, so nothing
/// the card pre-approved applies from this moment, whether or not the stop succeeds.
pub fn pause(db: &Arc<Database>, session: &str, now: i64) -> Result<Paused> {
    let Some(row) = db.with_conn(|c| registry::get(c, session))? else {
        bail!("no helper '{session}'");
    };
    let card = job_cards::card_of_session(db, &row.id).ok().flatten();
    let team = descendants(db, session);
    let mut out = Paused::default();
    for (i, id) in std::iter::once(session.to_string()).chain(team).enumerate() {
        let root = (i > 0).then_some(session);
        helper_pauses::pause_with(
            db,
            &id,
            card.as_deref(),
            (helper_pauses::BY_OWNER, "paused by you", root),
            now,
        )?;
        out.paused.push(id);
    }
    if row.status == registry::STATUS_RUNNING
        && let Err(e) = super::super::control::stop(db, session)
    {
        tracing::warn!(session, error = %e, "job envelope: a paused helper was not stopped yet");
        out.not_stopped.push(session.to_string());
    }
    Ok(out)
}

/// Lifts the pause of `session` and its team and brings each helper back with its conversation.
/// Returns the helpers that were resumed and those that could not be (still paused no longer: the
/// owner can resume them by hand).
pub async fn resume(
    db: &Arc<Database>,
    session: &str,
    now: i64,
) -> Result<(Vec<String>, Vec<String>)> {
    let ids = helper_pauses::resume_team(db, session, now)?;
    if ids.is_empty() {
        bail!("helper {session} is not paused");
    }
    let (mut back, mut failed) = (Vec::new(), Vec::new());
    for id in ids {
        let note = "The owner resumed you. Carry on with your task.";
        match super::super::control::resume(db, &id, Some(note)).await {
            Ok(_) => back.push(id),
            Err(e) => {
                tracing::warn!(session = %id, error = %e, "job envelope: a resumed helper did not come back");
                failed.push(id);
            }
        }
    }
    Ok((back, failed))
}
