//! Which computers HQ can reach and which build each runs, kept fresh in the background and said
//! to the owner's chat in one short line a turn, so HQ notices a mismatch without asking.
//!
//! The line is skipped when every host answers and runs HQ's own build. It is read from the
//! device's own table (`hq_db::host_builds`), costs no call on a turn, and names no one but the
//! owner's own computers. It never becomes a push or an inbox item: a host that is behind is news
//! for the chat, a host that is broken is the session supervisor's alert.

use std::time::Duration;

use hq_db::Database;
use hq_db::host_builds::{self, HostBuild};
use serde_json::{Value, json};

use crate::agent_host::{AgentHostError, Host, UpdateOp};

/// A look older than this is not repeated to the model: it would be a guess.
const FRESH_SECS: i64 = 60 * 60;
/// A host that has not answered for this long is dropped from the line rather than nagged about.
const FORGET_OFFLINE_SECS: i64 = 7 * 24 * 60 * 60;
/// Longest one host gets to answer; hosts are asked side by side.
const ASK_BOUND: Duration = Duration::from_secs(8);

/// A build, as the owner reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    pub version: String,
    pub git_sha: String,
}

impl Build {
    /// This process's own build.
    pub fn own() -> Self {
        Self {
            version: hq_core::build_info::version().to_string(),
            git_sha: hq_core::build_info::git_sha().to_string(),
        }
    }
}

/// `main.824` for `0.9.1-main.824`, the version otherwise, the short commit when there is no version.
pub fn short(version: &str, git_sha: &str) -> String {
    if let Some((_, channel)) = version.split_once('-') {
        return channel.to_string();
    }
    match (version.is_empty(), git_sha.get(..7)) {
        (false, _) => version.to_string(),
        (true, Some(sha)) => sha.to_string(),
        (true, None) => "unknown".to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Same,
    Behind,
    Ahead,
    Different,
}

fn same_commit(a: &str, b: &str) -> bool {
    let n = a.len().min(b.len());
    n >= 7
        && a.get(..n)
            .zip(b.get(..n))
            .is_some_and(|(x, y)| x.eq_ignore_ascii_case(y))
}

/// The first release whose Mac `hq` looks for updates in the Mac list. An older one reads the
/// shared list, which no longer carries Mac builds, so it can never update itself.
pub(crate) const FIRST_MAC_POINTER_BUILD: u64 = 1563;

/// `1654` for `0.9.2-main.1654`; `None` for any other kind of version.
pub(crate) fn main_build(version: &str) -> Option<u64> {
    version.rsplit_once("-main.")?.1.parse().ok()
}

/// The numbers of a release version such as `0.9.1-main.824`, or `None` for one with no channel
/// build number (a source build counts as newer than every release of its line, so it has no order).
fn sequence(version: &str) -> Option<Vec<u64>> {
    version.split_once('-')?;
    let nums: Vec<u64> = version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.parse().ok())
        .collect();
    (nums.len() >= 2).then_some(nums)
}

fn standing(own: &Build, host: &Build) -> Standing {
    let known_sha = !own.git_sha.is_empty() && own.git_sha != "unknown" && !host.git_sha.is_empty();
    if known_sha && same_commit(&own.git_sha, &host.git_sha) {
        return Standing::Same;
    }
    if !known_sha && !host.version.is_empty() && own.version == host.version {
        return Standing::Same;
    }
    match (sequence(&own.version), sequence(&host.version)) {
        (Some(o), Some(h)) if o != h => {
            if h < o {
                Standing::Behind
            } else {
                Standing::Ahead
            }
        }
        _ => Standing::Different,
    }
}

fn label(host: &str) -> &str {
    if hq_core::config::is_own_host(host) {
        "this computer's host"
    } else {
        host
    }
}

