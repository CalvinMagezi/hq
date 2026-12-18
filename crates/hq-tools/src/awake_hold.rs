//! Keeps a computer awake while HQ has a job live on it.
//!
//! The built-in host can hold a sleep assertion while an agent process runs
//! (`agent_host.keep_awake`). A job is longer than its agents: a job card the owner approved keeps
//! going between helpers (a builder waits for a lane, a review waits to start, CI runs on a pull
//! request), and a Mac that naps in those gaps ends a CI watch (`pr_watch` gives up on a computer
//! it cannot read for half an hour) and costs the night. HQ knows what is live, the host does not,
//! so HQ asks: once a minute, from the session supervisor's tick, it tells each computer with live
//! work "stay awake until this card ends" (`host.hold_awake`).
//!
//! What counts as live work, all read from tables HQ already keeps:
//! * a job card in force, for its whole time (`job_cards`). The queued builders, the reviews and
//!   the refill waits of a card all live inside it, so the card covers them and ends them;
//! * a pipeline CI watch (`pr_watches` with a branch), until the watch's own expiry. A watch the
//!   owner asked for in chat is not counted: nothing is waiting on it overnight.
//!
//! Safe by construction: the hold is a lease. The host drops it by itself a few minutes after the
//! last ask (`hq_host::HOLD_LEASE_SECS`) and never past the end time HQ named, so a card that
//! ends, a phone that sleeps or an HQ that stops all let the machine sleep again. The host's
//! owner can turn it off (`agent_host.hold_for_jobs: false`); a host that says no, or is too old to
//! know the call, is remembered and shown, never retried in a loop. Nothing here is on a turn's hot
//! path: it runs on the daemon tick, side by side per computer, each bounded, and a failure is
//! logged and never costs the tick anything. Nothing leaves the owner's devices.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;
use hq_db::{Database, job_cards, pr_watches};
use serde_json::{Value, json};

use crate::agent_host::{AgentHostError, Host};

/// Longest one computer gets to answer; computers are asked side by side.
const ASK_BOUND: Duration = Duration::from_secs(8);

/// Something live that wants a computer awake until `until`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    /// The computer's name, or `None` for the configured default.
    pub host: Option<String>,
    /// When the reason ends, in seconds since 1970.
    pub until: i64,
    /// Plain words, without a time: HQ sends the same words each minute.
    pub reason: String,
}

/// Everything live that wants a computer awake at `now`, one entry per reason.
pub fn needs(db: &Database, now: i64) -> Result<Vec<Need>> {
    let mut out: Vec<Need> = job_cards::active(db, now)?
        .into_iter()
        .map(|c| Need {
            host: Some(c.host).filter(|h| !h.is_empty()),
            until: c.ends_at,
            reason: format!("job card for {}", c.repo),
        })
        .collect();
    out.extend(
        pr_watches::watching(db)?
            .into_iter()
            .filter(|w| w.branch.is_some() && w.expires_at > now)
            .map(|w| Need {
                host: w.host,
                until: w.expires_at,
                reason: "CI watch on a pipeline pull request".to_string(),
            }),
    );
    Ok(out)
}

/// What a computer was last told, and what it said, for `host_overview` and the logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// Held awake until `until` for `reason`.
    Held { until: i64, reason: String },
    /// The computer's host said no (its owner turned the hold off).
    Refused(String),
    /// The computer's host is older than HQ and does not know the call.
    TooOld,
    /// The computer did not answer; nothing to hold while it sleeps.
    Silent(String),
}

impl Standing {
    /// One short line in plain words, for the owner.
    pub fn line(&self, now: i64) -> String {
        match self {
            Standing::Held { until, reason } => {
                let mins = ((until - now).max(0) + 59) / 60;
                format!("held awake for the {reason}, at most {mins} more minutes")
            }
            Standing::Refused(why) => format!("not held awake: {why}"),
            Standing::TooOld => {
                "not held awake: this computer's host is older than HQ, update it".to_string()
            }
            Standing::Silent(_) => "not held awake: the computer did not answer".to_string(),
        }
    }
}

static STANDING: Mutex<BTreeMap<String, Standing>> = Mutex::new(BTreeMap::new());

fn standing_map() -> std::sync::MutexGuard<'static, BTreeMap<String, Standing>> {
    STANDING.lock().unwrap_or_else(|p| p.into_inner())
}

/// What HQ last arranged for `host`, `None` when it has asked for nothing.
pub fn standing(host: &str) -> Option<Standing> {
    standing_map().get(host).cloned()
}

/// The `awake` field of a host's row in `host_overview`: `null` when HQ holds nothing there.
pub fn overview_field(host: &str, now: i64) -> Value {
    match standing(host) {
        None => Value::Null,
        Some(s) => json!({
            "held": matches!(s, Standing::Held { .. }),
            "note": s.line(now),
        }),
    }
}

