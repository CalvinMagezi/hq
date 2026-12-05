//! Following an update after the host was told to start it: wait for the new build to answer,
//! confirm it (which ends its probation, so the host does not put the old build back), resume the
//! helpers the restart stopped, and say how it ended. The host does the swap and the rollback on
//! its own; nothing here is needed for either, so a phone that goes offline mid-update changes
//! nothing but who confirms.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use serde_json::{Value, json};

use crate::agent_host::{AgentHostError, Host, UpdateOp};

/// How long HQ follows one update, and how often it looks. The host's own probation (five minutes
/// by default) ends well inside this, with a rollback if nobody confirmed.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub poll: Duration,
    pub total: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(3),
            total: Duration::from_secs(20 * 60),
        }
    }
}

/// What an update that was started is waiting for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    pub from_sha: String,
    pub to_sha: String,
    /// When the host's last finished update ended, before this one: a finish with another time is
    /// this update's.
    pub last_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The new build runs and was confirmed. `held` helpers were waiting to be resumed and
    /// `still_held` still are.
    Updated { held: usize, still_held: usize },
    /// The host went back to the old build.
    RolledBack(String),
    /// Nothing was swapped; the host says why.
    Failed(String),
    /// The new build runs but did not accept the confirmation. It puts the old build back by itself.
    Unconfirmed(String),
    /// The host did not answer in time.
    TimedOut,
}

/// What a follower needs from a host, so a test can stand in for one.
pub trait Link: Send + Sync + 'static {
    fn call(&self, op: UpdateOp, params: &Value) -> Result<Value, AgentHostError>;
    /// The host answers its ordinary calls: the new build is up, not merely listening.
    fn healthy(&self) -> bool;
    /// Helpers the host restored and holds until HQ supplies their environment.
    fn awaiting(&self) -> usize;
    /// Starts the held helpers whose sessions HQ knows.
    fn resume_held(&self);
}

#[derive(Clone)]
pub struct Live {
    host: Host,
    db: Arc<Database>,
}

impl Live {
    pub fn new(host: Host, db: Arc<Database>) -> Self {
        Self { host, db }
    }
}

impl Link for Live {
    fn call(&self, op: UpdateOp, params: &Value) -> Result<Value, AgentHostError> {
        self.host.update_call(op, params)
    }
    fn healthy(&self) -> bool {
        self.host.agents().is_ok()
    }
    fn awaiting(&self) -> usize {
        self.host.awaiting().map(|a| a.len()).unwrap_or(0)
    }
    fn resume_held(&self) {
        let rows = self
            .db
            .with_conn(|c| registry::list(c, Some(registry::STATUS_RUNNING), 200))
            .unwrap_or_default();
        crate::harness_session::resume_awaiting(&self.db, &rows, &self.host);
    }
}

static FOLLOWING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

/// One follower per host: a second approval for the same computer while one is under way would
/// only race the first.
pub struct Guard(String);

impl Guard {
    pub fn take(host: &str) -> Result<Self> {
        let mut set = FOLLOWING
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !set.insert(host.to_string()) {
            bail!("An update of {host} is already being followed. Look at host_update status.");
        }
        Ok(Self(host.to_string()))
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(set) = FOLLOWING.get() {
            set.lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&self.0);
        }
    }
}

