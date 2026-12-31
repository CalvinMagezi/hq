//! Which computer a helper starts on (M3 of the walk-away brief).
//!
//! A start that names no `host` used to go to `agent_host.default_host`, whatever that machine
//! was doing. With the machine registry (`machines`) HQ knows each computer's last typed facts, so
//! the choice is scored here, in two steps:
//!
//! 1. **Hard filters.** A computer that cannot take the work is passed over, with the reason: it
//!    is not set up as a helper host, it did not answer its last look, no usable agent is on it,
//!    it cannot seal a helper off, it does not hold the folder, its disk is under the need, its
//!    memory is under critical pressure, or its battery is low and off a charger.
//! 2. **A soft score** over what is left: the owner's own pick (preferred for the repository,
//!    priority, the default computer), then headroom (disk, memory, load), power, a metered link,
//!    heat and how many helpers already run there.
//!
//! A start that fits nowhere returns [`Verdict::Wait`], whose words carry [`WAIT_WORDS`] so the
//! pipeline's refill queue retries it (`choose::is_lane_wait`): never stuck, never lost.
//!
//! Facts older than [`STALE_SECS`] or never taken filter nothing and score nothing: unknown is not
//! a reason. This file is the pure part (no database, no host); `placement_apply.rs` reads the
//! machines and hands them here. Nothing in it leaves the device.

use hq_core::machine_facts::{HOT_CELSIUS, MachineFacts, NetworkKind};

use super::weight::Weight;

/// Words a start that fits nowhere carries, so a caller that queues starts can tell "wait" from
/// "no" (`choose::is_lane_wait` matches them).
pub const WAIT_WORDS: &str = "no computer can take";

/// Facts older than this say nothing about the machine now (the same line `machines` uses).
pub const STALE_SECS: i64 = crate::machines::STALE_SECS;

/// What the start asks of a machine.
#[derive(Debug, Clone, PartialEq)]
pub struct Need {
    /// Free disk a computer must have, in GB (`agent_host.placement.min_free_gib`, doubled for
    /// heavy work by [`Need::new`]).
    pub min_free_gib: f64,
    pub weight: Weight,
    /// The start names a folder, so only a computer that holds it is taken. The default one is
    /// taken too when it cannot be asked, or when none holds the folder: it then falls back to a
    /// folder of its own.
    pub folder: bool,
    /// The helper starts sealed off, so a computer with no sandbox program cannot take it.
    pub sealed: bool,
    /// Programs the work has to run (`needs` on the start), such as `cargo`.
    pub programs: Vec<String>,
}

impl Need {
    pub fn new(base_gib: f64, weight: Weight, folder: bool) -> Self {
        let factor = if weight == Weight::Heavy { 2.0 } else { 1.0 };
        Self {
            min_free_gib: base_gib * factor,
            weight,
            folder,
            sealed: false,
            programs: Vec::new(),
        }
    }
}

/// Which of `programs` a computer is known to lack. Empty when it never said what it has, since
/// unknown is not a reason to pass it over.
pub fn lacking<'a>(facts: Option<&MachineFacts>, programs: &'a [String]) -> Vec<&'a str> {
    let Some(f) = facts.filter(|f| !f.installed.is_empty()) else {
        return Vec::new();
    };
    programs
        .iter()
        .filter(|p| !f.installed.iter().any(|have| have == *p))
        .map(String::as_str)
        .collect()
}

/// Whether the machine answered its last look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// Never looked at: unknown, still usable.
    Never,
    Answered,
    /// The last look got no answer.
    Silent,
}

/// Whether a computer can work in the start's folder (`placement_folder`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    Yes,
    No,
    /// Its copy lacks the commit the work starts from, or cannot be compared.
    Behind,
    /// It has a copy, but a start in the folder itself may need files only the first one has.
    NeedsWorktree,
    /// The caller may not start there without asking the owner.
    NotAllowed,
    /// The computer could not be asked.
    Unknown,
}

impl Holds {
    fn why_not(self) -> &'static str {
        match self {
            Holds::Yes => "",
            Holds::No => "that folder is not on it",
            Holds::Behind => "its copy of that folder is behind or differs",
            Holds::NeedsWorktree => "moving a folder's work there needs a worktree",
            Holds::NotAllowed => {
                "that folder is not allowed there yet, name that computer as host to ask the owner"
            }
            Holds::Unknown => "not known to hold that folder",
        }
    }
}

