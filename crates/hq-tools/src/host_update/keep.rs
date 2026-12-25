//! HQ keeps the owner's other computers up to date by itself.
//!
//! HQ moves several times a day and its own machine follows the releases, but a laptop's host stays
//! on the build it was given. An old host refuses what HQ has learned since (a sealed command, for
//! one), and every such refusal used to end as a question for the owner. So a host that is too old
//! (the same test that raises the out-of-date item, `host_builds::behind`) is told to take the
//! release its own channel offers.
//!
//! No model takes part and nothing here chooses a build: the host downloads, checks the signature,
//! refuses a downgrade and goes back by itself when the new build fails, exactly as when the owner
//! asks for it in chat. It is never forced, so it waits while a helper or a command runs there. The
//! computer HQ itself runs on is left to its own updater.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use hq_db::Database;
use hq_db::host_builds::HostBuild;

use super::{Outcome, Timing, follow};
use crate::agent_host::{Host, UpdateOp};
use crate::host_builds::{Build, Reading, behind, record};

/// Until the next try after a host said no: it is busy, or offers nothing newer.
const TRY_AGAIN_SECS: i64 = 30 * 60;
/// After an update that did not hold. The host itself skips a build that failed for a day.
const AFTER_A_FAILURE_SECS: i64 = 6 * 60 * 60;

/// Hosts whose last look said they cannot take a release (their update is off, or they were built
/// from source): the owner is told about those (`host_builds::behind`).
static CANNOT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static NOT_BEFORE: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();

fn wait_until(host: &str, at: i64) {
    let mut times = NOT_BEFORE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    times.insert(host.to_string(), at);
}

fn may_try(host: &str, now: i64) -> bool {
    let times = NOT_BEFORE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    times.get(host).is_none_or(|at| now >= *at)
}

fn cannot(host: &str, is_so: bool) {
    let mut set = CANNOT
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if is_so {
        set.insert(host.to_string());
    } else {
        set.remove(host);
    }
}

/// Whether HQ keeps `host` up to date by itself, so the owner need not hear that it is behind.
pub fn sees_to(host: &str) -> bool {
    super::keeps_others_current()
        && !hq_core::config::is_own_host(host)
        && !CANNOT
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(host)
}

/// The hosts to bring up to date now: too old by the last look, on another computer, and not tried
/// a moment ago.
pub fn due(rows: &[HostBuild], own: &Build, now: i64) -> Vec<String> {
    rows.iter()
        .filter(|r| behind::is_stale(r, own, now) && !hq_core::config::is_own_host(&r.host))
        .filter(|r| may_try(&r.host, now))
        .map(|r| r.host.clone())
        .collect()
}

/// Why an update was not started.
#[derive(Debug, PartialEq, Eq)]
enum NotNow {
    /// Busy, away, or nothing newer: the next look may differ.
    Later(String),
    /// The host cannot take a release at all.
    Cannot(String),
}

/// Starts the update on one host: `Ok` with the two versions and what to follow. Blocks.
fn start(link: &impl follow::Link) -> Result<(String, String, follow::Started), NotNow> {
    let found = link
        .call(UpdateOp::Check, &serde_json::json!({}))
        .map_err(|e| NotNow::Later(super::brief(&e)))?;
    let version = |side: &str| found[side]["version"].as_str().unwrap_or_default();
    let (from, to) = (version("current"), version("latest"));
    if from.is_empty() || to.is_empty() || from == to {
        return Err(NotNow::Later("its channel has nothing newer".into()));
    }
    if !found["can_update"].as_bool().unwrap_or(false) {
        let why = found["cannot_because"].as_str().unwrap_or_default();
        return Err(NotNow::Cannot(why.to_string()));
    }
    let started = follow::begin(link, from, to, false).map_err(|e| NotNow::Later(e.to_string()))?;
    Ok((from.to_string(), to.to_string(), started))
}

/// Brings `host` up to date and follows it to the end. Blocks for as long as that takes (up to
/// twenty minutes), so it gets a thread of its own. The owner hears about it only when it failed.
fn bring_up(db: &Arc<Database>, host: Host, now: i64) {
    let name = host.name().to_string();
    let Ok(_guard) = follow::Guard::take(&name) else {
        return;
    };
    wait_until(&name, now + TRY_AGAIN_SECS);
    let link = follow::Live::new(host, db.clone());
    let (from, to, started) = match start(&link) {
        Ok(s) => {
            cannot(&name, false);
            s
        }
        Err(why) => {
            cannot(&name, matches!(why, NotNow::Cannot(_)));
            tracing::info!(host = %name, ?why, "host-keep: not updated now");
            return;
        }
    };
    tracing::info!(host = %name, %from, %to, "host-keep: updating");
    let outcome = follow::follow(&link, &started, &Timing::default());
    let ended = chrono::Utc::now().timestamp();
    if matches!(outcome, Outcome::Updated { .. }) {
        let landed = Build {
            version: to,
            git_sha: started.to_sha.clone(),
        };
        record(db, &name, &Reading::Build(landed), ended);
        return;
    }
    wait_until(&name, ended + AFTER_A_FAILURE_SECS);
    follow::announce(db, &name, &from, &to, &outcome);
}

/// Starts an update on every host that is due, each on its own thread, and returns at once.
pub fn pass(db: &Arc<Database>, hosts: Vec<Host>, own: &Build, now: i64) -> anyhow::Result<usize> {
    if !super::keeps_others_current() {
        return Ok(0);
    }
    let due = due(&hq_db::host_builds::list(db)?, own, now);
    let mut begun = 0;
    for host in hosts
        .into_iter()
        .filter(|h| due.iter().any(|d| d == h.name()))
    {
        let db = db.clone();
        std::thread::Builder::new()
            .name("host-keep".into())
            .spawn(move || bring_up(&db, host, now))?;
        begun += 1;
    }
    Ok(begun)
}

#[cfg(test)]
mod tests;