fn sha_of(v: &Value) -> String {
    v.get("git_sha")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The same commit, tolerating a short and a long form of its hash.
fn same_sha(a: &str, b: &str) -> bool {
    let n = a.len().min(b.len());
    n >= 7
        && a.get(..n)
            .zip(b.get(..n))
            .is_some_and(|(x, y)| x.eq_ignore_ascii_case(y))
}

fn failure(e: AgentHostError) -> anyhow::Error {
    match e {
        AgentHostError::Unreachable { host, detail } => {
            anyhow::anyhow!("{host} did not answer: {detail}")
        }
        AgentHostError::Api { code, message } => anyhow::anyhow!("{code}: {message}"),
    }
}

/// Looks once more at what the host runs and what the channel offers, refuses anything that is not
/// exactly the change the owner approved, then tells the host to start. Blocks.
pub fn begin(link: &impl Link, from: &str, to: &str, force: bool) -> Result<Started> {
    let status = link.call(UpdateOp::Status, &json!({})).map_err(failure)?;
    let last_at = status["update"]["last"]["at"].as_i64();
    let found = link.call(UpdateOp::Check, &json!({})).map_err(failure)?;
    let running = found["current"]["version"].as_str().unwrap_or_default();
    if running != from {
        bail!(
            "The host runs {running}, not {from}: what the owner approved is out of date. Run check again and ask again."
        );
    }
    let offered = found["latest"]["version"].as_str().unwrap_or_default();
    if offered != to {
        bail!(
            "The {} channel now offers {}, not {to}: what the owner approved is out of date. Run check again and ask again.",
            found["channel"].as_str().unwrap_or("release"),
            if offered.is_empty() {
                "nothing"
            } else {
                offered
            },
        );
    }
    if !found["can_update"].as_bool().unwrap_or(false) {
        bail!(
            "The host cannot update now: {}. Fix that and run `host_update` check again, or ask the owner",
            found["cannot_because"]
                .as_str()
                .unwrap_or("the host did not say why")
        );
    }
    let busy = &found["busy"];
    let held: Vec<String> = [
        ("working", "working"),
        ("blocked", "waiting for an answer"),
        ("commands", "running a command"),
    ]
    .into_iter()
    .filter_map(|(k, what)| {
        busy[k]
            .as_u64()
            .filter(|n| *n > 0)
            .map(|n| format!("{n} {what}"))
    })
    .collect();
    if !held.is_empty() && !force {
        bail!(
            "Not updating: {} on that computer would be cut off by the restart. Wait for them to finish, or ask the owner whether to go ahead anyway (force).",
            held.join(", ")
        );
    }
    link.call(
        UpdateOp::Apply,
        &json!({ "to": to, "from": from, "force": force }),
    )
    .map_err(failure)?;
    Ok(Started {
        from_sha: sha_of(&found["current"]),
        to_sha: sha_of(&found["latest"]),
        last_at,
    })
}

/// Waits for the update to end one way or the other. Blocks for up to `timing.total`.
pub fn follow(link: &impl Link, started: &Started, timing: &Timing) -> Outcome {
    let deadline = Instant::now() + timing.total;
    while Instant::now() < deadline {
        std::thread::sleep(timing.poll);
        // A host that is restarting does not answer: that is the expected middle of an update.
        let Ok(status) = link.call(UpdateOp::Status, &json!({})) else {
            continue;
        };
        let update = &status["update"];
        let running = status["build_sha"].as_str().unwrap_or_default();
        if let Some(done) = finished(update, started)
            && !same_sha(running, &started.to_sha)
        {
            return done;
        }
        if same_sha(running, &started.to_sha) {
            if !link.healthy() {
                continue;
            }
            return confirm(link, started, update, timing);
        }
        if update["state"] == "failed" {
            return Outcome::Failed(
                update["error"]
                    .as_str()
                    .unwrap_or("the host did not say why")
                    .to_string(),
            );
        }
    }
    Outcome::TimedOut
}

/// The journal's last finished update, when it is the one this follower started.
fn finished(update: &Value, started: &Started) -> Option<Outcome> {
    let last = update.get("last").filter(|l| !l.is_null())?;
    if last["at"].as_i64() == started.last_at
        || !same_sha(&sha_of(&last["to"]), &started.to_sha)
        || !same_sha(&sha_of(&last["from"]), &started.from_sha)
    {
        return None;
    }
    let reason = last["reason"].as_str().unwrap_or("no reason was recorded");
    match last["outcome"].as_str()? {
        "rolled_back" => Some(Outcome::RolledBack(reason.to_string())),
        "not_started" => Some(Outcome::RolledBack(
            "the new build never started, so the old one is still running".to_string(),
        )),
        _ => None,
    }
}

fn confirm(link: &impl Link, started: &Started, update: &Value, timing: &Timing) -> Outcome {
    let confirmed = match link.call(UpdateOp::Confirm, &json!({ "to_sha": started.to_sha })) {
        Ok(_) => true,
        // A confirmation that already went through (a second follower, a retry after a lost reply).
        Err(AgentHostError::Api { code, .. }) if code == "nothing_to_confirm" => {
            update["pending"].is_null()
                && update["last"]["outcome"] == "confirmed"
                && same_sha(&sha_of(&update["last"]["to"]), &started.to_sha)
        }
        Err(e) => return Outcome::Unconfirmed(failure(e).to_string()),
    };
    if !confirmed {
        return Outcome::Unconfirmed("the host had nothing waiting to be confirmed".into());
    }
    let held = link.awaiting();
    let mut left = held;
    for _ in 0..6 {
        if left == 0 {
            break;
        }
        link.resume_held();
        left = link.awaiting();
        if left > 0 {
            std::thread::sleep(timing.poll);
        }
    }
    Outcome::Updated {
        held,
        still_held: left,
    }
}

/// One inbox note saying how the update ended.
pub fn announce(db: &Database, host: &str, from: &str, to: &str, outcome: &Outcome) {
    let (title, body) = note(host, from, to, outcome);
    let item = ValueItem::new("host-update", ValueKind::Fyi, title, body);
    if let Err(e) = hq_db::value_items::insert(db, &item) {
        tracing::warn!(error = %e, "could not leave the host update note");
    }
}

pub fn note(host: &str, from: &str, to: &str, outcome: &Outcome) -> (String, String) {
    match outcome {
        Outcome::Updated { held, still_held } => (
            format!("{host} updated to {to}"),
            match (*held, *still_held) {
                (0, _) => format!(
                    "The host on {host} now runs {to} (it ran {from}). No helpers were waiting to be resumed."
                ),
                (h, 0) => format!(
                    "The host on {host} now runs {to} (it ran {from}). {h} helper(s) the restart stopped were resumed."
                ),
                (h, s) => format!(
                    "The host on {host} now runs {to} (it ran {from}). {} of {h} helper(s) were resumed; {s} are still held and HQ keeps trying.",
                    h - s
                ),
            },
        ),
        Outcome::RolledBack(why) => (
            format!("{host} went back to {from}"),
            format!(
                "The update to {to} did not hold, so the host on {host} put {from} back and runs it again: {why}. Nothing else changed."
            ),
        ),
        Outcome::Failed(why) => (
            format!("{host} was not updated"),
            format!("The host on {host} could not install {to} and still runs {from}: {why}"),
        ),
        Outcome::Unconfirmed(why) => (
            format!("{host} runs {to} but could not be confirmed"),
            format!(
                "The new build started on {host} but would not take HQ's confirmation ({why}). The host puts {from} back by itself if it is not confirmed within its window; look at host_update status."
            ),
        ),
        Outcome::TimedOut => (
            format!("{host} did not answer after the update"),
            format!(
                "HQ lost the host on {host} while it updated from {from} to {to} and waited twenty minutes. The host puts {from} back by itself if the new build is not confirmed; check that the computer is awake and online, then look at host_update status."
            ),
        ),
    }
}