/// Whether the agent the start needs is usable there.
#[derive(Debug, Clone, PartialEq)]
pub enum LaneFit {
    Usable,
    Unusable(String),
}

/// One computer, with everything the score reads.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub name: String,
    pub is_default: bool,
    /// The owner named this computer for the repository (`agent_host.placement.repo_hosts`).
    pub preferred: bool,
    pub seen: Seen,
    /// The owner's roles for it; empty when none are set, which keeps it eligible.
    pub roles: Vec<String>,
    /// Lower is chosen first (`machines.priority`, default 100).
    pub priority: i64,
    pub facts: Option<MachineFacts>,
    /// How old `facts` are.
    pub facts_age_secs: Option<i64>,
    /// Helpers HQ has running there now.
    pub live_helpers: i64,
    pub lane: LaneFit,
    pub holds: Holds,
}

impl Candidate {
    /// The facts, only while they are recent enough to mean anything.
    fn fresh(&self) -> Option<&MachineFacts> {
        self.facts
            .as_ref()
            .filter(|_| self.facts_age_secs.is_some_and(|age| age <= STALE_SECS))
    }
}

/// What the placement decided.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Placed(Placed),
    /// Nothing fits now; each computer with what was wrong.
    Wait(Vec<(String, String)>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub host: String,
    pub score: i32,
    /// One plain sentence on why this computer.
    pub why: String,
    /// The computers passed over, with the reason each could not take the work.
    pub passed_over: Vec<(String, String)>,
}

impl Placed {
    pub fn to_json(&self) -> serde_json::Value {
        let passed: Vec<_> = self
            .passed_over
            .iter()
            .map(|(host, why)| serde_json::json!({ "host": host, "why": why }))
            .collect();
        serde_json::json!({ "host": self.host, "why": self.why, "passed_over": passed })
    }
}

/// The words a start that fits nowhere fails with.
pub fn wait_message(reasons: &[(String, String)]) -> String {
    let each: Vec<String> = reasons
        .iter()
        .map(|(host, why)| format!("{host} ({why})"))
        .collect();
    format!(
        "{WAIT_WORDS} this work right now: {}. Nothing was started; it goes ahead when one can, or name a computer with host.",
        each.join(", ")
    )
}

/// Why `c` cannot take the work at all, or `None` when it can. `held` says some computer is known
/// to hold the start's folder.
fn blocked(c: &Candidate, need: &Need, held: bool) -> Option<String> {
    if !c.roles.is_empty() && !c.roles.iter().any(|r| r == "helper_host") {
        return Some("not set up as a helper host".into());
    }
    if c.seen == Seen::Silent {
        return Some("did not answer its last look".into());
    }
    if let LaneFit::Unusable(why) = &c.lane {
        return Some(why.clone());
    }
    // What a computer has installed does not go stale the way its free disk does.
    if need.sealed && c.facts.as_ref().and_then(|f| f.sandbox) == Some(false) {
        return Some("it has no sandbox program, so a helper cannot start there".into());
    }
    let missing = lacking(c.facts.as_ref(), &need.programs);
    if !missing.is_empty() {
        return Some(format!("it has no {}", missing.join(" or ")));
    }
    // The usual computer is passed over only when it is known not to do and another does.
    let usual = c.is_default && (c.holds == Holds::Unknown || !held);
    if need.folder && !c.preferred && !usual && c.holds != Holds::Yes {
        return Some(c.holds.why_not().into());
    }
    let facts = c.fresh()?;
    if let Some(free) = facts.best_free_gib()
        && free < need.min_free_gib
    {
        return Some(format!(
            "only {free:.1} GB of disk free, the work needs {:.0}",
            need.min_free_gib
        ));
    }
    if facts
        .memory
        .as_ref()
        .and_then(|m| m.pressure.as_deref())
        .is_some_and(|p| p == "critical")
    {
        return Some("its memory is under critical pressure".into());
    }
    if let Some(p) = &facts.power
        && let (Some(pct), Some(false)) = (p.battery_percent, p.on_charger)
        && pct < hq_core::machine_facts::LOW_BATTERY_PERCENT
    {
        return Some(format!("battery at {pct}% and not on a charger"));
    }
    None
}

