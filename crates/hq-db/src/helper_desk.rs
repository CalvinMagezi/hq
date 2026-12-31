//! What HQ's helper desk has done about a blocked session, kept in the session's own event log.
//! The web server's desk writes it and the daemon's supervisor reads it, so the owner is not told
//! twice about one block, nor told while HQ is still answering it.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::harness_sessions_registry as registry;

const EVENT: &str = "desk";

/// Where the desk stands on one block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    /// A model is reading the prompt now.
    Looking,
    /// Nothing is really being asked yet, so the desk looks again later.
    Waiting,
    /// The desk answered the helper.
    Answered,
    /// The owner has a card for it that they can answer on the spot.
    Asked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// The id of the `blocked` or `question` event this is about.
    pub block: i64,
    pub step: Step,
    /// How many times the desk has looked at this block.
    pub tries: u32,
    /// Unix seconds.
    pub at: i64,
}

/// The id of the session's newest block, if it ever blocked.
pub fn latest_block(c: &Connection, session_id: &str) -> Result<Option<i64>> {
    Ok(c.query_row(
        "SELECT id FROM harness_session_events
         WHERE session_id = ?1 AND kind IN ('blocked', 'question') ORDER BY id DESC LIMIT 1",
        params![session_id],
        |r| r.get(0),
    )
    .optional()?)
}

/// Whether the command policy handed the newest block to the owner.
pub fn escalated(c: &Connection, session_id: &str, block: i64) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM harness_session_events
         WHERE session_id = ?1 AND kind = 'escalation' AND id > ?2)",
        params![session_id, block],
        |r| r.get(0),
    )?)
}

pub fn record(c: &Connection, session_id: &str, note: Note) -> Result<()> {
    let detail = serde_json::to_string(&note)?;
    registry::record_event(c, session_id, EVENT, "hq", Some(&detail))
}

/// The desk's newest note about `block`.
pub fn note(c: &Connection, session_id: &str, block: i64) -> Result<Option<Note>> {
    let detail: Option<Option<String>> = c
        .query_row(
            "SELECT detail FROM harness_session_events
             WHERE session_id = ?1 AND kind = ?2 AND id > ?3 ORDER BY id DESC LIMIT 1",
            params![session_id, EVENT, block],
            |r| r.get(0),
        )
        .optional()?;
    Ok(detail
        .flatten()
        .and_then(|d| serde_json::from_str::<Note>(&d).ok())
        .filter(|n| n.block == block))
}

/// How long an unfinished desk note keeps the supervisor quiet. Past it the desk is taken to be
/// gone, and the owner is told the old way.
const HOLD_SECS: i64 = 20 * 60;

/// Whether the desk has the newest block in hand, so nobody else should raise it.
pub fn holds(c: &Connection, session_id: &str, now: i64) -> Result<bool> {
    let Some(block) = latest_block(c, session_id)? else {
        return Ok(false);
    };
    Ok(
        note(c, session_id, block)?
            .is_some_and(|n| n.step == Step::Asked || now - n.at < HOLD_SECS),
    )
}
