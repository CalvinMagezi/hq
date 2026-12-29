//! What the rest of HQ asks about full passes (the tool is [`crate::full_pass`]): whether one
//! runs, which computers it names, and how long a computer may keep its commands. Kept apart so
//! that the screen tool and the background runs need nothing the tool itself is built on.

use anyhow::Result;
use hq_core::config::is_own_host;
use hq_db::actors::{self, Kind as Caller};
use hq_db::full_passes::{self, Pass};
use hq_db::{Database, mcp_connector, principals};

/// What every pane of a pass is called, followed by the pass's id.
pub(crate) const PANE_PREFIX: &str = "full-";
/// The longest a computer keeps a pass's command with no word from HQ.
const LEASE_SECS: i64 = 30 * 60;

/// The pass a pane belongs to; `None` for any other pane.
pub fn pane_pass(pane: &str) -> Option<&str> {
    pane.strip_prefix(PANE_PREFIX)?
        .split_once('-')
        .map(|(id, _)| id)
}

/// How long from `now` a computer may keep a command of `pass` with no further word from HQ.
pub fn lease(pass: &Pass, now: i64) -> u64 {
    u64::try_from((pass.ends_at - now).clamp(1, LEASE_SECS)).unwrap_or(1)
}

/// Whether `actor` may still call HQ with what a pass needs: not paused, not disconnected.
pub(crate) fn still_allowed(db: &Database, actor: &str) -> Result<bool> {
    match actors::kind_of(actor) {
        Some(Caller::Grant) => db.with_conn(|c| {
            Ok(mcp_connector::list_grants(c, false, 0)?.iter().any(|g| {
                actors::grant(&g.id) == actor && matches!(g.grant_scope.as_str(), "full" | "agent")
            }))
        }),
        Some(Caller::AgentKey) => {
            db.with_conn(|c| Ok(principals::get(c, actor)?.is_some_and(|p| p.state == "active")))
        }
        _ => Ok(false),
    }
}

/// A pass found, ended here when its agent was paused or disconnected since.
fn checked(db: &Database, found: Option<Pass>, now: i64) -> Result<Option<Pass>> {
    match found {
        Some(pass) if !still_allowed(db, &pass.actor)? => {
            full_passes::end(db, &pass.id, now)?;
            Ok(None)
        }
        other => Ok(other),
    }
}

/// The pass `id`, while it runs.
pub fn running_pass(db: &Database, id: &str, now: i64) -> Result<Option<Pass>> {
    let found = full_passes::live_by_id(db, id, now)?;
    checked(db, found, now)
}

pub(crate) fn held_by(db: &Database, who: &str, now: i64) -> Result<Option<Pass>> {
    let found = full_passes::live_for(db, who, now)?;
    checked(db, found, now)
}

/// Whether `who` holds a pass that names the computer `host`, so its screen asks no card of its
/// own. HQ's own machine is never covered. Anything unreadable is not covered.
pub(crate) fn covers(db: &Database, who: &str, host: &str) -> bool {
    !host.is_empty()
        && !is_own_host(host)
        && host != "this-phone"
        && held_by(db, who, chrono::Utc::now().timestamp())
            .ok()
            .flatten()
            .is_some_and(|p| p.hosts.iter().any(|h| h == host))
}

/// Ends every pass and forgets every request (Stop everything). Their commands are closed with
/// the other background runs (`host_run::jobs::stop_all`).
pub fn end_all(db: &Database) -> Result<usize> {
    full_passes::end_all(db, chrono::Utc::now().timestamp())
}