/// The soft score of a computer that passed the hard filters, and the reasons worth saying.
fn score(c: &Candidate, need: &Need) -> (i32, Vec<String>) {
    let mut pts = 0i32;
    let mut said: Vec<String> = Vec::new();
    if c.preferred {
        pts += 30;
        said.push("you keep this repository's work here".into());
    }
    if c.is_default {
        pts += 10;
    }
    pts += ((100 - c.priority) / 5).clamp(-20, 20) as i32;
    pts -= (c.live_helpers.clamp(0, 10) * 3) as i32;
    if c.live_helpers > 0 {
        said.push(format!(
            "{} helper{} running",
            c.live_helpers,
            if c.live_helpers == 1 { "" } else { "s" }
        ));
    }
    let Some(f) = c.fresh() else {
        return (pts, said);
    };
    if let Some(free) = f.best_free_gib() {
        let room = ((free - need.min_free_gib) / 10.0).floor().clamp(0.0, 10.0) as i32;
        pts += room;
        // Above the hard floor but short of what a computer keeps free: taken only when nothing
        // roomier fits, so a build does not fill the last gigabytes.
        if free < hq_core::machine_facts::DEFAULT_MIN_FREE_GIB {
            pts -= 20;
        }
        said.insert(0, format!("{free:.0} GB free"));
    }
    if let Some(m) = &f.memory {
        if m.pressure.as_deref() == Some("warn") {
            pts -= 10;
        }
        match m.free_percent {
            Some(p) if p < 10.0 => pts -= 15,
            Some(p) if p < 25.0 => pts -= 5,
            Some(p) if p >= 50.0 => pts += 5,
            _ => {}
        }
    }
    if let Some(load) = f.load_1m {
        let per_core = load / f.cpus.max(1) as f64;
        pts -= (per_core * 10.0).clamp(0.0, 40.0) as i32;
        if per_core >= 2.5 {
            said.push("busy right now".into());
        }
    }
    match f.power.as_ref().and_then(|p| p.on_charger) {
        Some(true) => {
            pts += 5;
            said.push("plugged in".into());
        }
        Some(false) => {
            pts -= 15;
            said.push("on battery".into());
        }
        None => {}
    }
    if let Some(n) = &f.network
        && (n.metered == Some(true) || n.kind == NetworkKind::Cellular)
    {
        pts -= 30;
        said.push("on a metered connection".into());
    }
    if let Some(t) = &f.thermal {
        if t.throttled == Some(true) {
            pts -= 25;
            said.push("slowing itself to stay cool".into());
        }
        if t.celsius.is_some_and(|c| c >= HOT_CELSIUS) {
            pts -= 40;
            said.push("running hot".into());
        }
    }
    if need.weight == Weight::Heavy {
        pts += f.cpus.min(12) as i32;
    }
    (pts, said)
}

/// Places the start: the best computer that can take it, or [`Verdict::Wait`].
pub fn place(candidates: &[Candidate], need: &Need) -> Verdict {
    let mut passed: Vec<(String, String)> = Vec::new();
    let mut fits: Vec<(i32, &Candidate, Vec<String>)> = Vec::new();
    let held = candidates.iter().any(|c| c.holds == Holds::Yes);
    for c in candidates {
        match blocked(c, need, held) {
            Some(why) => passed.push((c.name.clone(), why)),
            None => {
                let (pts, said) = score(c, need);
                fits.push((pts, c, said));
            }
        }
    }
    fits.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.priority.cmp(&b.1.priority))
            .then(b.1.is_default.cmp(&a.1.is_default))
            .then(a.1.name.cmp(&b.1.name))
    });
    let Some((pts, best, said)) = fits.into_iter().next() else {
        return Verdict::Wait(passed);
    };
    let why = if said.is_empty() {
        format!("{} is the best fit", best.name)
    } else {
        format!("{}: {}", best.name, said.join(", "))
    };
    Verdict::Placed(Placed {
        host: best.name.clone(),
        score: pts,
        why,
        passed_over: passed,
    })
}

#[cfg(test)]
#[path = "placement_tests.rs"]
mod tests;
