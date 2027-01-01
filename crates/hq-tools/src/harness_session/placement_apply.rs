//! Reads the machine registry and the computers HQ can start on, and hands them to the placement
//! score (`placement`). The one place a start that names no `host` learns which computer takes it.
//!
//! It changes nothing when there is nothing to choose: placement off, a single computer, or no
//! computer with a usable agent (then the ordinary routing, with its edge-worker fallback and its
//! own error words, carries on as before). A computer that already holds a running helper keeps it:
//! this only picks where a *new* start goes, never moves one.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use anyhow::Result;
use chrono::Utc;
use hq_core::config::{HqConfig, SandboxMode};
use hq_core::machine_facts::MachineFacts;
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use hq_db::machines;
use serde_json::Value;

use super::placement::{self, Candidate, Holds, LaneFit, Need, Seen, Verdict};
use super::placement_folder::{self, Move};
use super::weight::Work;
use super::{Purpose, choose, unsandboxed};
use crate::agent_host::{Host, HostBackend};

/// What the start is, as far as placement cares.
pub struct Ask<'a> {
    pub purpose: Purpose,
    pub work: &'a Work,
    /// The agent the start names, or `None` when HQ picks one.
    pub harness: Option<&'a str>,
    pub cwd: Option<&'a str>,
    /// `owner/name` or a folder name the start is about, for the owner's repository preference.
    pub repo: Option<&'a str>,
}

/// The keys a repository can be found under in `placement.repo_hosts`: the folder's name, the
/// `owner/name`, and the name part of that.
fn repo_keys(ask: &Ask<'_>) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(cwd) = ask.cwd
        && let Some(last) = std::path::Path::new(cwd.trim_end_matches('/')).file_name()
    {
        keys.push(last.to_string_lossy().into_owned());
    }
    if let Some(repo) = ask.repo.map(str::trim).filter(|r| !r.is_empty()) {
        keys.push(repo.to_string());
        if let Some((_, name)) = repo.rsplit_once('/') {
            keys.push(name.to_string());
        }
    }
    keys
}

fn lane_fit(
    db: &Arc<Database>,
    cfg: &HqConfig,
    host: &dyn HostBackend,
    ask: &Ask<'_>,
    ctx: &choose::Context,
) -> LaneFit {
    match ask.harness {
        Some(name) => match choose::lane_gap(db, cfg, host, name, ask.purpose) {
            Some(why) => LaneFit::Unusable(format!("{name}: {why}")),
            None => LaneFit::Usable,
        },
        None => {
            let lanes = choose::lanes_for_with(db, cfg, host, ask.purpose, None, ctx);
            match choose::pick_with(&lanes, cfg.agent_host.routing.spread(), &[], ctx) {
                Some(_) => LaneFit::Usable,
                None => LaneFit::Unusable("no agent is usable there now".into()),
            }
        }
    }
}

/// Every computer in `hosts` as a candidate for this start.
pub fn candidates(
    db: &Arc<Database>,
    cfg: &HqConfig,
    hosts: &[Host],
    ask: &Ask<'_>,
    now: i64,
) -> Vec<Candidate> {
    let keys = repo_keys(ask);
    let preferred: Option<&str> = keys
        .iter()
        .find_map(|k| cfg.agent_host.placement.repo_hosts.get(k))
        .map(String::as_str);
    let helpers = db
        .with_conn(registry::count_active_by_host)
        .unwrap_or_default();
    let ctx = choose::Context::load(db, ask.purpose).with_work(&cfg.agent_host, ask.work);
    hosts
        .iter()
        .map(|host| {
            let name = host.name().to_string();
            let row = machines::get(db, &name).ok().flatten();
            let facts: Option<MachineFacts> = row
                .as_ref()
                .and_then(|m| m.facts.as_deref())
                .and_then(|j| serde_json::from_str(j).ok());
            let seen = match &row {
                Some(m) if m.checked_at.is_some() && m.reachable() => Seen::Answered,
                Some(m) if m.checked_at.is_some() => Seen::Silent,
                _ => Seen::Never,
            };
            let holds = match ask.cwd {
                Some(cwd) => match host.dir_exists(std::path::Path::new(cwd)) {
                    Some(true) => Holds::Yes,
                    Some(false) => Holds::No,
                    None => Holds::Unknown,
                },
                None => Holds::Yes,
            };
            Candidate {
                is_default: name == cfg.agent_host.default_host,
                preferred: preferred == Some(name.as_str()),
                seen,
                roles: row.as_ref().map(|m| m.roles.clone()).unwrap_or_default(),
                priority: row.as_ref().map_or(100, |m| m.priority),
                facts_age_secs: row.as_ref().and_then(|m| m.facts_at).map(|t| now - t),
                facts,
                live_helpers: helpers.get(&name).copied().unwrap_or(0),
                lane: lane_fit(db, cfg, &**host, ask, &ctx),
                holds,
                name,
            }
        })
        .collect()
}

