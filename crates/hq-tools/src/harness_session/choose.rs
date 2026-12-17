//! Picking the agent for a start that names none.
//!
//! A chat or a session that leaves `harness` out (or passes `auto`) gets the first agent of the
//! owner's list for the work's purpose (`agent_host.routing`) that can take it right now: known,
//! allowed for the purpose, installed where it would run (on another computer, as its last helper
//! check read it), signed in where that check could tell, not cooling down after a recent sign-in,
//! quota or sandbox failure, not at its quota block line, not at its live cap. An agent whose
//! fresh quota reading says it runs out before its allowance resets goes
//! behind the ones that do not, so the week's budget is spent across the fleet and not on one
//! lane. When the first choice already runs `spread_after` sessions, the next one is
//! preferred, so a fan-out uses the fleet and not one lane. A reviewer avoids the agents whose
//! work it reviews when another is usable. Naming a harness skips all of this.
//!
//! Two more orderings come first and last. An agent with a fresh reading that shows room goes ahead
//! of one HQ knows nothing about. An agent that draws on the same meter as HQ's own brain (the
//! primary backend, read from the config at each pick) is never picked, and `launch_session`
//! refuses it by name too (`refuse_shared_meter`). With `spawn_limits.brain_meter_cap` off it is
//! only reserved: chosen when no other can take the work, and naming it works.
//!
//! The pick is plain code over the config, the registry and the stored quota readings. No model
//! chooses, and nothing here leaves the machine.

use std::sync::Arc;

use anyhow::{Result, bail};
use hq_core::config::{BackendKind, HqConfig};
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use serde_json::{Value, json};

use super::{Harness, Purpose, quota_gate::Plan};
use crate::agent_host::HostBackend;

/// What `harness` holds when the caller wants HQ to choose.
pub const AUTO: &str = "auto";

/// Whether a `harness` argument asks HQ to choose.
pub fn is_auto(harness: &str) -> bool {
    let h = harness.trim();
    h.is_empty() || h.eq_ignore_ascii_case(AUTO)
}

/// Minimum runs in the rolling window before reliability demotion applies.
pub const RELIABILITY_MIN_RUNS: u64 = 3;
/// Crash or zero-diff exit rate above which a lane is demoted behind reliable lanes.
pub const RELIABILITY_MAX_FAILURE_RATE: f64 = 0.40;

/// Optional routing context. Defaults to empty so existing callers keep working unchanged.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// Rolling-window scorecard rows used for bounded reliability demotion.
    pub scorecard: Vec<hq_db::helper_scorecard::ScorecardRow>,
    /// The purpose the pick is for, so a lane is judged on its record for that purpose only.
    /// `None` matches any purpose.
    pub purpose: Option<Purpose>,
}

impl Context {
    /// The rolling scorecard for `purpose` from the database. A failed read is logged and
    /// leaves the context empty, so routing carries on without demotion.
    pub fn load(db: &Database, purpose: Purpose) -> Self {
        let scorecard = db
            .with_conn(|c| {
                hq_db::helper_scorecard::rollup(
                    c,
                    hq_db::helper_scorecard::DEFAULT_WINDOW_DAYS,
                    Some(purpose.as_str()),
                )
            })
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "helper scorecard unavailable, routing without reliability demotion");
                Vec::new()
            });
        Self {
            scorecard,
            purpose: Some(purpose),
        }
    }

    /// Plain-language reason to demote `harness` behind reliable lanes for `purpose`, when the
    /// scorecard shows at least [`RELIABILITY_MIN_RUNS`] runs and a crash or zero-diff exit rate
    /// above [`RELIABILITY_MAX_FAILURE_RATE`]. Never hard-blocks.
    pub fn reliability_demotion(&self, harness: &str, purpose: Option<Purpose>) -> Option<String> {
        let canon = super::spec::canonical_name(harness);
        let row = self.scorecard.iter().find(|r| {
            super::spec::canonical_name(&r.harness) == canon
                && purpose.is_none_or(|p| r.purpose == p.as_str())
        })?;
        demotion_reason(row)
    }
}

/// Plain-language reason if `row` crosses the reliability demotion threshold, else `None`.
pub fn demotion_reason(row: &hq_db::helper_scorecard::ScorecardRow) -> Option<String> {
    if row.total_runs < RELIABILITY_MIN_RUNS {
        return None;
    }
    let crash_high = row.crash_rate > RELIABILITY_MAX_FAILURE_RATE;
    let zero_diff_high = row.zero_diff_exit_rate > RELIABILITY_MAX_FAILURE_RATE;
    match (crash_high, zero_diff_high) {
        (true, true) => Some(format!(
            "{:.0}% crashes and {:.0}% zero-diff exits over {} runs",
            row.crash_rate * 100.0,
            row.zero_diff_exit_rate * 100.0,
            row.total_runs
        )),
        (true, false) => Some(format!(
            "{:.0}% crashes over {} runs",
            row.crash_rate * 100.0,
            row.total_runs
        )),
        (false, true) => Some(format!(
            "{:.0}% zero-diff exits over {} runs",
            row.zero_diff_exit_rate * 100.0,
            row.total_runs
        )),
        (false, false) => None,
    }
}

/// One agent considered for a start, and whether it can take it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    pub name: String,
    /// Sessions of this agent running now.
    pub running: usize,
    /// `Some(why)` when the agent cannot take this start.
    pub unusable: Option<String>,
    /// `Some(words)` when a fresh reading says its allowance runs out before it resets
    /// (`lane_gate::pressure`): it still takes work, but after an agent that is not in that state.
    pub pressure: Option<String>,
    /// `Some(words)` when the rolling scorecard shows at least 3 runs and a crash or zero-diff
    /// exit rate above 40%: it still takes work, but after reliable lanes so it can recover.
    pub unreliable: Option<String>,
    /// True when the agent would run with no HQ session tools (no `report_done`, no
    /// `report_blocked`, no messages to its parent), so HQ would hear nothing back from it. Set
    /// only while the order is the built-in guess: an order the owner wrote stands as written.
    pub silent: bool,
    /// True when a fresh live reading shows this agent has room (`lane_gate::verified`).
    pub verified: bool,
    /// `Some(why)` when the agent shares a meter with HQ's brain: it is used only when no other
    /// agent can take the work.
    pub reserved: Option<String>,
}

/// The agent chosen, why, what was passed over, and the usable agents after it (tried in turn if
/// the chosen one cannot sign in or is rate limited).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub harness: String,
    pub reason: String,
    pub skipped: Vec<(String, String)>,
    pub then: Vec<String>,
    /// `Some(why)` when no computer's lane could take the work and HQ's own `hq-edge` was chosen
    /// instead (`choose_edge`).
    pub fallback: Option<String>,
}

