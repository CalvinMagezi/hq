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
//! of one HQ knows nothing about, and among those the one with the most allowance left goes first
//! (in bands of 10 points, so a 2 point difference never moves anyone; `lane_gate::remaining_pct`).
//! Within one band a build prefers the lane whose past builds fared best on the owner's own work (first CI result, rework: `builder_outcomes`), and a review the lane that fits the code under review: the stacks the owner
//! listed as its strengths and what its past reviews of that stack earned (`review_outcomes`). An agent that draws on the same meter as HQ's own brain (the
//! primary backend, read from the config at each pick) is never picked, and `launch_session`
//! refuses it by name too (`brain_guard::refuse`). With `spawn_limits.brain_meter_cap` off it is
//! only reserved: chosen when no other can take the work, and naming it works.
//!
//! The pick is plain code over the config, the registry and the stored quota readings. No model
//! chooses, and nothing here leaves the machine.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, bail};
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use serde_json::{Value, json};

use super::review_profile::ReviewProfile;
use super::weight::{self, Weight, Work};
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
/// Days of history routing judges a lane on. Shorter than the scorecard's 30, so a lane that was
/// broken last month (an install fixed since, a model swapped) is not held against it for weeks.
pub const ROUTING_WINDOW_DAYS: u32 = 7;
/// Seconds a demoted lane is left alone before routing gives it one trial run (see
/// [`Context::on_probation`]). Without it a lane with a bad record gets no work, so it can never
/// show that it recovered.
pub const PROBATION_AFTER_SECS: i64 = 6 * 3600;

/// Optional routing context. Defaults to empty so existing callers keep working unchanged.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// Rolling-window scorecard rows used for bounded reliability demotion.
    pub scorecard: Vec<hq_db::helper_scorecard::ScorecardRow>,
    /// The purpose the pick is for, so a lane is judged on its record for that purpose only.
    /// `None` matches any purpose.
    pub purpose: Option<Purpose>,
    /// The code a review is about, when the caller knows it (`review_profile`).
    pub review: Option<ReviewProfile>,
    /// Learned review scores by `(canonical agent, stack tag)` from `review_outcomes`, each in
    /// [-20, 20] and 0 until a lane has three outcomes for that tag.
    pub review_scores: HashMap<(String, String), i32>,
    /// How heavy the work is (`weight`); standard when nothing says otherwise, which ranks lanes as
    /// they always were.
    pub work: Work,
    /// What each profile of the owner's config is trusted with, by profile name. A lane that is
    /// not here has the built-in guess for its agent (`weight::default_ceiling`).
    pub ceilings: HashMap<String, Weight>,
    /// When each agent (canonical name) last started a session for this purpose, Unix seconds.
    pub last_run: HashMap<String, i64>,
    /// What each builder lane earned on the owner's own work (`builder_outcomes`), by canonical
    /// agent, each in [-20, 20] and 0 until a lane has three outcomes. Loaded for code work only.
    pub builder_scores: HashMap<String, i32>,
}