/// Starts placed whose session is not recorded yet, by computer. Several starts made at once
/// would otherwise all see the same counts and land on one computer.
static PENDING: LazyLock<Mutex<HashMap<String, i64>>> = LazyLock::new(Mutex::default);

fn pending() -> MutexGuard<'static, HashMap<String, i64>> {
    PENDING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Held while a placed start runs, so the ones made beside it count it.
pub struct Placing(String);

impl Drop for Placing {
    fn drop(&mut self) {
        if let Some(n) = pending().get_mut(&self.0) {
            *n -= 1;
        }
    }
}

/// What was decided, and how the start must change if it goes to another computer's copy of its
/// folder.
pub struct Decision {
    pub verdict: Verdict,
    pub moves: HashMap<String, Move>,
    /// Set with a placement; drop it once the session is recorded.
    pub placing: Option<Placing>,
}

/// The computer for this start, `None` when placement has nothing to decide (see the module
/// notes), or a [`Verdict::Wait`] when no computer fits. `args` are the start's own arguments.
pub fn decide(
    db: &Arc<Database>,
    cfg: &HqConfig,
    hosts: &[Host],
    ask: &Ask<'_>,
    args: &Value,
    now: i64,
) -> Option<Decision> {
    let conf = &cfg.agent_host.placement;
    if !conf.enabled || hosts.len() < 2 {
        return None;
    }
    let mut cands = candidates(db, cfg, hosts, ask, now);
    // No computer can run the agent: the ordinary routing says so, and may hand the work to the
    // edge worker, so placement stays out of it.
    if cands.iter().all(|c| matches!(c.lane, LaneFit::Unusable(_))) {
        return None;
    }
    let mut need = Need::new(conf.need_gib(), ask.work.weight, ask.cwd.is_some());
    need.sealed = cfg.agent_host.sandbox.mode == SandboxMode::Process;
    need.programs = needed_programs(args);
    let moves = match ask.cwd {
        Some(cwd) => placement_folder::look(db, cfg, hosts, &mut cands, cwd, args, need.sealed),
        None => HashMap::new(),
    };
    let mut waiting = pending();
    for c in &mut cands {
        c.live_helpers += waiting.get(&c.name).copied().unwrap_or(0);
    }
    let verdict = placement::place(&cands, &need);
    let placing = match &verdict {
        Verdict::Placed(p) => {
            *waiting.entry(p.host.clone()).or_default() += 1;
            Some(Placing(p.host.clone()))
        }
        Verdict::Wait(_) => None,
    };
    Some(Decision {
        verdict,
        moves,
        placing,
    })
}

/// The programs a start says its work runs. Only names HQ's computers report are kept: any other
/// word would pass over every computer for a program none of them ever lists.
pub fn needed_programs(args: &Value) -> Vec<String> {
    let asked = args.get("needs").and_then(Value::as_array);
    asked
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|p| hq_core::machine_facts::KNOWN_PROGRAMS.contains(&p.as_str()))
        .collect()
}