impl Choice {
    pub fn to_json(&self) -> Value {
        let mut out = json!({
            "harness": self.harness,
            "by": if self.fallback.is_some() { "fallback" } else { "routing" },
            "reason": self.reason,
            "skipped": self.skipped.iter().map(|(n, w)| json!({ "harness": n, "why": w })).collect::<Vec<_>>(),
        });
        if let Some(why) = &self.fallback {
            out["fallback_reason"] = json!(why);
        }
        out
    }
}

/// The choice over `lanes` (already in the owner's order). `avoid` names agents a reviewer would
/// rather not share a lane with. `None` when no lane is usable.
pub fn pick(lanes: &[Lane], spread_after: usize, avoid: &[String]) -> Option<Choice> {
    pick_with(lanes, spread_after, avoid, &Context::default())
}

/// Same as [`pick`], with optional [`Context`] (such as rolling scorecard stats for bounded
/// reliability demotion).
pub fn pick_with(
    lanes: &[Lane],
    spread_after: usize,
    avoid: &[String],
    ctx: &Context,
) -> Option<Choice> {
    let skipped: Vec<(String, String)> = lanes
        .iter()
        .filter_map(|l| l.unusable.clone().map(|why| (l.name.clone(), why)))
        .collect();
    let mut usable: Vec<&Lane> = lanes.iter().filter(|l| l.unusable.is_none()).collect();
    let mut reason = String::from("first usable agent in your routing list");
    // Stable: agents keep their order inside each group.
    let (known, unknown): (Vec<&Lane>, Vec<&Lane>) = usable.iter().partition(|l| l.verified);
    if !known.is_empty()
        && let Some(first) = usable.first().filter(|l| !l.verified)
    {
        reason = format!(
            "{} has no live quota reading with room, so {} goes first",
            first.name, known[0].name
        );
        usable = known.into_iter().chain(unknown).collect();
    }
    let (calm, pressed): (Vec<&Lane>, Vec<&Lane>) =
        usable.iter().partition(|l| l.pressure.is_none());
    if !calm.is_empty()
        && let Some(first) = usable.first().filter(|l| l.pressure.is_some())
    {
        reason = format!(
            "{} is on course to run out of allowance ({}), so {} goes first",
            first.name,
            first.pressure.as_deref().unwrap_or_default(),
            calm[0].name
        );
        usable = calm.into_iter().chain(pressed).collect();
    }
    // Bounded reliability demotion: a lane with >=3 runs and >40% crash or zero-diff exits goes
    // behind reliable lanes, never hard-blocked so it can recover.
    let unreliable_why = |l: &Lane| -> Option<String> {
        l.unreliable
            .clone()
            .or_else(|| ctx.reliability_demotion(&l.name, ctx.purpose))
    };
    let (reliable, demoted): (Vec<&Lane>, Vec<&Lane>) =
        usable.iter().partition(|l| unreliable_why(l).is_none());
    if !reliable.is_empty()
        && let Some(first) = usable.first()
        && let Some(why) = unreliable_why(first)
    {
        reason = format!(
            "{} was demoted for reliability ({why}), so {} goes first",
            first.name, reliable[0].name
        );
        usable = reliable.into_iter().chain(demoted).collect();
    }
    // A helper HQ drives must be able to say it is done or stuck, so with a built-in order an
    // agent that cannot is tried after those that can.
    let (talking, silent): (Vec<&Lane>, Vec<&Lane>) = usable.iter().partition(|l| !l.silent);
    if !talking.is_empty()
        && let Some(first) = usable.first().filter(|l| l.silent)
    {
        reason = format!(
            "{} has no HQ tools to report back with, so {} goes first",
            first.name, talking[0].name
        );
        usable = talking.into_iter().chain(silent).collect();
    }
    let (apart, shared): (Vec<&Lane>, Vec<&Lane>) =
        usable.iter().partition(|l| !avoid.contains(&l.name));
    if !avoid.is_empty() && !apart.is_empty() && !shared.is_empty() {
        usable = apart.into_iter().chain(shared).collect();
        reason = "first usable agent that did not write the work it reviews".to_string();
    }
    // Last, so no other ordering or load spreading can move a reserved agent forward.
    let (open, reserved): (Vec<&Lane>, Vec<&Lane>) =
        usable.iter().partition(|l| l.reserved.is_none());
    let mut held: Vec<&Lane> = Vec::new();
    let mut skipped = skipped;
    if !open.is_empty() && !reserved.is_empty() {
        if let Some(first) = usable.first().filter(|l| l.reserved.is_some()) {
            reason = format!(
                "{} is {}, so {} goes first",
                first.name,
                first.reserved.as_deref().unwrap_or_default(),
                open[0].name
            );
        }
        skipped.extend(
            reserved
                .iter()
                .filter_map(|l| Some((l.name.clone(), l.reserved.clone()?))),
        );
        usable = open;
        held = reserved;
    }
    let first = usable.first()?;
    let chosen = if spread_after > 0 && first.running >= spread_after {
        // Everything under the line wins, else whichever is least loaded (the earlier on a tie).
        let under = usable.iter().find(|l| l.running < spread_after);
        let pick = under.copied().unwrap_or_else(|| {
            usable
                .iter()
                .copied()
                .min_by_key(|l| l.running)
                .unwrap_or(first)
        });
        if pick.name != first.name {
            reason = format!(
                "{} already runs {} sessions, so the load goes to the next agent",
                first.name, first.running
            );
        }
        pick
    } else {
        first
    };
    let then = usable
        .iter()
        .filter(|l| l.name != chosen.name)
        .chain(&held)
        .map(|l| l.name.clone())
        .collect();
    Some(Choice {
        harness: chosen.name.clone(),
        reason,
        skipped,
        then,
        fallback: None,
    })
}

/// The meter HQ's brain draws on, when a fleet agent can share it.
#[derive(Clone, Copy)]
enum BrainMeter {
    Copilot,
    OpenCode,
}

/// The meter of the primary backend in `cfg`. A model lent by a paired computer shares none.
fn brain_meter(cfg: &HqConfig) -> Option<BrainMeter> {
    let primary = cfg
        .backends
        .chain_order()
        .into_iter()
        .filter_map(|n| cfg.backends.backend(&n))
        .find(|b| b.enabled)?;
    let meter = match primary.kind {
        BackendKind::GithubCopilotApi | BackendKind::GithubCopilotCli => BrainMeter::Copilot,
        BackendKind::OpencodeGo => BrainMeter::OpenCode,
        _ => return None,
    };
    cfg.lent_in_front().is_none().then_some(meter)
}