/// The one line, or `None` when every host answers on HQ's own build (or there is nothing to say).
pub fn line(rows: &[HostBuild], own: &Build, now: i64) -> Option<String> {
    let mut parts = Vec::new();
    let mut matters = false;
    let mut behind = false;
    for r in rows {
        if now - r.checked_at > FRESH_SECS {
            continue;
        }
        let name = label(&r.host);
        let host = Build {
            version: r.version.clone(),
            git_sha: r.git_sha.clone(),
        };
        if r.reachable {
            let shown = short(&r.version, &r.git_sha);
            match standing(own, &host) {
                Standing::Same => parts.push(format!("{name} {shown}")),
                other => {
                    matters = true;
                    behind |= other == Standing::Behind;
                    let word = match other {
                        Standing::Behind => "behind",
                        Standing::Ahead => "ahead",
                        _ => "different build",
                    };
                    parts.push(format!("{name} {shown} ({word})"));
                }
            }
        } else {
            let Some(answered) = r.answered_at else {
                matters = true;
                parts.push(format!("{name} not answering"));
                continue;
            };
            if now - answered > FORGET_OFFLINE_SECS {
                continue;
            }
            matters = true;
            parts.push(format!(
                "{name} not answering (last ran {})",
                short(&r.version, &r.git_sha)
            ));
        }
    }
    if !matters {
        return None;
    }
    let mut text = format!(
        "Builds: HQ {} \u{b7} {}",
        short(&own.version, &own.git_sha),
        parts.join(" \u{b7} ")
    );
    if behind {
        text.push_str(". A host that is behind can be updated with host_update.");
    }
    Some(text)
}

/// The line for this turn from what the device last recorded, or `None`.
pub fn context_line(db: &Database) -> Option<String> {
    let rows = host_builds::list(db).ok()?;
    line(&rows, &Build::own(), chrono::Utc::now().timestamp())
}

/// What one look at a host found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    Build(Build),
    /// It answered but is too old to name its commit.
    VersionOnly(String),
    Silent,
}

/// Asks one host what it runs. A host that does not know the question still says its version.
pub fn read(host: &Host) -> Reading {
    match host.update_call(UpdateOp::Status, &json!({})) {
        Ok(status) => reading_of(&status),
        Err(AgentHostError::Unreachable { .. }) => Reading::Silent,
        Err(AgentHostError::Api { .. }) => match host.version() {
            Ok(v) => Reading::VersionOnly(v),
            Err(_) => Reading::Silent,
        },
    }
}

fn reading_of(status: &Value) -> Reading {
    let version = status["host_version"].as_str().unwrap_or_default();
    let sha = status["build_sha"].as_str().unwrap_or_default();
    // A host builds its version as `HQ_VERSION`; the commit may be missing on an older one.
    if sha.is_empty() {
        return Reading::VersionOnly(version.to_string());
    }
    Reading::Build(Build {
        version: version.to_string(),
        git_sha: sha.to_string(),
    })
}

/// Writes what was found about `host` at `now`.
pub fn record(db: &Database, host: &str, reading: &Reading, now: i64) {
    let result = match reading {
        Reading::Build(b) => host_builds::note_answered(db, host, &b.version, &b.git_sha, now),
        Reading::VersionOnly(v) => host_builds::note_answered(db, host, v, "", now),
        Reading::Silent => host_builds::note_silent(db, host, now),
    };
    if let Err(e) = result {
        tracing::warn!(%host, error = %e, "could not record a host's build");
    }
}

/// Looks at every host side by side (each bounded), records what each said and returns it. Blocks.
pub fn refresh(db: &Database, hosts: Vec<Host>) -> Vec<(String, Reading)> {
    let names: Vec<String> = hosts.iter().map(|h| h.name().to_string()).collect();
    let now = chrono::Utc::now().timestamp();
    let workers: Vec<_> = hosts
        .into_iter()
        .map(|host| {
            let db = db.clone();
            std::thread::spawn(move || {
                let bounded = host.with_command_timeout_dyn(ASK_BOUND);
                let reading = read(&bounded);
                record(&db, host.name(), &reading, now);
                (host.name().to_string(), reading)
            })
        })
        .collect();
    let readings = workers.into_iter().filter_map(|w| w.join().ok()).collect();
    if let Err(e) = host_builds::keep_only(db, &names) {
        tracing::warn!(error = %e, "could not forget hosts that are no longer configured");
    }
    readings
}

pub mod behind;

#[cfg(test)]
mod tests;