/// Why the computer a start names cannot run it, or `None`. A start naming its computer skips the
/// score, and work sent where its compiler is not comes back only as a helper saying so.
pub fn named_host_lacks(db: &Database, host: &str, args: &Value) -> Option<String> {
    let programs = needed_programs(args);
    let facts_of =
        |json: Option<&str>| json.and_then(|j| serde_json::from_str::<MachineFacts>(j).ok());
    let all = machines::list(db).ok()?;
    // `local` is the same computer as `native`, which is the name its facts are kept under.
    let host_id = match host == hq_core::config::LOCAL_HOST {
        true => hq_core::config::NATIVE_HOST,
        false => host,
    };
    let named = all.iter().find(|m| m.id == host_id || m.name == host_id)?;
    let facts = facts_of(named.facts.as_deref());
    let missing = placement::lacking(facts.as_ref(), &programs);
    if missing.is_empty() {
        return None;
    }
    let have: Vec<&str> = all
        .iter()
        .filter(|m| {
            facts_of(m.facts.as_deref()).is_some_and(|f| {
                !f.installed.is_empty() && placement::lacking(Some(&f), &programs).is_empty()
            })
        })
        .map(|m| m.name.as_str())
        .collect();
    let next = match have.is_empty() {
        true => "No computer has it: install it on one first".to_string(),
        false => format!(
            "{} can: leave `host` out, or install it on {host} first",
            have.join(", ")
        ),
    };
    Some(format!(
        "{host} has no {}, which this work needs. Nothing was started. {next}.",
        missing.join(" or ")
    ))
}

/// The start's arguments with `host` filled in when it named none, and what was decided (for the
/// reply). Fails with words `choose::is_lane_wait` recognises when no computer fits.
pub async fn place_start(
    db: &Arc<Database>,
    mut args: Value,
) -> Result<(Value, Option<Value>, Option<Placing>)> {
    let named = |k: &str| {
        args.get(k)
            .and_then(Value::as_str)
            .is_some_and(|v| !v.trim().is_empty())
    };
    let edge = args
        .get("harness")
        .and_then(Value::as_str)
        .is_some_and(|h| h.trim().eq_ignore_ascii_case(super::edge::HARNESS));
    if let Some(host) = args.get("host").and_then(Value::as_str)
        && let Some(why) = named_host_lacks(db, host.trim(), &args)
    {
        anyhow::bail!(why);
    }
    // A start without its sandbox was approved for the computer it named, or the usual one.
    if named("host") || named("from_session") || edge || unsandboxed::requested(&args) {
        return Ok((args, None, None));
    }
    let db = db.clone();
    let probe = args.clone();
    let decision = crate::agent_host::blocking(move || -> Result<Option<Decision>> {
        let cfg = HqConfig::load_cached()?;
        if !cfg.agent_host.placement.enabled {
            return Ok(None);
        }
        let hosts = crate::agent_host::all_hosts()?;
        let text = |k: &str| probe.get(k).and_then(Value::as_str);
        let purpose = Purpose::parse_opt(text("purpose"))?;
        let work = super::weight::assess(&super::weight::Signals::from_args(&probe, purpose, None));
        let harness = text("harness").filter(|h| !choose::is_auto(h));
        let cwd = text("cwd").map(str::trim).filter(|c| !c.is_empty());
        let ask = Ask {
            purpose: purpose.unwrap_or(Purpose::Code),
            work: &work,
            harness,
            cwd,
            repo: text("repo"),
        };
        Ok(decide(
            &db,
            &cfg,
            &hosts,
            &ask,
            &probe,
            Utc::now().timestamp(),
        ))
    })
    .await??;
    let Some(mut decision) = decision else {
        return Ok((args, None, None));
    };
    match decision.verdict {
        Verdict::Wait(reasons) => anyhow::bail!(placement::wait_message(&reasons)),
        Verdict::Placed(placed) => {
            args["host"] = Value::String(placed.host.clone());
            let mut said = placed.to_json();
            if let Some(moved) = decision.moves.remove(&placed.host) {
                said["folder"] = Value::String(moved.cwd.clone());
                args["cwd"] = Value::String(moved.cwd);
                if let Some(worktree) = moved.worktree {
                    args["worktree"] = worktree;
                }
            }
            Ok((args, Some(said), decision.placing))
        }
    }
}

#[cfg(test)]
#[path = "placement_apply_tests.rs"]
mod tests;