impl BrainMeter {
    fn label(self) -> &'static str {
        match self {
            Self::Copilot => "GitHub Copilot",
            Self::OpenCode => "OpenCode Go",
        }
    }
}

/// The hard cap: refuses a start, resume or handoff of an agent that draws on the subscription
/// HQ's own brain runs on, so a helper can never eat the brain's allowance. Every start passes
/// `launch_session`, which calls this, so a harness named outright is held to it as well.
pub(super) fn refuse_shared_meter(cfg: &HqConfig, harness: &str) -> Result<()> {
    if !cfg.agent_host.spawn_limits.brain_meter_cap {
        return Ok(());
    }
    match brain_meter(cfg) {
        Some(meter) if shares_meter(cfg, harness, meter) => bail!(
            "HQ's own brain runs on {label}, and {harness} draws on the same allowance, so this start is refused (agent_host.spawn_limits.brain_meter_cap). Use another agent, or switch HQ's brain to another provider first.",
            label = meter.label()
        ),
        _ => Ok(()),
    }
}

/// Whether the agent `name` spends from `meter`, by the program its profile runs. A profile with
/// its own quota reader is still the same subscription, so that does not set it apart.
fn shares_meter(cfg: &HqConfig, name: &str, meter: BrainMeter) -> bool {
    let profiles = &cfg.agent_host.harness_profiles;
    let base = profiles
        .get(name)
        .or_else(|| profiles.get(super::spec::canonical_name(name)))
        .map_or(name, |p| p.base.as_str());
    match meter {
        BrainMeter::Copilot => matches!(base, "github-copilot" | "copilot"),
        BrainMeter::OpenCode => base == "opencode",
    }
}

/// Active unparented sessions per agent name, matching `spawn_limits`.
fn running_by_agent(db: &Database) -> std::collections::HashMap<String, usize> {
    let rows = db
        .with_conn(registry::count_active_unparented_by_harness)
        .unwrap_or_default();
    let mut counts = std::collections::HashMap::new();
    for (harness, count) in rows {
        *counts
            .entry(super::spec::canonical_name(&harness).to_string())
            .or_insert(0) += count.max(0) as usize;
    }
    counts
}

/// The stored quota readings a start may weigh, or none when the sampler is off.
fn stored_readings(db: &Database, cfg: &HqConfig) -> Vec<hq_db::lane_quota_samples::Sample> {
    if !cfg.quota.enabled {
        return Vec::new();
    }
    db.with_conn(hq_db::lane_quota_samples::latest_per_lane)
        .unwrap_or_default()
}

/// Whether `harness` can start on `host` now, and if not, why in a few words.
fn why_not(
    db: &Arc<Database>,
    cfg: &HqConfig,
    host: &dyn HostBackend,
    harness: &Harness,
    purpose: Purpose,
    running: usize,
) -> Option<String> {
    if !harness.spec.category.accepts(purpose) {
        return Some(format!(
            "a general-purpose agent never takes {} work",
            purpose.as_str()
        ));
    }
    if super::preflight::require_binary(host, harness).is_err() {
        return Some("not installed on this host".to_string());
    }
    if !host.checks_binaries()
        && let Some(why) = remote_gap(db, host.name(), super::spec::canonical_name(&harness.name))
    {
        return Some(why);
    }
    if let Some(cap) = cfg.agent_host.spawn_limits.live_for_harness(&harness.name)
        && running >= cap
    {
        return Some(format!("at its live cap of {cap}"));
    }
    let plan = Plan::new(db, cfg, host.name(), &harness.name, chrono::Utc::now());
    if plan.is_blocked(&harness.name) {
        return Some("at its quota block line".to_string());
    }
    cooling_down(db, host.name(), &harness.name)
}

/// What the last helper check says is wrong with `harness` on another computer, whose binaries HQ
/// cannot look at itself. A computer never checked, or a check that could not tell, says nothing:
/// the lane stays usable.
fn remote_gap(db: &Database, host: &str, harness: &str) -> Option<String> {
    let status = hq_db::helper_status::get(db, host, harness)
        .ok()
        .flatten()?;
    if !status.installed {
        return Some(format!(
            "the last helper check found it not installed on {host}"
        ));
    }
    (status.signed_in == Some(false))
        .then(|| format!("the last helper check found it not signed in on {host}"))
}

/// Why `harness` on `host` sits out for now: it failed recently in a way another try would share.
fn cooling_down(db: &Database, host: &str, harness: &str) -> Option<String> {
    let now = chrono::Utc::now().timestamp();
    // Cooldowns are written under the canonical name, whatever the routing list calls the agent.
    let harness = super::spec::canonical_name(harness);
    let c = hq_db::lane_health::active_for(db, host, harness, now)
        .ok()
        .flatten()?;
    let minutes = ((c.cooldown_until - now) + 59) / 60;
    Some(format!(
        "resting for about {minutes} more minutes: {}",
        c.reason
    ))
}

/// What a start for `purpose` on `host` may choose from. `allowed` narrows the list (a
/// delegation may only use its own agent and the ones the owner opened to teams).
pub fn lanes_for(
    db: &Arc<Database>,
    cfg: &HqConfig,
    host: &dyn HostBackend,
    purpose: Purpose,
    allowed: Option<&[String]>,
) -> Vec<Lane> {
    let mut lanes = lanes_for_with(db, cfg, host, purpose, allowed, &Context::default());
    // These callers take the first usable lane; `pick_with` orders reserved ones itself.
    lanes.sort_by_key(|l| l.reserved.is_some());
    lanes
}