impl Context {
    /// The rolling scorecard for `purpose` from the database. A failed read is logged and
    /// leaves the context empty, so routing carries on without demotion.
    pub fn load(db: &Database, purpose: Purpose) -> Self {
        let scorecard = db
            .with_conn(|c| {
                hq_db::helper_scorecard::rollup(
                    c,
                    ROUTING_WINDOW_DAYS,
                    Some(purpose.as_str()),
                )
            })
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "helper scorecard unavailable, routing without reliability demotion");
                Vec::new()
            });
        let builder_scores = if purpose == Purpose::Code {
            let now = chrono::Utc::now().timestamp();
            db.with_conn(|c| Ok(hq_db::builder_outcomes::scores(c, now)))
                .unwrap_or_default()
        } else {
            HashMap::new()
        };
        let review_scores = if purpose == Purpose::Review {
            let now = chrono::Utc::now().timestamp();
            db.with_conn(|c| Ok(hq_db::review_outcomes::scores(c, now)))
                .unwrap_or_default()
        } else {
            HashMap::new()
        };
        let last_run = db
            .with_conn(|c| hq_db::helper_scorecard::last_started(c, Some(purpose.as_str())))
            .map(|m| {
                m.into_iter()
                    .map(|(h, at)| (super::spec::canonical_name(&h).to_string(), at))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            scorecard,
            purpose: Some(purpose),
            review: None,
            review_scores,
            last_run,
            builder_scores,
            ..Self::default()
        }
    }

    /// The same context for work of this weight, with the owner's profile ceilings read from `cfg`.
    pub fn with_work(mut self, cfg: &hq_core::config::AgentHostConfig, work: &Work) -> Self {
        self.ceilings = cfg
            .harness_profiles
            .keys()
            .map(|name| (name.clone(), weight::profile_ceiling(cfg, name)))
            .collect();
        self.work = work.clone();
        self
    }

    /// The heaviest work this lane is trusted with.
    pub fn ceiling(&self, harness: &str) -> Weight {
        self.ceilings.get(harness).copied().unwrap_or_else(|| {
            let canon = super::spec::canonical_name(harness);
            self.ceilings
                .get(canon)
                .copied()
                .unwrap_or_else(|| weight::default_ceiling(canon))
        })
    }

    /// How far this lane is from fitting the work (0 is best). All lanes are 0 for standard work.
    pub fn misfit(&self, harness: &str) -> u8 {
        weight::misfit(self.work.weight, self.ceiling(harness))
    }

    /// Whether `harness` is demoted and has been left alone long enough for one trial run. Heavy
    /// work never carries a trial: it is not the place to find out whether a lane has recovered.
    pub fn on_probation(&self, harness: &str, demoted: bool) -> Option<i64> {
        if !demoted || self.work.weight == Weight::Heavy {
            return None;
        }
        let last = *self.last_run.get(super::spec::canonical_name(harness))?;
        let idle = chrono::Utc::now().timestamp() - last;
        (idle >= PROBATION_AFTER_SECS).then_some(idle)
    }

    /// The same context for a review of the code `profile` describes.
    pub fn for_review_of(mut self, profile: Option<ReviewProfile>) -> Self {
        self.review = profile;
        self
    }

    /// What this agent's past reviews of the code under review earned: the mean of its score for
    /// each tag of the diff, 0 when there is no profile or no record.
    pub fn review_score(&self, harness: &str) -> i32 {
        let Some(profile) = &self.review else {
            return 0;
        };
        let canon = super::spec::canonical_name(harness);
        let tags = profile.tags();
        let sum: i32 = tags
            .iter()
            .map(|t| {
                self.review_scores
                    .get(&(canon.to_string(), t.clone()))
                    .copied()
                    .unwrap_or(0)
            })
            .sum();
        (sum / tags.len().max(1) as i32).clamp(
            -hq_db::review_outcomes::MAX_SCORE,
            hq_db::review_outcomes::MAX_SCORE,
        )
    }

    /// What this agent's past builds earned on the owner's own work, 0 with no record.
    pub fn builder_score(&self, harness: &str) -> i32 {
        let canon = super::spec::canonical_name(harness);
        self.builder_scores.get(canon).copied().unwrap_or(0).clamp(
            -hq_db::review_outcomes::MAX_SCORE,
            hq_db::review_outcomes::MAX_SCORE,
        )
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
    /// How much allowance a fresh live reading says is left, 0 to 100 (`lane_gate::remaining_pct`).
    /// `None` when HQ has no fresh reading.
    pub remaining_pct: Option<u8>,
    /// How much allowance this agent will lose unused when a weekly or monthly window resets soon
    /// (`lane_gate::expiring_room`), 0 to 100. A start with a choice goes here first: allowance
    /// that lapses cannot be kept. `None` when nothing worth using is about to lapse.
    pub expiring_pct: Option<u8>,
    /// How well the stacks the owner listed for this agent fit the code under review.
    pub stack_affinity: i32,
    /// What this agent's record earned for this kind of start, in [-20, 20]: its past reviews of
    /// that code (`review_outcomes`) for a review, how its past builds fared on the owner's own
    /// work (`builder_outcomes`) for code. Only ever a tie-break inside an allowance band.
    pub review_score: i32,
    /// `Some(why)` when the agent shares a meter with HQ's brain: it is used only when no other
    /// agent can take the work.
    pub reserved: Option<String>,
    /// True when the lane is paid by the call (`metered::is_metered`): it still takes work, but
    /// after every lane that costs nothing extra, so a plan's allowance is spent first.
    pub metered: bool,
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
    // Allowance first: a lane with room and the most left, then one HQ knows nothing about, then
    // one running out. The sort is stable, so equal lanes keep the owner's order, and the stricter
    // groupings below still come ahead of it.
    let before = usable.first().copied();
    // The allowance group first (so a lane running out stays behind whatever fits), then how well
    // the lane fits the work, then the allowance band and the stack fit. Standard work has no
    // difference in fit, so its order is what it was.
    // Allowance about to lapse comes right after fit: it is spent now or never.
    usable.sort_by_key(|l| {
        let (group, band, fit) = rank_key(l);
        let lapsing = Reverse(l.expiring_pct.map_or(0, |p| p / 10 + 1));
        (group, ctx.misfit(&l.name), lapsing, band, fit)
    });
    if let (Some(was), Some(now)) = (before, usable.first().copied())
        && was.name != now.name
    {
        reason = why_first(was, now, ctx);
    }
    // A lane paid by the call goes behind every lane that costs nothing extra, so a plan's
    // allowance is spent first. The stricter rules below (reliability, silence, review
    // independence, the brain's meter) still decide over it.
    let (plan, paid): (Vec<&Lane>, Vec<&Lane>) = usable.iter().partition(|l| !l.metered);
    if !plan.is_empty()
        && !paid.is_empty()
        && let Some(first) = usable.first().filter(|l| l.metered)
    {
        reason = format!(
            "{} is paid by the call, so {} goes first",
            first.name, plan[0].name
        );
        usable = plan.into_iter().chain(paid).collect();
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
    let writes = |l: &Lane| {
        avoid
            .iter()
            .any(|a| super::spec::canonical_name(a) == super::spec::canonical_name(&l.name))
    };
    let (apart, shared): (Vec<&Lane>, Vec<&Lane>) = usable.iter().partition(|l| !writes(l));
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
    // One trial for a demoted lane left alone for a while, so a lane with a bad record can show it
    // recovered. Never a lane that cannot report back, one a reviewer avoids, or heavy work.
    if let Some((at, idle)) = usable.iter().enumerate().find_map(|(i, l)| {
        let demoted = unreliable_why(l).is_some();
        (!l.silent && !writes(l))
            .then(|| ctx.on_probation(&l.name, demoted))
            .flatten()
            .map(|idle| (i, idle))
    }) && at > 0
    {
        let lane = usable.remove(at);
        reason = format!(
            "{} gets a trial run: it was demoted for reliability ({}) and has had no work for {}",
            lane.name,
            unreliable_why(lane).unwrap_or_default(),
            idle_words(idle)
        );
        usable.insert(0, lane);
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
    if ctx.work.weight != Weight::Standard && !reason.contains(ctx.work.weight.as_str()) {
        reason = format!(
            "{reason} (the work is {}: {})",
            ctx.work.weight.as_str(),
            ctx.work.why
        );
    }
    Some(Choice {
        harness: chosen.name.clone(),
        reason,
        skipped,
        then,
        fallback: None,
    })
}

fn idle_words(secs: i64) -> String {
    if secs >= 2 * 86_400 {
        format!("{} days", secs / 86_400)
    } else {
        format!("{} hours", secs / 3600)
    }
}

/// Where a lane stands for the allowance ordering, smallest first: `(group, headroom band, fit)`.
/// Group 0 has a fresh reading with room, 1 has none, 2 is on course to run out. Inside a group
/// the band is the allowance left in steps of 10 points (more first), and inside a band the better
/// fit for the code under review goes first.
pub fn rank_key(l: &Lane) -> (u8, Reverse<u8>, Reverse<i32>) {
    let band = l.remaining_pct.map_or(u8::from(l.verified), |p| p / 10 + 1);
    let group = match (l.pressure.is_some(), band) {
        (true, _) => 2,
        (false, 0) => 1,
        (false, _) => 0,
    };
    (
        group,
        Reverse(band),
        Reverse(l.stack_affinity + l.review_score),
    )
}

/// Why `now` goes first when `was` led the owner's order.
fn why_first(was: &Lane, now: &Lane, ctx: &Context) -> String {
    let (a, b) = (rank_key(was), rank_key(now));
    if was.pressure.is_some() && now.pressure.is_none() {
        return format!(
            "{} is on course to run out of allowance ({}), so {} goes first",
            was.name,
            was.pressure.as_deref().unwrap_or_default(),
            now.name
        );
    }
    if a.0 == b.0 && ctx.misfit(&was.name) != ctx.misfit(&now.name) {
        return format!(
            "this is {} work ({}), which {} suits better than {}, so it goes first",
            ctx.work.weight.as_str(),
            ctx.work.why,
            now.name,
            was.name
        );
    }
    if let (None, Some(lapse)) = (was.expiring_pct, now.expiring_pct)
        && a.0 == b.0
    {
        return format!(
            "{} would lose about {lapse}% of its allowance when it resets soon, so {} goes first and uses it",
            now.name, now.name
        );
    }
    if a.0 == 1 && b.0 == 0 {
        return format!(
            "{} has no live quota reading with room, so {} goes first",
            was.name, now.name
        );
    }
    if let (Some(x), Some(y)) = (was.remaining_pct, now.remaining_pct)
        && a.1 != b.1
    {
        return format!(
            "{} has {y}% of its allowance left against {x}% for {}, so {} goes first",
            now.name, was.name, now.name
        );
    }
    format!(
        "{} has the better record for this work (stack fit {}, record {}), so it goes first",
        now.name, now.stack_affinity, now.review_score
    )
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

/// Why the agent `name` cannot start on `host` for `purpose` now, or `None` when it can: the same
/// check the routing list is walked with, for a start that names its agent.
pub fn lane_gap(
    db: &Arc<Database>,
    cfg: &HqConfig,
    host: &dyn HostBackend,
    name: &str,
    purpose: Purpose,
) -> Option<String> {
    let harness = match super::spec::resolve_in(&cfg.agent_host, name) {
        Ok(h) => h,
        Err(_) => return Some("not a known agent".to_string()),
    };
    let running = running_by_agent(db)
        .get(super::spec::canonical_name(name))
        .copied()
        .unwrap_or(0);
    why_not(db, cfg, host, &harness, purpose, running)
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

/// `order` with each built-in agent's extra seats (`lane_gate::seats_of`) put right after it,
/// unless the owner already listed the seat somewhere, where it stays.
fn with_seats(cfg: &hq_core::config::AgentHostConfig, order: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(order.len());
    for name in &order {
        out.push(name.clone());
        for seat in crate::lane_gate::seats_of(cfg, name) {
            if !order.contains(&seat) && !out.contains(&seat) {
                out.push(seat);
            }
        }
    }
    out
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
    lanes.sort_by_key(|l| (l.reserved.is_some(), l.metered));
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
    // A start HQ routes itself also tries the owner's extra seats of each agent (a second
    // subscription set up as a profile) right after that agent. A delegation limited to its own
    // agent and the ones the owner opened to teams keeps to those.
    if allowed.is_none() {
        order = with_seats(&cfg.agent_host, order);
    }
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
            let remaining_pct = quota_lane.as_ref().and_then(|lane| {
                crate::lane_gate::remaining_pct(&cfg.quota, &stored, host.name(), lane, now)
            });
            let expiring_pct = quota_lane.as_ref().and_then(|lane| {
                crate::lane_gate::expiring_room(&cfg.quota, &stored, host.name(), lane, now)
            });
            let stack_affinity = ctx.review.as_ref().map_or(0, |profile| {
                let strengths = cfg
                    .agent_host
                    .harness_profiles
                    .get(&name)
                    .or_else(|| cfg.agent_host.harness_profiles.get(&canon(&name)))
                    .map(|p| p.strengths.as_slice())
                    .unwrap_or_default();
                super::review_profile::affinity(profile, strengths)
            });
            // A review is scored on its past reviews of this kind of code, a build on how the
            // lane's past builds fared on the owner's own work.
            let review_score = match purpose {
                Purpose::Code => ctx.builder_score(&name),
                _ => ctx.review_score(&name),
            };
            let reserved = super::brain_guard::reserved_why(cfg, &name);
            let metered = super::metered::is_metered(&cfg.agent_host, &name);
            let unusable = match &reserved {
                Some(why) if hard_cap && unusable.is_none() => Some(format!("{why} (hard cap)")),
                _ => unusable,
            };
            // The charter's paid-by-the-call line has passed: this lane takes no more of its work.
            let unusable = match unusable {
                None if metered && ctx.work.pacing.is_some_and(|p| p.metered_stop) => Some(
                    "the charter's paid-by-the-call line (metered_soft_usd) has passed".to_string(),
                ),
                other => other,
            };
            let pacing = ctx.work.pacing.map(|p| p.pacing());
            let pressure = quota_lane
                .and_then(|lane| {
                    crate::lane_gate::pressure_paced(
                        &cfg.quota,
                        &stored,
                        host.name(),
                        &lane,
                        now,
                        pacing,
                    )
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
                remaining_pct,
                expiring_pct,
                stack_affinity,
                review_score,
                reserved,
                metered,
            }
        })
        .collect()
}

/// The words an auto start fails with when every agent is spent, resting, full or not installed
/// here, which can pass by itself.
const NO_LANE_NOW: &str = "no agent can take";

/// Whether a failed start only says that no lane can take the work right now, so trying again
/// later is worth it. A misconfiguration ("no agent is allowed") or any other error is not.
pub fn is_lane_wait(message: &str) -> bool {
    message.contains(NO_LANE_NOW)
        || message.contains(super::admit::WAIT_WORDS)
        || message.contains(super::placement::WAIT_WORDS)
}

/// When the first agent of `purpose`'s routing order is known to be usable again on `host`, and
/// which: the earlier of a rest that ends (`lane_health`) and a quota window that resets
/// (`lane_gate::blocked_until`), for a timed wake instead of polling. `None` when nothing says.
/// Unix seconds.
pub fn next_opening(
    db: &Database,
    cfg: &HqConfig,
    host: &str,
    purpose: Purpose,
) -> Option<(i64, String)> {
    let now = chrono::Utc::now();
    let stored = stored_readings(db, cfg);
    let order = with_seats(
        &cfg.agent_host,
        cfg.agent_host.routing.order_for(purpose.as_str()),
    );
    order
        .into_iter()
        .filter_map(|name| {
            let canon = super::spec::canonical_name(&name).to_string();
            let rest = hq_db::lane_health::active_for(db, host, &canon, now.timestamp())
                .ok()
                .flatten()
                .map(|c| c.cooldown_until);
            let reset = crate::lane_gate::lane_for(&cfg.agent_host, &name)
                .and_then(|lane| {
                    crate::lane_gate::blocked_until(&cfg.quota, &stored, host, &lane, now)
                })
                .map(|at| at.timestamp());
            let at = match (rest, reset) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            }?;
            Some((at, name))
        })
        .min_by_key(|(at, _)| *at)
}

/// [`resolve_auto_for`] for work nothing is known about.
#[cfg(test)]
pub fn resolve_auto(
    db: &Arc<Database>,
    cfg: &HqConfig,
    host: &dyn HostBackend,
    purpose: Option<Purpose>,
    avoid: &[String],
    allowed: Option<&[String]>,
) -> Result<Choice> {
    resolve_auto_for(db, cfg, host, purpose, avoid, allowed, &Work::standard())
}

/// The agent for a start that names none, for work of a known weight, or an error saying what each
/// candidate lacked: light work prefers the lanes trusted with the least, heavy work the ones
/// trusted with the most.
pub fn resolve_auto_for(
    db: &Arc<Database>,
    cfg: &HqConfig,
    host: &dyn HostBackend,
    purpose: Option<Purpose>,
    avoid: &[String],
    allowed: Option<&[String]>,
    work: &Work,
) -> Result<Choice> {
    let purpose = purpose.unwrap_or(Purpose::Code);
    let ctx = Context::load(db, purpose).with_work(&cfg.agent_host, work);
    resolve_auto_with(db, cfg, host, Some(purpose), avoid, allowed, &ctx)
}

/// Same as [`resolve_auto_for`], with an explicit [`Context`].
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
                "{NO_LANE_NOW} {} work right now: {}. Name one with harness, or fix the first.",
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
            remaining_pct: None,
            expiring_pct: None,
            stack_affinity: 0,
            review_score: 0,
            reserved: None,
            metered: false,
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

    fn with_room(name: &str, left: u8) -> Lane {
        Lane {
            remaining_pct: Some(left),
            expiring_pct: None,
            verified: true,
            ..lane(name, 0, None)
        }
    }

    #[test]
    fn the_agent_with_the_most_allowance_left_beats_the_static_order() {
        let lanes = [with_room("claude-code", 30), with_room("codex", 85)];
        let c = pick(&lanes, 3, &[]).unwrap();
        assert_eq!(c.harness, "codex");
        assert!(
            c.reason.contains("85%") && c.reason.contains("30%"),
            "{}",
            c.reason
        );
        assert_eq!(c.then, ["claude-code"]);
        // Three lanes: most first, then the next most.
        let three = [with_room("a", 10), with_room("b", 55), with_room("c", 90)];
        let c = pick(&three, 3, &[]).unwrap();
        assert_eq!(
            (c.harness.as_str(), c.then),
            ("c", vec!["b".to_string(), "a".to_string()])
        );
    }

    #[test]
    fn allowance_that_is_about_to_lapse_is_spent_first_even_with_less_headroom() {
        let lapsing = Lane {
            expiring_pct: Some(60),
            ..with_room("codex", 60)
        };
        let lanes = [with_room("claude-code", 90), lapsing];
        let c = pick(&lanes, 3, &[]).unwrap();
        assert_eq!(c.harness, "codex");
        assert!(
            c.reason.contains("60%") && c.reason.contains("resets soon"),
            "{}",
            c.reason
        );
        assert_eq!(c.then, ["claude-code"]);
        // A lane running out is still behind every other group, lapsing room or not.
        let pressed = Lane {
            expiring_pct: Some(60),
            pressure: Some("week at 40%, heading for 140%".into()),
            ..with_room("pressed", 60)
        };
        let c = pick(&[pressed, with_room("claude-code", 10)], 3, &[]).unwrap();
        assert_eq!(c.harness, "claude-code");
    }

    #[test]
    fn headroom_is_compared_in_bands_of_ten_so_small_gaps_never_move_anyone() {
        // 82 and 88 share a band: the owner's order stands.
        let same = [with_room("claude-code", 82), with_room("codex", 88)];
        let c = pick(&same, 3, &[]).unwrap();
        assert_eq!(c.harness, "claude-code");
        assert_eq!(c.reason, "first usable agent in your routing list");
        // 79 and 81 are two points apart but in different bands.
        let apart = [with_room("claude-code", 79), with_room("codex", 81)];
        assert_eq!(pick(&apart, 3, &[]).unwrap().harness, "codex");
    }

    #[test]
    fn known_room_goes_ahead_of_unknown_and_unknown_ahead_of_running_out() {
        let running_out = Lane {
            remaining_pct: Some(95),
            expiring_pct: None,
            pressure: Some("week at 40%, heading for 140%".into()),
            ..with_room("pressed", 95)
        };
        let lanes = [
            running_out,
            lane("unknown", 0, None),
            with_room("known", 20),
        ];
        let c = pick(&lanes, 3, &[]).unwrap();
        assert_eq!(c.harness, "known");
        assert_eq!(c.then, ["unknown", "pressed"]);
        // Without a known lane the unknown one still beats the one running out.
        let two = [lanes[0].clone(), lanes[1].clone()];
        assert_eq!(pick(&two, 3, &[]).unwrap().harness, "unknown");
    }

    #[test]
    fn a_lane_paid_by_the_call_goes_behind_plan_lanes_but_still_takes_work_alone() {
        let metered = Lane {
            metered: true,
            ..with_room("gateway", 99)
        };
        let c = pick(&[metered.clone(), with_room("codex", 10)], 3, &[]).unwrap();
        assert_eq!(c.harness, "codex");
        assert!(c.reason.contains("paid by the call"), "{}", c.reason);
        assert_eq!(c.then, vec!["gateway".to_string()]);
        // Nothing else usable: it is chosen, never dropped.
        let gone = Lane {
            unusable: Some("full".into()),
            ..with_room("codex", 10)
        };
        let c = pick(&[metered, gone], 3, &[]).unwrap();
        assert_eq!(c.harness, "gateway");
    }

    #[test]
    fn the_hard_tiers_still_come_before_allowance() {
        // Reserved for HQ's brain: never ahead of an open lane, however much it has left.
        let reserved = Lane {
            reserved: Some("reserved for HQ's own brain".into()),
            ..with_room("copilot", 99)
        };
        let c = pick(&[reserved, with_room("codex", 10)], 3, &[]).unwrap();
        assert_eq!(c.harness, "codex");
        // Cannot report back: behind one that can.
        let silent = Lane {
            silent: true,
            ..with_room("pi", 99)
        };
        assert_eq!(
            pick(&[silent, with_room("codex", 10)], 3, &[])
                .unwrap()
                .harness,
            "codex"
        );
        // The builder's own agent, under either name, is avoided while another can review.
        let writers = ["agy".to_string()];
        let lanes = [with_room("antigravity", 99), with_room("codex", 10)];
        let c = pick(&lanes, 3, &writers).unwrap();
        assert_eq!(c.harness, "codex");
        assert!(c.reason.contains("did not write"), "{}", c.reason);
        // Alone, it still reviews.
        assert_eq!(
            pick(&lanes[..1], 3, &writers).unwrap().harness,
            "antigravity"
        );
        // An unusable lane is never picked for its allowance.
        let gone = Lane {
            unusable: Some("not installed".into()),
            ..with_room("cursor", 99)
        };
        assert_eq!(
            pick(&[gone, with_room("codex", 10)], 3, &[])
                .unwrap()
                .harness,
            "codex"
        );
    }

    #[test]
    fn a_crashing_agent_stays_behind_a_reliable_one_whatever_it_has_left() {
        let lanes = [with_room("claude-code", 95), with_room("codex", 20)];
        let ctx = Context {
            purpose: Some(Purpose::Code),
            scorecard: vec![scorecard_row("claude-code", "code", 3, 0.50, 0.0)],
            ..Context::default()
        };
        let c = pick_with(&lanes, 3, &[], &ctx).unwrap();
        assert_eq!(c.harness, "codex");
        assert!(c.reason.contains("demoted for reliability"), "{}", c.reason);
    }

    #[test]
    fn within_one_band_the_better_fit_for_the_code_goes_first() {
        let fit = |name: &str, left: u8, affinity: i32, record: i32| Lane {
            stack_affinity: affinity,
            review_score: record,
            ..with_room(name, left)
        };
        // Same band: the lane the owner listed for rust goes first.
        let lanes = [fit("claude-code", 85, 0, 0), fit("codex", 88, 6, 0)];
        let c = pick(&lanes, 3, &[]).unwrap();
        assert_eq!(c.harness, "codex");
        assert!(
            c.reason.contains("has the better record for this work"),
            "{}",
            c.reason
        );
        // A learned record moves it too, down as well as up.
        let lanes = [fit("claude-code", 85, 0, -8), fit("codex", 85, 0, 0)];
        assert_eq!(pick(&lanes, 3, &[]).unwrap().harness, "codex");
        let lanes = [fit("claude-code", 85, 0, 0), fit("codex", 85, 0, 9)];
        assert_eq!(pick(&lanes, 3, &[]).unwrap().harness, "codex");
        // Fit is the tie-break, never more: a lane with a band less allowance does not win on it.
        let lanes = [fit("claude-code", 85, 0, 0), fit("codex", 60, 9, 20)];
        assert_eq!(pick(&lanes, 3, &[]).unwrap().harness, "claude-code");
        // Equal fit and band: the owner's order, then spreading.
        let lanes = [fit("claude-code", 85, 3, 3), fit("codex", 85, 3, 3)];
        assert_eq!(pick(&lanes, 3, &[]).unwrap().harness, "claude-code");
    }

    #[test]
    fn spreading_still_hands_a_busy_best_lane_to_the_next() {
        let busy = Lane {
            running: 3,
            ..with_room("codex", 90)
        };
        let c = pick(&[busy, with_room("claude-code", 40)], 3, &[]).unwrap();
        assert_eq!(c.harness, "claude-code");
        assert!(c.reason.contains("already runs 3"), "{}", c.reason);
    }

    #[test]
    fn a_review_score_is_the_mean_over_the_diffs_tags_and_zero_without_a_record() {
        let profile = crate::harness_session::review_profile::from_numstat(
            "40\t0\ta.rs\n20\t0\tb.ts\n1\t0\tsandbox/x.rs\n",
        );
        let mut scores = HashMap::new();
        scores.insert(("codex".to_string(), "rust".to_string()), 12);
        scores.insert(("codex".to_string(), "ts".to_string()), -6);
        let ctx = Context {
            review_scores: scores,
            ..Context::default()
        }
        .for_review_of(profile);
        // rust, ts and security: (12 - 6 + 0) / 3.
        assert_eq!(ctx.review_score("codex"), 2);
        assert_eq!(ctx.review_score("cursor"), 0);
        // No profile, no opinion.
        assert_eq!(Context::default().review_score("codex"), 0);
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
            ..Context::default()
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
            ..Context::default()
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
            ..Context::default()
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
            ..Context::default()
        };
        assert_eq!(
            pick_with(&lanes, 3, &[], &ctx_few).unwrap().harness,
            "claude-code"
        );

        // 5 runs with exactly 40% crash and 40% zero-diff -> threshold is strictly > 40%.
        let ctx_at_line = Context {
            purpose: Some(Purpose::Code),
            scorecard: vec![scorecard_row("claude-code", "code", 5, 0.40, 0.40)],
            ..Context::default()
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
            ..Context::default()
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
            let err = crate::harness_session::brain_guard::refuse(&cfg, name)
                .unwrap_err()
                .to_string();
            assert!(err.contains("GitHub Copilot"), "{name}: {err}");
        }
        assert!(crate::harness_session::brain_guard::refuse(&cfg, "codex").is_ok());
        assert!(
            crate::harness_session::brain_guard::refuse(&brain_cfg("router"), "copilot-lean")
                .is_ok()
        );
        let mut open = cfg;
        open.agent_host.spawn_limits.brain_meter_cap = false;
        assert!(crate::harness_session::brain_guard::refuse(&open, "copilot-lean").is_ok());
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
        assert!(crate::harness_session::brain_guard::refuse(&cfg("go"), "opencode").is_err());
        assert!(crate::harness_session::brain_guard::refuse(&cfg("copilot"), "opencode").is_ok());
        assert!(
            crate::harness_session::brain_guard::refuse(&cfg("copilot"), "github-copilot").is_err()
        );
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

    fn live_reading(db: &Database, host: &str, lane: &str, used: f64) {
        use hq_core::quota::{Confidence, LaneQuota, QuotaSource, QuotaWindow, WindowKind};
        let q = LaneQuota {
            lane: lane.into(),
            account: None,
            windows: vec![QuotaWindow {
                pool: None,
                label: "5 hours".into(),
                kind: WindowKind::FiveHour,
                used_percent: Some(used),
                remaining: None,
                resets_at: Some(chrono::Utc::now() + chrono::Duration::hours(3)),
            }],
            source: QuotaSource::Api,
            observed_at: chrono::Utc::now(),
            confidence: Confidence::Live,
            reason: None,
        };
        db.with_conn(|c| hq_db::lane_quota_samples::insert(c, host, &q))
            .unwrap();
    }

    /// A week at `used`% with a day left: on course for about ten points more.
    fn weekly_reading(db: &Database, host: &str, lane: &str, used: f64) {
        use hq_core::quota::{Confidence, LaneQuota, QuotaSource, QuotaWindow, WindowKind};
        let q = LaneQuota {
            lane: lane.into(),
            account: None,
            windows: vec![QuotaWindow {
                pool: None,
                label: "week".into(),
                kind: WindowKind::Weekly,
                used_percent: Some(used),
                remaining: None,
                resets_at: Some(chrono::Utc::now() + chrono::Duration::days(1)),
            }],
            source: QuotaSource::Api,
            observed_at: chrono::Utc::now(),
            confidence: Confidence::Live,
            reason: None,
        };
        db.with_conn(|c| hq_db::lane_quota_samples::insert(c, host, &q))
            .unwrap();
    }

    /// A charter keeps the owner's reserve of a weekly window: a lane that is fine for any other
    /// start is pressed for the charter's, so the charter's work goes to a lane with room first.
    #[test]
    fn a_charter_holds_back_the_reserve_of_a_weekly_window() {
        use crate::harness_session::charter_pacing::Paced;
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.code = vec!["claude-code".into(), "codex".into()];
        let h = host();
        weekly_reading(&db, h.name(), "claude", 60.0);
        weekly_reading(&db, h.name(), "codex", 20.0);
        let pressed = |ctx: &Context| {
            lanes_for_with(&db, &cfg, &h, Purpose::Code, None, ctx)
                .into_iter()
                .map(|l| (l.name, l.pressure.is_some()))
                .collect::<Vec<_>>()
        };
        let plain = Context::default();
        assert_eq!(
            pressed(&plain),
            vec![("claude-code".into(), false), ("codex".into(), false)]
        );
        let mut paced = Context::default();
        paced.work.pacing = Some(Paced {
            reserve_percent: 15,
            to_block: false,
            metered_stop: false,
        });
        assert_eq!(
            pressed(&paced),
            vec![("claude-code".into(), true), ("codex".into(), false)]
        );
        // The pressed lane is not closed: with the other lane gone it still takes the work.
        let only = lanes_for_with(
            &db,
            &cfg,
            &h,
            Purpose::Code,
            Some(&["claude-code".into()]),
            &paced,
        );
        assert!(pick_with(&only, 0, &[], &paced).is_some());
    }

    /// The charter's paid-by-the-call line: once passed, a metered lane takes none of its work, and
    /// the plan lanes take it all. Before that, or under no charter, it is only ever behind them.
    #[test]
    fn a_charter_past_its_paid_line_takes_no_more_work_on_a_metered_lane() {
        use crate::harness_session::charter_pacing::Paced;
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.code = vec!["gateway".into(), "codex".into()];
        cfg.agent_host.harness_profiles.insert(
            "gateway".into(),
            hq_core::config::HarnessProfileConfig {
                base: "claude-code".into(),
                metered: Some(true),
                ..Default::default()
            },
        );
        let h = host();
        let usable = |ctx: &Context| {
            lanes_for_with(&db, &cfg, &h, Purpose::Code, None, ctx)
                .into_iter()
                .map(|l| (l.name, l.unusable.is_none()))
                .collect::<Vec<_>>()
        };
        let paced = |metered_stop| {
            let mut ctx = Context::default();
            ctx.work.pacing = Some(Paced {
                reserve_percent: 15,
                to_block: false,
                metered_stop,
            });
            ctx
        };
        assert_eq!(
            usable(&paced(false)),
            vec![("gateway".into(), true), ("codex".into(), true)]
        );
        assert_eq!(
            usable(&paced(true)),
            vec![("gateway".into(), false), ("codex".into(), true)]
        );
        assert_eq!(
            usable(&Context::default()),
            vec![("gateway".into(), true), ("codex".into(), true)],
            "no charter, no line"
        );
    }

    #[test]
    fn stored_readings_put_the_agent_with_more_left_first_and_show_what_is_left() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.code = vec!["claude-code".into(), "codex".into()];
        let h = host();
        live_reading(&db, h.name(), "claude", 70.0);
        live_reading(&db, h.name(), "codex", 25.0);
        let lanes = lanes_for(&db, &cfg, &h, Purpose::Code, None);
        let left = |n: &str| lanes.iter().find(|l| l.name == n).unwrap().remaining_pct;
        assert_eq!((left("claude-code"), left("codex")), (Some(30), Some(75)));
        let c = resolve_auto(&db, &cfg, &h, None, &[], None).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
        // Close in allowance (same band): the owner's order is back.
        let close = Arc::new(Database::open_memory().unwrap());
        live_reading(&close, h.name(), "claude", 70.0);
        live_reading(&close, h.name(), "codex", 68.0);
        let c = resolve_auto(&close, &cfg, &h, None, &[], None).unwrap();
        assert_eq!(c.harness, "claude-code", "{c:?}");
        // The sampler off: nothing is known, the owner's order stands.
        cfg.quota.enabled = false;
        live_reading(&db, h.name(), "claude", 99.0);
        assert_eq!(
            resolve_auto(&db, &cfg, &h, None, &[], None)
                .unwrap()
                .harness,
            "claude-code"
        );
    }

    #[test]
    fn a_lane_whose_builds_fared_better_goes_first_inside_a_band_for_code_only() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.code = vec!["claude-code".into(), "codex".into()];
        cfg.agent_host.routing.review = vec!["claude-code".into(), "codex".into()];
        let h = host();
        live_reading(&db, h.name(), "claude", 52.0);
        live_reading(&db, h.name(), "codex", 55.0);
        let ctx = Context {
            purpose: Some(Purpose::Code),
            builder_scores: [("codex".to_string(), 12), ("claude-code".to_string(), -4)].into(),
            ..Context::default()
        };
        let c = resolve_auto_with(&db, &cfg, &h, Some(Purpose::Code), &[], None, &ctx).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
        assert!(c.reason.contains("better record"), "{}", c.reason);
        // Allowance still comes first: a band more left beats a better record.
        let fresh = Arc::new(Database::open_memory().unwrap());
        live_reading(&fresh, h.name(), "claude", 10.0);
        live_reading(&fresh, h.name(), "codex", 55.0);
        let c = resolve_auto_with(&fresh, &cfg, &h, Some(Purpose::Code), &[], None, &ctx).unwrap();
        assert_eq!(c.harness, "claude-code");
        // A review does not read builder scores.
        let review = Context {
            purpose: Some(Purpose::Review),
            ..ctx
        };
        let c =
            resolve_auto_with(&db, &cfg, &h, Some(Purpose::Review), &[], None, &review).unwrap();
        assert_eq!(c.harness, "claude-code", "{c:?}");
    }

    fn seat(base: &str, key: &str, dir: &str) -> hq_core::config::HarnessProfileConfig {
        hq_core::config::HarnessProfileConfig {
            base: base.into(),
            env: [(key.to_string(), dir.to_string())].into(),
            ..Default::default()
        }
    }

    #[test]
    fn only_a_start_with_no_usable_lane_is_worth_waiting_for() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.code = vec!["codex".into()];
        let h = host();
        live_reading(&db, h.name(), "codex", 99.5);
        let busy = resolve_auto(&db, &cfg, &h, None, &[], None).unwrap_err();
        assert!(is_lane_wait(&busy.to_string()), "{busy}");
        cfg.agent_host.routing.code = vec!["claude-code".into()];
        let none = resolve_auto(&db, &cfg, &h, None, &[], Some(&[])).unwrap_err();
        assert!(!is_lane_wait(&none.to_string()), "{none}");
        assert!(!is_lane_wait("no host"));
    }

    #[test]
    fn a_second_codex_subscription_is_used_with_no_routing_list_to_edit() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.code = vec!["codex".into(), "pi".into()];
        cfg.agent_host
            .harness_profiles
            .insert("codex-2".into(), seat("codex", "CODEX_HOME", "/h/.codex-2"));
        // A profile on the same login as codex is not a seat and is never added by itself.
        cfg.agent_host.harness_profiles.insert(
            "codex-lean".into(),
            hq_core::config::HarnessProfileConfig {
                base: "codex".into(),
                model: Some("small".into()),
                ..Default::default()
            },
        );
        let h = host();
        let names = |cfg: &HqConfig| -> Vec<String> {
            lanes_for(&db, cfg, &h, Purpose::Code, None)
                .into_iter()
                .map(|l| l.name)
                .collect()
        };
        assert_eq!(names(&cfg), ["codex", "codex-2", "pi"]);
        // Codex spent: the seat takes the work, not pi.
        live_reading(&db, h.name(), "codex", 99.5);
        live_reading(&db, h.name(), "codex-2", 10.0);
        let c = resolve_auto(&db, &cfg, &h, None, &[], None).unwrap();
        assert_eq!(c.harness, "codex-2", "{c:?}");
        // The owner can keep a seat for starts that name it.
        cfg.agent_host
            .harness_profiles
            .get_mut("codex-2")
            .unwrap()
            .auto_route = Some(false);
        assert_eq!(names(&cfg), ["codex", "pi"]);
        // A delegation limited to its own agent keeps to it.
        cfg.agent_host
            .harness_profiles
            .get_mut("codex-2")
            .unwrap()
            .auto_route = None;
        let only = ["codex".to_string()];
        let limited = lanes_for(&db, &cfg, &h, Purpose::Code, Some(&only));
        assert_eq!(limited.len(), 1);
    }

    #[test]
    fn a_seat_the_owner_listed_keeps_the_place_the_owner_gave_it() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.code = vec!["claude-code".into(), "codex-2".into(), "codex".into()];
        cfg.agent_host.harness_profiles.insert(
            "claude-work".into(),
            seat("claude-code", "CLAUDE_CONFIG_DIR", "/h/.claude-work"),
        );
        cfg.agent_host
            .harness_profiles
            .insert("codex-2".into(), seat("codex", "CODEX_HOME", "/h/.codex-2"));
        let names = |cfg: &HqConfig| -> Vec<String> {
            lanes_for(&db, cfg, &host(), Purpose::Code, None)
                .into_iter()
                .map(|l| l.name)
                .collect()
        };
        // A Claude profile may be an account set up only to be named: not picked for the owner.
        assert_eq!(names(&cfg), ["claude-code", "codex-2", "codex"]);
        cfg.agent_host
            .harness_profiles
            .get_mut("claude-work")
            .unwrap()
            .auto_route = Some(true);
        assert_eq!(
            names(&cfg),
            ["claude-code", "claude-work", "codex-2", "codex"]
        );
    }

    #[test]
    fn a_review_prefers_the_lane_the_owner_listed_for_the_stack_and_the_one_with_a_good_record() {
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.review = vec!["claude-code".into(), "codex".into()];
        let h = host();
        let profile = crate::harness_session::review_profile::from_numstat("80\t5\tsrc/lib.rs\n");
        let ctx = || Context::load(&db, Purpose::Review).for_review_of(profile.clone());
        let pick = |cfg: &HqConfig| {
            resolve_auto_with(&db, cfg, &h, Some(Purpose::Review), &[], None, &ctx()).unwrap()
        };
        // No allowance readings, no strengths, no record: the owner's order.
        assert_eq!(pick(&cfg).harness, "claude-code");
        // The owner says codex is good at rust.
        cfg.agent_host.harness_profiles.insert(
            "codex".into(),
            hq_core::config::HarnessProfileConfig {
                base: "codex".into(),
                strengths: vec!["rust".into()],
                ..Default::default()
            },
        );
        assert_eq!(pick(&cfg).harness, "codex");
        // Allowance still comes first: claude has a band more left.
        live_reading(&db, h.name(), "claude", 10.0);
        live_reading(&db, h.name(), "codex", 60.0);
        assert_eq!(pick(&cfg).harness, "claude-code");
    }

    #[test]
    fn a_learned_record_from_settled_reviews_moves_the_pick() {
        use hq_db::review_outcomes as ro;
        let db = Arc::new(Database::open_memory().unwrap());
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.review = vec!["claude-code".into(), "codex".into()];
        let h = host();
        let now = chrono::Utc::now().timestamp();
        db.with_conn(|c| {
            for n in 0..4 {
                let (rev, bld) = (format!("rev-{n}"), format!("bld-{n}"));
                ro::open(
                    c,
                    &ro::NewRun {
                        reviewer_session: &rev,
                        builder_session: &bld,
                        task_key: None,
                        harness: "claude-code",
                        stack_tags: &["rust".to_string()],
                        now,
                    },
                )?;
                ro::note_verdict(c, &rev, true)?;
                ro::note_pr(c, &bld, "example/app", n + 1)?;
                c.execute(
                    "INSERT INTO pr_watches (id, prs, created_at, expires_at, next_check_at, status)
                     VALUES (?1, ?2, ?3, ?3, ?3, 'green')",
                    rusqlite::params![
                        format!("w{n}"),
                        format!(r#"[{{"repo":"example/app","number":{},"state":"failed"}}]"#, n + 1),
                        now
                    ],
                )?;
            }
            Ok(())
        })
        .unwrap();
        let profile = crate::harness_session::review_profile::from_numstat("80\t5\tsrc/lib.rs\n");
        let ctx = Context::load(&db, Purpose::Review).for_review_of(profile.clone());
        assert!(ctx.review_score("claude-code") < 0, "{ctx:?}");
        let c = resolve_auto_with(&db, &cfg, &h, Some(Purpose::Review), &[], None, &ctx).unwrap();
        assert_eq!(c.harness, "codex", "{c:?}");
        // The same lane on a stack it has no record for is untouched.
        let other = Context::load(&db, Purpose::Review).for_review_of(
            crate::harness_session::review_profile::from_numstat("8\t1\tapp.py\n"),
        );
        let c = resolve_auto_with(&db, &cfg, &h, Some(Purpose::Review), &[], None, &other).unwrap();
        assert_eq!(c.harness, "claude-code", "{c:?}");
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