/// What one pass did, for the log and the tests.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Computers asked to stay awake.
    pub held: Vec<String>,
    /// Computers let go because nothing is live on them any more.
    pub released: Vec<String>,
}

/// One computer's need, after merging every reason that names it: the latest end wins and names
/// its reason.
fn merged(needs: Vec<(String, Need)>) -> BTreeMap<String, Need> {
    let mut by_host: BTreeMap<String, Need> = BTreeMap::new();
    for (name, need) in needs {
        match by_host.get(&name) {
            Some(have) if have.until >= need.until => {}
            _ => {
                by_host.insert(name, need);
            }
        }
    }
    by_host
}

fn standing_of(
    answer: Result<crate::agent_host::AwakeAnswer, AgentHostError>,
    need: &Need,
) -> Standing {
    match answer {
        Ok(a) if a.honoured => Standing::Held {
            until: need.until,
            reason: need.reason.clone(),
        },
        Ok(a) => Standing::Refused(a.why.unwrap_or_else(|| "the host said no".to_string())),
        Err(AgentHostError::Api { code, .. })
            if code == "unsupported" || code == "unknown_method" =>
        {
            Standing::TooOld
        }
        Err(e) => Standing::Silent(e.to_string()),
    }
}

/// Asks every computer with live work to stay awake, and lets go of the ones with none. Blocks:
/// run it on a blocking thread. `resolve` turns a computer's name (`None`: the default) into a
/// host. Never fails the caller; a computer that cannot be asked is shown as such.
pub fn pass(db: &Database, resolve: &dyn Fn(Option<&str>) -> Result<Host>, now: i64) -> Report {
    let wanted = match needs(db, now) {
        Ok(n) => n,
        Err(e) => {
            tracing::warn!(error = %e, "awake-hold: live work not read");
            return Report::default();
        }
    };
    let mut hosts: BTreeMap<String, Host> = BTreeMap::new();
    let mut named = Vec::new();
    for need in wanted {
        match resolve(need.host.as_deref()) {
            Ok(host) => {
                let name = host.name().to_string();
                hosts.entry(name.clone()).or_insert(host);
                named.push((name, need));
            }
            Err(e) => {
                tracing::debug!(host = ?need.host, error = %e, "awake-hold: computer not found")
            }
        }
    }
    let wanted = merged(named);
    // Computers HQ held before and no longer needs: asked to let go, side by side with the rest.
    let before: Vec<String> = standing_map()
        .iter()
        .filter(|(_, s)| matches!(s, Standing::Held { .. }))
        .map(|(h, _)| h.clone())
        .collect();
    let mut release: Vec<(String, Host)> = Vec::new();
    for name in before.into_iter().filter(|h| !wanted.contains_key(h)) {
        match resolve(Some(&name)) {
            Ok(host) => release.push((name, host)),
            Err(_) => {
                standing_map().remove(&name);
            }
        }
    }

    let mut report = Report::default();
    std::thread::scope(|scope| {
        let asks: Vec<_> = wanted
            .iter()
            .filter_map(|(name, need)| {
                let host = hosts.get(name)?.with_command_timeout_dyn(ASK_BOUND);
                Some(scope.spawn(move || {
                    (
                        name.clone(),
                        standing_of(host.hold_awake(need.until, &need.reason), need),
                    )
                }))
            })
            .collect();
        let lets_go: Vec<_> = release
            .iter()
            .map(|(name, host)| {
                let host = host.with_command_timeout_dyn(ASK_BOUND);
                scope.spawn(move || {
                    // A release that does not arrive costs the host's lease, a few minutes.
                    let _ = host.hold_awake(0, "");
                    name.clone()
                })
            })
            .collect();
        for ask in asks {
            let Ok((name, now_standing)) = ask.join() else {
                continue;
            };
            let held = matches!(now_standing, Standing::Held { .. });
            let changed = standing_map().insert(name.clone(), now_standing.clone());
            if changed.as_ref() != Some(&now_standing) {
                tracing::info!(host = %name, line = %now_standing.line(now), "awake-hold: standing changed");
            }
            if held {
                report.held.push(name);
            }
        }
        for name in lets_go.into_iter().filter_map(|h| h.join().ok()) {
            standing_map().remove(&name);
            tracing::info!(host = %name, "awake-hold: nothing live, the computer may sleep");
            report.released.push(name);
        }
    });
    // A computer no longer wanted that was not held (it refused, or never answered) is forgotten:
    // the next live job asks it afresh.
    standing_map().retain(|h, s| wanted.contains_key(h) || matches!(s, Standing::Held { .. }));
    report
}

#[cfg(test)]
mod tests;