/// Same as [`lanes_for`], with optional [`Context`] (such as rolling scorecard stats).
pub fn lanes_for_with(
    db: &Arc<Database>,
    cfg: &HqConfig,
    host: &dyn HostBackend,
    purpose: Purpose,
    allowed: Option<&[String]>,
    ctx: &Context,
) -> Vec<Lane> {
    let order = cfg.agent_host.routing.order_for(purpose.as_str());
    let built_in = cfg.agent_host.routing.is_built_in(purpose.as_str());
    let counts = running_by_agent(db);
    let stored = stored_readings(db, cfg);
    let now = chrono::Utc::now();
    let canon = |n: &str| super::spec::canonical_name(n).to_string();
    let mut order: Vec<String> = order
        .into_iter()
        .filter(|n| allowed.is_none_or(|a| a.iter().any(|x| canon(x) == canon(n))))
        .collect();
    // An allowed agent the owner's order does not mention (a profile name) still counts, last.
    for name in allowed.unwrap_or_default() {
        if !order.iter().any(|n| canon(n) == canon(name)) {
            order.push(name.clone());
        }
    }
    let brain = brain_meter(cfg);
    let hard_cap = cfg.agent_host.spawn_limits.brain_meter_cap;
    order
        .into_iter()
        .map(|name| {
            let running = counts.get(&canon(&name)).copied().unwrap_or(0);
            let unusable = match super::spec::resolve_in(&cfg.agent_host, &name) {
                Err(_) => Some("not a known agent".to_string()),
                Ok(h) => why_not(db, cfg, host, &h, purpose, running),
            };
            let silent = built_in
                && super::spec::resolve_in(&cfg.agent_host, &name)
                    .is_ok_and(|h| !(host.accepts_mcp() && super::launch::wants_session_mcp(&h)));
            let quota_lane = crate::lane_gate::lane_for(&cfg.agent_host, &name);
            let verified = quota_lane.as_ref().is_some_and(|lane| {
                crate::lane_gate::verified(&cfg.quota, &stored, host.name(), lane, now)
            });
            let reserved = brain
                .filter(|meter| shares_meter(cfg, &name, *meter))
                .map(|_| "reserved for HQ's own brain".to_string());
            let unusable = match &reserved {
                Some(why) if hard_cap && unusable.is_none() => Some(format!("{why} (hard cap)")),
                _ => unusable,
            };
            let pressure = quota_lane
                .and_then(|lane| {
                    crate::lane_gate::pressure(&cfg.quota, &stored, host.name(), &lane, now)
                })
                .map(|p| p.words());
            let unreliable = ctx.reliability_demotion(&name, Some(purpose));
            Lane {
                name,
                running,
                unusable,
                pressure,
                unreliable,
                silent,
                verified,
                reserved,
            }
        })
        .collect()
}

/// The agent for a start that names none, or an error saying what each candidate lacked.
pub fn resolve_auto(
    db: &Arc<Database>,
    cfg: &HqConfig,
    host: &dyn HostBackend,
    purpose: Option<Purpose>,
    avoid: &[String],
    allowed: Option<&[String]>,
) -> Result<Choice> {
    let purpose = purpose.unwrap_or(Purpose::Code);
    let ctx = Context::load(db, purpose);
    resolve_auto_with(db, cfg, host, Some(purpose), avoid, allowed, &ctx)
}

/// Same as [`resolve_auto`], with an explicit [`Context`].
pub fn resolve_auto_with(
    db: &Arc<Database>,
    cfg: &HqConfig,
    host: &dyn HostBackend,
    purpose: Option<Purpose>,
    avoid: &[String],
    allowed: Option<&[String]>,
    ctx: &Context,
) -> Result<Choice> {
    let purpose = purpose.unwrap_or(Purpose::Code);
    let lanes = lanes_for_with(db, cfg, host, purpose, allowed, ctx);
    match pick_with(&lanes, cfg.agent_host.routing.spread(), avoid, ctx) {
        Some(choice) => Ok(choice),
        None => {
            let why: Vec<String> = lanes
                .iter()
                .map(|l| {
                    format!(
                        "{} ({})",
                        l.name,
                        l.unusable.as_deref().unwrap_or("unusable")
                    )
                })
                .collect();
            if why.is_empty() {
                bail!(
                    "no agent is allowed for {}; name one with harness, or list some in agent_host.routing",
                    purpose.as_str()
                );
            }
            bail!(
                "no agent can take {} work right now: {}. Name one with harness, or fix the first.",
                purpose.as_str(),
                why.join(", ")
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lane(name: &str, running: usize, unusable: Option<&str>) -> Lane {
        Lane {
            name: name.into(),
            running,
            unusable: unusable.map(str::to_string),
            pressure: None,
            unreliable: None,
            silent: false,
            verified: false,
            reserved: None,
        }
    }

    #[test]
    fn the_first_usable_agent_in_the_owners_order_wins() {
        let lanes = [
            lane("claude-code", 0, Some("quota: week at 97%")),
            lane("codex", 1, None),
            lane("cursor", 0, None),
        ];
        let c = pick(&lanes, 3, &[]).unwrap();
        assert_eq!(c.harness, "codex");
        assert_eq!(c.then, ["cursor"]);
        assert_eq!(
            c.skipped,
            [("claude-code".into(), "quota: week at 97%".into())]
        );
    }

    #[test]
    fn a_busy_first_choice_hands_the_next_start_to_the_next_agent() {
        let lanes = [lane("claude-code", 3, None), lane("codex", 0, None)];
        let c = pick(&lanes, 3, &[]).unwrap();
        assert_eq!(c.harness, "codex");
        assert!(c.reason.contains("already runs 3"), "{}", c.reason);
        assert_eq!(c.then, ["claude-code"]);
        // Zero turns spreading off.
        assert_eq!(pick(&lanes, 0, &[]).unwrap().harness, "claude-code");
    }

    #[test]
    fn when_every_agent_is_busy_the_least_loaded_one_takes_it() {
        let lanes = [lane("a", 5, None), lane("b", 4, None), lane("c", 4, None)];
        assert_eq!(pick(&lanes, 3, &[]).unwrap().harness, "b");
    }

    #[test]
    fn a_reviewer_avoids_the_writers_unless_nothing_else_is_usable() {
        let lanes = [lane("claude-code", 0, None), lane("codex", 0, None)];
        let writers = ["claude-code".to_string()];
        let c = pick(&lanes, 3, &writers).unwrap();
        assert_eq!(c.harness, "codex");
        assert!(c.reason.contains("did not write"));
        let only = [
            lane("claude-code", 0, None),
            lane("codex", 0, Some("not installed")),
        ];
        assert_eq!(pick(&only, 3, &writers).unwrap().harness, "claude-code");
    }

    fn pressed(name: &str, running: usize) -> Lane {
        Lane {
            pressure: Some("week at 40%, heading for 140%".into()),
            ..lane(name, running, None)
        }
    }

    #[test]
    fn an_agent_running_out_of_allowance_goes_behind_one_that_is_not() {
        let lanes = [pressed("claude-code", 0), lane("codex", 0, None)];
        let c = pick(&lanes, 3, &[]).unwrap();
        assert_eq!(c.harness, "codex");
        assert!(
            c.reason.contains("claude-code") && c.reason.contains("heading for 140%"),
            "{}",
            c.reason
        );
        assert_eq!(c.then, ["claude-code"]);
        // Everything pressed: the owner's order stands, nothing is refused.
        let all = [pressed("claude-code", 0), pressed("codex", 0)];
        let c = pick(&all, 3, &[]).unwrap();
        assert_eq!(c.harness, "claude-code");
        assert_eq!(c.reason, "first usable agent in your routing list");
        // A calm first choice is never moved because a later one is pressed.
        let calm = [lane("claude-code", 0, None), pressed("codex", 0)];
        assert_eq!(pick(&calm, 3, &[]).unwrap().harness, "claude-code");
    }

    #[test]
    fn a_reviewer_still_avoids_the_writer_when_the_other_agent_is_pressed() {
        let lanes = [lane("claude-code", 0, None), pressed("codex", 0)];
        let writers = ["claude-code".to_string()];
        assert_eq!(pick(&lanes, 3, &writers).unwrap().harness, "codex");
    }

    fn mute(name: &str) -> Lane {
        Lane {
            silent: true,
            ..lane(name, 0, None)
        }
    }

    #[test]
    fn an_agent_that_cannot_report_back_goes_behind_one_that_can() {
        let lanes = [mute("pi"), mute("antigravity"), lane("opencode", 0, None)];
        let c = pick(&lanes, 3, &[]).unwrap();
        assert_eq!(c.harness, "opencode");
        assert!(
            c.reason.contains("pi has no HQ tools to report back with"),
            "{}",
            c.reason
        );
        assert_eq!(c.then, ["pi", "antigravity"]);
        // Nobody can report: the order stands and nothing is refused.
        let all = [mute("pi"), mute("antigravity")];
        let c = pick(&all, 3, &[]).unwrap();
        assert_eq!(c.harness, "pi");
        assert_eq!(c.reason, "first usable agent in your routing list");
        // A first choice that can report is never moved.
        let ok = [lane("codex", 0, None), mute("pi")];
        assert_eq!(pick(&ok, 3, &[]).unwrap().harness, "codex");
    }

    #[test]
    fn nothing_usable_is_none_and_auto_is_spelled_two_ways() {
        assert!(pick(&[lane("a", 0, Some("x"))], 3, &[]).is_none());
        assert!(is_auto("") && is_auto(" Auto ") && !is_auto("codex"));
    }

    fn scorecard_row(
        harness: &str,
        purpose: &str,
        total_runs: u64,
        crash_rate: f64,
        zero_diff_exit_rate: f64,
    ) -> hq_db::helper_scorecard::ScorecardRow {
        hq_db::helper_scorecard::ScorecardRow {
            harness: harness.into(),
            purpose: purpose.into(),
            total_runs,
            crashed_runs: (total_runs as f64 * crash_rate).round() as u64,
            crash_rate,
            non_crash_rate: 1.0 - crash_rate,
            zero_diff_exit_runs: (total_runs as f64 * zero_diff_exit_rate).round() as u64,
            zero_diff_exit_rate,
            auth_quota_sandbox_failures: 0,
            report_done_count: 0,
            report_done_rate: 0.0,
            total_commits: 0,
            commits_per_session: 0.0,
            reviewed_tasks: 0,
            first_pass_review_passes: 0,
            first_pass_review_pass_rate: None,
            policy_escalations: 0,
            policy_escalations_per_session: 0.0,
            median_dialog_wait_ms: None,
            completed_runs: 0,
            total_tokens: 0,
            total_cost_usd: 0.0,
            tokens_per_completed_task: None,
            cost_usd_per_completed_task: None,
        }
    }

    #[test]
    fn unreliable_lane_with_at_least_three_runs_is_demoted_never_hard_blocked() {
        let lanes = [lane("claude-code", 0, None), lane("codex", 0, None)];
        // 3 runs with 50% crash rate (> 40%) -> demoted behind codex.
        let ctx = Context {
            purpose: Some(Purpose::Code),
            scorecard: vec![scorecard_row("claude-code", "code", 3, 0.50, 0.0)],
        };
        let c = pick_with(&lanes, 3, &[], &ctx).unwrap();
        assert_eq!(c.harness, "codex");
        assert!(
            c.reason.contains("claude-code") && c.reason.contains("demoted for reliability"),
            "{}",
            c.reason
        );
        assert_eq!(c.then, ["claude-code"]);

        // 4 runs with 45% zero-diff exit rate (> 40%) -> demoted behind codex.
        let ctx_zero = Context {
            purpose: Some(Purpose::Code),
            scorecard: vec![scorecard_row("claude-code", "code", 4, 0.0, 0.45)],
        };
        assert_eq!(
            pick_with(&lanes, 3, &[], &ctx_zero).unwrap().harness,
            "codex"
        );

        // All usable lanes unreliable: never hard-blocked, owner's order stands so it can recover.
        let ctx_all = Context {
            purpose: Some(Purpose::Code),
            scorecard: vec![
                scorecard_row("claude-code", "code", 5, 0.60, 0.0),
                scorecard_row("codex", "code", 5, 0.0, 0.60),
            ],
        };
        let c_all = pick_with(&lanes, 3, &[], &ctx_all).unwrap();
        assert_eq!(c_all.harness, "claude-code");
        assert_eq!(c_all.reason, "first usable agent in your routing list");
    }

    #[test]
    fn fewer_than_three_runs_or_at_most_40_percent_failure_is_unaffected() {
        let lanes = [lane("claude-code", 0, None), lane("codex", 0, None)];
        // 2 runs with 100% crash rate -> below minimum sample of 3, unaffected.
        let ctx_few = Context {
            purpose: Some(Purpose::Code),
            scorecard: vec![scorecard_row("claude-code", "code", 2, 1.0, 1.0)],
        };
        assert_eq!(
            pick_with(&lanes, 3, &[], &ctx_few).unwrap().harness,
            "claude-code"
        );

        // 5 runs with exactly 40% crash and 40% zero-diff -> threshold is strictly > 40%.
        let ctx_at_line = Context {
            purpose: Some(Purpose::Code),
            scorecard: vec![scorecard_row("claude-code", "code", 5, 0.40, 0.40)],
        };
        assert_eq!(
            pick_with(&lanes, 3, &[], &ctx_at_line).unwrap().harness,
            "claude-code"
        );
    }

    #[test]
    fn demotion_uses_the_purpose_on_the_context() {
        let lanes = vec![lane("claude-code", 0, None), lane("codex", 0, None)];
        let ctx = Context {
            purpose: Some(Purpose::Review),
            scorecard: vec![scorecard_row("claude-code", "code", 5, 0.9, 0.0)],
        };
        assert_eq!(
            pick_with(&lanes, 3, &[], &ctx).unwrap().harness,
            "claude-code"
        );
        let ctx = Context {
            purpose: Some(Purpose::Code),
            ..ctx
        };
        assert_eq!(pick_with(&lanes, 3, &[], &ctx).unwrap().harness, "codex");
    }
}

#[cfg(test)]
mod db_tests {
    use super::*;
    use crate::agent_host::scripted::ScriptedHost;

    fn seed(db: &Database, id: &str, harness: &str) {
        db.with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id,
                    harness,
                    label: id,
                    cwd: "/w",
                    mission_id: None,
                    placement: registry::Placement {
                        host: "local",
                        agent_name: id,
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
    }

    fn host() -> ScriptedHost {
        ScriptedHost::new(std::path::PathBuf::from("/nonexistent")).without_binary_preflight()
    }

    #[test]
    fn three_running_claude_sessions_send_the_next_start_to_codex() {
        let db = Arc::new(Database::open_memory().unwrap());
        for i in 0..3 {
            seed(&db, &format!("hs-c{i}"), "claude-code");
        }
        let cfg = HqConfig::default();
        let c = resolve_auto(&db, &cfg, &host(), None, &[], None).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
        assert!(c.then.contains(&"claude-code".to_string()));
    }

    fn store_week(db: &Database, lane: &str, used: f64, days_left: i64) {
        use chrono::Duration;
        use hq_core::quota::{Confidence, LaneQuota, QuotaSource, QuotaWindow, WindowKind};
        let now = chrono::Utc::now();
        let q = LaneQuota {
            lane: lane.into(),
            account: None,
            windows: vec![QuotaWindow {
                pool: None,
                label: "week".into(),
                kind: WindowKind::Weekly,
                used_percent: Some(used),
                remaining: None,
                resets_at: Some(now + Duration::days(days_left)),
            }],
            source: QuotaSource::Api,
            observed_at: now,
            confidence: Confidence::Live,
            reason: None,
        };
        db.with_conn(|c| hq_db::lane_quota_samples::insert(c, "local", &q))
            .unwrap();
    }

    #[test]
    fn a_week_being_spent_too_fast_sends_the_next_start_to_the_next_agent() {
        let db = Arc::new(Database::open_memory().unwrap());
        let cfg = HqConfig::default();
        // 20% used one day into the week: heading for 140%.
        store_week(&db, "claude", 20.0, 6);
        // 5% used one day in is well under pace.
        store_week(&db, "codex", 5.0, 6);
        let c = resolve_auto(&db, &cfg, &host(), None, &[], None).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
        assert!(c.reason.contains("claude-code"), "{}", c.reason);
        // On pace, the owner's first choice stands.
        let db = Arc::new(Database::open_memory().unwrap());
        store_week(&db, "claude", 10.0, 3);
        let c = resolve_auto(&db, &cfg, &host(), None, &[], None).unwrap();
        assert_eq!(c.harness, "claude-code");
    }

    fn skipped_why<'a>(c: &'a Choice, lane: &str) -> Option<&'a str> {
        c.skipped
            .iter()
            .find(|(n, _)| n == lane)
            .map(|(_, why)| why.as_str())
    }

    #[test]
    fn another_computers_last_check_skips_a_helper_that_is_not_there_or_not_signed_in() {
        let db = Arc::new(Database::open_memory().unwrap());
        let cfg = HqConfig::default();
        let h = host();
        let name = h.name().to_string();
        hq_db::helper_status::record(&db, &name, "claude-code", false, None, None).unwrap();
        hq_db::helper_status::record(&db, &name, "codex", true, Some(false), None).unwrap();
        let c = resolve_auto(&db, &cfg, &h, Some(Purpose::Code), &[], None).unwrap();
        assert_ne!(c.harness, "claude-code");
        assert_ne!(c.harness, "codex");
        assert!(
            skipped_why(&c, "claude-code").is_some_and(|w| w.contains("not installed")),
            "{c:?}"
        );
        assert!(
            skipped_why(&c, "codex").is_some_and(|w| w.contains("not signed in")),
            "{c:?}"
        );
    }

    #[test]
    fn a_check_that_could_not_tell_or_never_ran_leaves_the_helper_alone() {
        let db = Arc::new(Database::open_memory().unwrap());
        let cfg = HqConfig::default();
        let h = host();
        let name = h.name().to_string();
        // Installed with no way to ask about sign-in, and a different computer's bad reading.
        hq_db::helper_status::record(&db, &name, "claude-code", true, None, None).unwrap();
        hq_db::helper_status::record(&db, "elsewhere", "claude-code", false, None, None).unwrap();
        let c = resolve_auto(&db, &cfg, &h, Some(Purpose::Code), &[], None).unwrap();
        assert_eq!(c.harness, "claude-code", "{c:?}");
        assert!(c.skipped.is_empty(), "{c:?}");
    }

    #[test]
    fn a_lane_in_cooldown_is_passed_over_until_it_ends() {
        use hq_db::lane_health::{KIND_QUOTA, record_cooldown};
        let db = Arc::new(Database::open_memory().unwrap());
        let cfg = HqConfig::default();
        let h = host();
        let name = h.name().to_string();
        let now = chrono::Utc::now().timestamp();
        record_cooldown(
            &db,
            &name,
            "claude-code",
            KIND_QUOTA,
            "it ran into a usage limit",
            None,
            now,
        )
        .unwrap();
        let c = resolve_auto(&db, &cfg, &h, Some(Purpose::Code), &[], None).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
        let why = skipped_why(&c, "claude-code").unwrap();
        assert!(why.contains("usage limit") && why.contains("30"), "{why}");
        // The same lane on another computer is not resting.
        let other = ScriptedHost::new(std::path::PathBuf::from("/nonexistent"))
            .without_binary_preflight()
            .named("elsewhere");
        let c = resolve_auto(&db, &cfg, &other, Some(Purpose::Code), &[], None).unwrap();
        assert_eq!(c.harness, "claude-code", "{c:?}");
        // A cooldown that ended an hour ago no longer counts.
        record_cooldown(
            &db,
            &name,
            "claude-code",
            KIND_QUOTA,
            "old",
            None,
            now - 3_600,
        )
        .unwrap();
        let c = resolve_auto(&db, &cfg, &h, Some(Purpose::Code), &[], None).unwrap();
        assert_eq!(c.harness, "claude-code", "{c:?}");
    }

    #[test]
    fn the_owners_cap_and_a_narrowed_list_both_hold() {
        let db = Arc::new(Database::open_memory().unwrap());
        seed(&db, "hs-c0", "claude-code");
        let mut cfg = HqConfig::default();
        cfg.agent_host
            .spawn_limits
            .max_live_per_harness
            .insert("claude-code".into(), 1);
        let c = resolve_auto(&db, &cfg, &host(), Some(Purpose::Code), &[], None).unwrap();
        assert_eq!(c.harness, "codex");
        assert!(
            c.skipped
                .iter()
                .any(|(n, why)| n == "claude-code" && why.contains("live cap"))
        );
        // A delegation may only use its own agent and the ones opened to teams.
        let allowed = ["claude-code".to_string(), "pi".to_string()];
        let only = resolve_auto(&db, &cfg, &host(), None, &[], Some(&allowed)).unwrap();
        assert_eq!(only.harness, "pi");
        let none: [String; 0] = [];
        assert!(resolve_auto(&db, &cfg, &host(), None, &[], Some(&none)).is_err());
    }

    #[test]
    fn a_general_purpose_agent_is_never_chosen_for_code_and_a_reviewer_avoids_the_writer() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.code = vec!["hermes".into(), "codex".into()];
        let c = resolve_auto(&db, &cfg, &host(), Some(Purpose::Code), &[], None).unwrap();
        assert_eq!(c.harness, "codex");
        assert!(c.skipped[0].1.contains("general-purpose"));
        cfg.agent_host.routing.review = vec!["codex".into(), "claude-code".into()];
        let writers = ["codex".to_string()];
        let r = resolve_auto(&db, &cfg, &host(), Some(Purpose::Review), &writers, None).unwrap();
        assert_eq!(r.harness, "claude-code");
    }

    #[test]
    fn resolve_auto_demotes_lane_with_high_recent_crash_rate_from_db() {
        let db = Arc::new(Database::open_memory().unwrap());
        let cfg = HqConfig::default();
        // 3 exited claude-code runs, 2 crashed -> 67% crash rate (>40%), >=3 runs.
        for (i, code) in [(0, 1), (1, 1), (2, 0)] {
            let id = format!("hs-cc-{i}");
            seed(&db, &id, "claude-code");
            db.with_conn(|c| {
                c.execute(
                    "UPDATE harness_sessions SET status = 'exited' WHERE id = ?1",
                    [&id],
                )?;
                registry::record_event(
                    c,
                    &id,
                    "exited",
                    "supervisor",
                    Some(&format!(r#"{{"exit_code":{code}}}"#)),
                )?;
                Ok(())
            })
            .unwrap();
        }
        let c = resolve_auto(&db, &cfg, &host(), Some(Purpose::Code), &[], None).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
        assert!(c.reason.contains("demoted for reliability"), "{}", c.reason);
        assert!(c.then.contains(&"claude-code".to_string()));
    }

    fn seed_non_counting_sessions(db: &Database, harness: &str) {
        seed(db, "hs-idle", harness);
        seed(db, "hs-done", harness);
        seed(db, "hs-desktop", harness);
        seed(db, "hs-child", harness);
        db.with_conn(|c| {
            registry::set_seen(c, "hs-idle", "idle")?;
            registry::set_seen(c, "hs-done", "done")?;
            registry::set_origin(c, "hs-desktop", registry::ORIGIN_DESKTOP)?;
            registry::set_seen(c, "hs-desktop", "working")?;
            registry::set_seen(c, "hs-child", "working")?;
            c.execute(
                "UPDATE harness_sessions SET parent_session_id = 'hs-root' WHERE id = 'hs-child'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn idle_done_desktop_and_parented_sessions_do_not_eat_lane_cap() {
        let db = Arc::new(Database::open_memory().unwrap());
        seed_non_counting_sessions(&db, "claude-code");

        let mut cfg = HqConfig::default();
        cfg.agent_host
            .spawn_limits
            .max_live_per_harness
            .insert("claude-code".into(), 1);

        let lanes = lanes_for(&db, &cfg, &host(), Purpose::Code, None);
        let claude = lanes.iter().find(|l| l.name == "claude-code").unwrap();
        assert_eq!(claude.running, 0, "{claude:?}");
        assert!(claude.unusable.is_none(), "{claude:?}");
        let spawn_count = db
            .with_conn(|c| registry::count_active_unparented_for_harness(c, "claude-code"))
            .unwrap();
        assert_eq!(spawn_count, 0);

        let c = resolve_auto(&db, &cfg, &host(), Some(Purpose::Code), &[], None).unwrap();
        assert_eq!(c.harness, "claude-code", "{c:?}");

        // Adding one active working unparented session hits the cap in both choose and spawn_limits.
        seed(&db, "hs-work", "claude-code");
        db.with_conn(|c| registry::set_seen(c, "hs-work", "working"))
            .unwrap();

        let lanes = lanes_for(&db, &cfg, &host(), Purpose::Code, None);
        let claude = lanes.iter().find(|l| l.name == "claude-code").unwrap();
        assert_eq!(claude.running, 1, "{claude:?}");
        assert!(
            claude
                .unusable
                .as_deref()
                .is_some_and(|w| w.contains("live cap")),
            "{claude:?}"
        );
        let spawn_count = db
            .with_conn(|c| registry::count_active_unparented_for_harness(c, "claude-code"))
            .unwrap();
        assert_eq!(spawn_count, 1);

        let c = resolve_auto(&db, &cfg, &host(), Some(Purpose::Code), &[], None).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
        assert!(
            skipped_why(&c, "claude-code").is_some_and(|w| w.contains("live cap")),
            "{c:?}"
        );
        let err = crate::harness_session::spawn_limits::reserve(
            &db,
            &cfg.agent_host.spawn_limits,
            &cfg.budgets,
            "claude-code",
            1_800_000_000,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("lane claude-code is full"), "{err}");
    }

    #[test]
    fn idle_done_desktop_and_parented_sessions_do_not_trigger_spread_after() {
        let db = Arc::new(Database::open_memory().unwrap());
        seed_non_counting_sessions(&db, "claude-code");

        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.spread_after = 2;

        let c = resolve_auto(&db, &cfg, &host(), Some(Purpose::Code), &[], None).unwrap();
        assert_eq!(c.harness, "claude-code", "{c:?}");

        // Two active working unparented sessions cross spread_after = 2 and match spawn_limits.
        for id in ["hs-work-1", "hs-work-2"] {
            seed(&db, id, "claude-code");
            db.with_conn(|c| registry::set_seen(c, id, "working"))
                .unwrap();
        }

        let lanes = lanes_for(&db, &cfg, &host(), Purpose::Code, None);
        let claude = lanes.iter().find(|l| l.name == "claude-code").unwrap();
        assert_eq!(claude.running, 2, "{claude:?}");
        let spawn_count = db
            .with_conn(|c| registry::count_active_unparented_for_harness(c, "claude-code"))
            .unwrap();
        assert_eq!(spawn_count, 2);

        let c = resolve_auto(&db, &cfg, &host(), Some(Purpose::Code), &[], None).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
        assert!(c.reason.contains("already runs 2"), "{}", c.reason);
    }

    fn brain_cfg(primary: &str) -> HqConfig {
        let mut cfg = HqConfig {
            backends: serde_yaml::from_str(&format!(
                "primary: {primary}\nbackends:\n  - name: copilot\n    kind: github-copilot-api\n  - name: router\n    kind: openrouter\n"
            ))
            .unwrap(),
            ..Default::default()
        };
        cfg.agent_host.harness_profiles.insert(
            "copilot-lean".into(),
            hq_core::config::HarnessProfileConfig {
                base: "github-copilot".into(),
                quota: Some(hq_core::config::QuotaCommandConfig {
                    command: vec!["true".into()],
                    timeout_secs: 1,
                }),
                ..Default::default()
            },
        );
        cfg.agent_host.routing.code = vec![
            "github-copilot".into(),
            "copilot-lean".into(),
            "codex".into(),
        ];
        cfg
    }

    #[test]
    fn the_brains_meter_is_never_picked_while_the_hard_cap_is_on() {
        let db = Arc::new(Database::open_memory().unwrap());
        let pick = |cfg: &HqConfig| resolve_auto(&db, cfg, &host(), None, &[], None);
        let cfg = brain_cfg("copilot");
        let c = pick(&cfg).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
        assert!(c.then.is_empty(), "no last resort: {c:?}");
        assert!(skipped_why(&c, "copilot-lean").is_some_and(|w| w.contains("hard cap")));
        // A busy agent is not an exhausted one.
        for i in 0..3 {
            seed(&db, &format!("hs-x{i}"), "codex");
        }
        assert_eq!(pick(&cfg).unwrap().harness, "codex");
        // Switching the brain releases the agent at once.
        assert_eq!(
            pick(&brain_cfg("router")).unwrap().harness,
            "github-copilot"
        );
        // Alone in the list, the meter's agent is refused rather than used.
        let mut alone = cfg.clone();
        alone.agent_host.routing.code = vec!["copilot-lean".into()];
        assert!(pick(&alone).is_err());
    }

    #[test]
    fn with_the_cap_off_the_brains_meter_is_the_last_resort() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = brain_cfg("copilot");
        cfg.agent_host.spawn_limits.brain_meter_cap = false;
        let c = resolve_auto(&db, &cfg, &host(), None, &[], None).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
        assert_eq!(c.then, ["github-copilot", "copilot-lean"]);
        cfg.agent_host.routing.code = vec!["copilot-lean".into()];
        let c = resolve_auto(&db, &cfg, &host(), None, &[], None).unwrap();
        assert_eq!(c.harness, "copilot-lean");
    }

    #[test]
    fn a_start_that_names_the_brains_meter_is_refused() {
        let cfg = brain_cfg("copilot");
        for name in ["github-copilot", "copilot", "copilot-lean"] {
            let err = refuse_shared_meter(&cfg, name).unwrap_err().to_string();
            assert!(err.contains("GitHub Copilot"), "{name}: {err}");
        }
        assert!(refuse_shared_meter(&cfg, "codex").is_ok());
        assert!(refuse_shared_meter(&brain_cfg("router"), "copilot-lean").is_ok());
        let mut open = cfg;
        open.agent_host.spawn_limits.brain_meter_cap = false;
        assert!(refuse_shared_meter(&open, "copilot-lean").is_ok());
    }

    #[test]
    fn opencode_is_refused_only_while_the_brain_is_opencode_go() {
        let cfg = |primary: &str| {
            HqConfig {
            backends: serde_yaml::from_str(&format!(
                "primary: {primary}\nbackends:\n  - name: go\n    kind: opencode-go\n  - name: copilot\n    kind: github-copilot-api\n"
            ))
            .unwrap(),
            ..Default::default()
        }
        };
        assert!(refuse_shared_meter(&cfg("go"), "opencode").is_err());
        assert!(refuse_shared_meter(&cfg("copilot"), "opencode").is_ok());
        assert!(refuse_shared_meter(&cfg("copilot"), "github-copilot").is_err());
    }

    #[test]
    fn an_alias_in_the_routing_list_sees_its_own_cooldown() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.code = vec!["agy".into(), "codex".into()];
        let h = host();
        crate::harness_session::lane_walk::rest_failed_lane(
            &db,
            h.name(),
            "agy",
            "Authentication required",
            true,
        );
        let c = resolve_auto(&db, &cfg, &h, None, &[], None).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
    }

    #[test]
    fn an_agent_that_never_came_up_rests() {
        let db = Arc::new(Database::open_memory().unwrap());
        let h = host();
        crate::harness_session::lane_walk::rest_failed_lane(
            &db,
            h.name(),
            "claude-code",
            "harness 'claude-code' did not start on host 'local' within 30s",
            true,
        );
        let c = resolve_auto(&db, &HqConfig::default(), &h, None, &[], None).unwrap();
        assert!(skipped_why(&c, "claude-code").is_some_and(|w| w.contains("did not start")));
    }

    #[test]
    fn a_live_reading_with_room_ranks_ahead_of_an_unknown_one() {
        use hq_core::quota::{Confidence, LaneQuota, QuotaSource, QuotaWindow, WindowKind};
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.code = vec!["claude-code".into(), "codex".into()];
        let h = host();
        let q = LaneQuota {
            lane: "codex".into(),
            account: None,
            windows: vec![QuotaWindow {
                pool: None,
                label: "week".into(),
                kind: WindowKind::Weekly,
                used_percent: Some(5.0),
                remaining: None,
                resets_at: Some(chrono::Utc::now() + chrono::Duration::days(6)),
            }],
            source: QuotaSource::Api,
            observed_at: chrono::Utc::now(),
            confidence: Confidence::Live,
            reason: None,
        };
        db.with_conn(|c| hq_db::lane_quota_samples::insert(c, h.name(), &q))
            .unwrap();
        let pick = |cfg: &HqConfig| resolve_auto(&db, cfg, &h, None, &[], None).unwrap();
        let c = pick(&cfg);
        assert_eq!(c.harness, "codex", "{c:?}");
        assert!(c.reason.contains("no live quota reading"), "{c:?}");
        cfg.quota.enabled = false;
        assert_eq!(pick(&cfg).harness, "claude-code");
    }
}
