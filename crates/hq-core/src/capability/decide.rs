//! The dry run: for each job, which device could take it, why not the others, and what would have
//! to change. Pure and deterministic, so the same plan and clock give the same answer.
//!
//! Hard filters first (permission, locality, hardware, runtime, freshness, resources, transfer),
//! then the devices left are ranked by whether they meet the deadline, the bytes that would have
//! to move, what the work costs them in power, and what is already queued there. Bytes, disk and
//! queue time are reserved as jobs are placed, so two jobs cannot both spend the same allowance.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use super::{ADVERTISEMENT_SCHEMA, Advertisement, Declared, battery_hold};
use crate::machine_facts::KNOWN_PROGRAMS;

/// The plan file's shape.
pub const PLAN_SCHEMA: &str = "hq.placement_plan.v1";
/// The report's shape.
pub const REPORT_SCHEMA: &str = "hq.placement_decision.v1";
/// A transfer above this is bulk: it waits on a link that is not known to be free.
const BULK_BYTES: u64 = 1_000_000;
/// The longest one presence claim may run. "Beside the marker" has to be said again.
const MAX_PRESENCE_SECS: i64 = 12 * 3600;
/// Disk a job that runs a program needs left over when it does not say, the helper default.
const COMPUTE_FREE_BYTES: u64 = 5 << 30;

/// A place work must happen beside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Marker {
    pub site: String,
    pub marker: String,
}

/// Someone's word that a device is beside a marker, for a stated while. There is no location
/// tracking: without a claim a device is beside nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Presence {
    pub node_id: String,
    pub site: String,
    pub marker: String,
    pub from: i64,
    pub until: i64,
}

/// A piece of work to place.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub id: String,
    /// What it may touch. Only a device granted this scope takes it.
    #[serde(default)]
    pub scope: Option<String>,
    /// A word such as `capture` or `render`, matched against a device's `keeps_for`.
    #[serde(default)]
    pub purpose: Option<String>,
    /// Only these devices, such as the one a file is being sent to.
    #[serde(default)]
    pub only_nodes: Vec<String>,
    #[serde(default)]
    pub beside: Option<Marker>,
    /// `serial` or `android`.
    #[serde(default)]
    pub peripherals: Vec<String>,
    /// Any one of these platforms. Empty takes any.
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub programs: Vec<String>,
    /// Disk that must stay free beyond `bytes`.
    #[serde(default)]
    pub min_free_bytes: Option<u64>,
    /// What has to be moved to a device that does not already hold the inputs.
    #[serde(default)]
    pub bytes: u64,
    /// Devices that already hold the inputs.
    #[serde(default)]
    pub already_on: Vec<String>,
    /// How long it is expected to run.
    #[serde(default)]
    pub seconds: Option<u64>,
    #[serde(default)]
    pub deadline: Option<i64>,
}

/// A plan file: the jobs, what the owner says, and (to replay offline) the devices and the clock.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema: String,
    /// Unix seconds. Left out, the caller's clock.
    #[serde(default)]
    pub now: Option<i64>,
    /// Left out, the caller's own devices.
    #[serde(default)]
    pub devices: Option<Vec<Advertisement>>,
    #[serde(default)]
    pub declared: BTreeMap<String, Declared>,
    #[serde(default)]
    pub presence: Vec<Presence>,
    /// Disk a job that runs a program needs left over when it does not say. Left out, 5 GiB.
    #[serde(default)]
    pub compute_free_bytes: Option<u64>,
    pub jobs: Vec<Job>,
}

impl Plan {
    pub fn parse(text: &str) -> Result<Plan> {
        let plan: Plan = serde_json::from_str(text)?;
        if plan.schema != PLAN_SCHEMA {
            bail!(
                "this plan is '{}', and HQ reads '{PLAN_SCHEMA}'",
                plan.schema
            );
        }
        let mut seen = BTreeSet::new();
        if let Some(job) = plan.jobs.iter().find(|j| !seen.insert(j.id.as_str())) {
            bail!("two jobs are called '{}'", job.id);
        }
        let mut nodes = BTreeSet::new();
        for ad in plan.devices.iter().flatten() {
            if ad.schema != ADVERTISEMENT_SCHEMA {
                bail!(
                    "device '{}' advertises '{}', and HQ reads '{ADVERTISEMENT_SCHEMA}'",
                    ad.node_id,
                    ad.schema
                );
            }
            if !nodes.insert(ad.node_id.as_str()) {
                bail!("two devices are called '{}'", ad.node_id);
            }
        }
        Ok(plan)
    }
}

/// One thing in the way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocker {
    pub reason: String,
    /// What would clear it. `None` when waiting will not: the device is the wrong one.
    pub unblocks_when: Option<String>,
    /// How much clearing it asks of someone, for choosing the nearest next step.
    #[serde(skip)]
    effort: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Excluded {
    pub node_id: String,
    pub blockers: Vec<Blocker>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Placed,
    Deferred,
}

/// What the dry run says about one job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub job: String,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    pub why: String,
    pub bytes_to_move: u64,
    /// Absent without a deadline. Time to move the bytes is not counted: no link speed is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meets_deadline: Option<bool>,
    /// For a deferred job, the nearest change that would let it run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    pub excluded: Vec<Excluded>,
}

/// What the placed jobs take from one device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeTotals {
    pub node_id: String,
    pub reserved_bytes: u64,
    /// Left of today's allowance after them, where one applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_today_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub schema: String,
    pub now: i64,
    /// In the order the jobs were considered: earliest deadline first, then as written.
    pub decisions: Vec<Decision>,
    pub nodes: Vec<NodeTotals>,
}

#[derive(Default)]
struct Reserved {
    bytes: u64,
    disk: u64,
    seconds: u64,
    jobs: u32,
}

/// A byte count the way a data bundle is sold: decimal units.
fn size(bytes: u64) -> String {
    let b = bytes as f64;
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", b / 1e9)
    } else if bytes >= 1_000_000 {
        format!("{:.1} MB", b / 1e6)
    } else {
        format!("{:.0} KB", b / 1e3)
    }
}

/// The daily allowance that applies to a device, as `(cap, spent)`. `None` when none does: no cap
/// was set, or the link is known to be free. `spent` is `None` when nobody can say.
fn allowance(ad: &Advertisement, owner: &Declared) -> Option<(u64, Option<u64>)> {
    if owner.metered.or(ad.metered) == Some(false) {
        return None;
    }
    let cap = owner.daily_cap_bytes?;
    // HQ's own count. Off mobile data it cannot tell which Wi-Fi was the metered one, so it takes
    // both, which can only make HQ wait longer.
    let counted = ad.hq_mobile_bytes_today.map(|mobile| {
        if ad.link.as_deref() == Some("cellular") {
            mobile
        } else {
            mobile.saturating_add(ad.hq_wifi_bytes_today.unwrap_or(0))
        }
    });
    Some((cap, owner.used_today_bytes.max(counted)))
}

/// Clears on its own.
const BY_ITSELF: u8 = 1;
/// Someone looks, confirms or plugs in a charger.
const SMALL_STEP: u8 = 2;
/// Someone changes the device: attaches hardware, installs a program, frees disk.
const CHANGE: u8 = 4;

fn waits(effort: u8, reason: impl Into<String>, until: impl Into<String>) -> Blocker {
    Blocker {
        reason: reason.into(),
        unblocks_when: Some(until.into()),
        effort,
    }
}

fn never(reason: impl Into<String>) -> Blocker {
    Blocker {
        reason: reason.into(),
        unblocks_when: None,
        effort: 0,
    }
}

struct Ask<'a> {
    job: &'a Job,
    presence: &'a [Presence],
    compute_free: u64,
    now: i64,
}

impl Ask<'_> {
    fn to_move(&self, node_id: &str) -> u64 {
        if self.job.already_on.iter().any(|n| n == node_id) {
            0
        } else {
            self.job.bytes
        }
    }

    /// Everything that stops `ad` taking the job.
    fn blockers(&self, ad: &Advertisement, owner: &Declared, held: &Reserved) -> Vec<Blocker> {
        let job = self.job;
        let id = ad.node_id.as_str();
        let mut out = Vec::new();

        // Permission.
        if !job.only_nodes.is_empty() && !job.only_nodes.iter().any(|n| n == id) {
            out.push(never("the job names other devices"));
        }
        if let Some(scope) = &job.scope
            && !owner.scopes.contains(scope)
        {
            out.push(never(format!("it is not allowed to work on {scope}")));
        }
        if !owner.keeps_for.is_empty()
            && !job
                .purpose
                .as_ref()
                .is_some_and(|p| owner.keeps_for.contains(p))
        {
            out.push(never(format!(
                "you keep it for {}",
                owner.keeps_for.join(", ")
            )));
        }
        if !job.programs.is_empty()
            && !ad.roles.is_empty()
            && !ad.roles.iter().any(|r| r == "helper_host")
        {
            out.push(never("it is not set up as a helper host"));
        }

        // Locality.
        if let Some(at) = &job.beside {
            let here = self.presence.iter().any(|p| {
                p.node_id == id
                    && p.site == at.site
                    && p.marker == at.marker
                    && p.from <= self.now
                    && self.now < p.until
                    && p.until.saturating_sub(p.from) <= MAX_PRESENCE_SECS
            });
            if !here {
                out.push(waits(
                    SMALL_STEP,
                    format!("nothing says it is beside {} at {} now", at.marker, at.site),
                    format!("someone confirms it is beside {}", at.marker),
                ));
            }
        }

        // Required hardware.
        for need in &job.peripherals {
            match &ad.peripherals {
                Some(has) if has.contains(need) => {}
                Some(_) => out.push(waits(
                    CHANGE,
                    format!("no {need} device is attached"),
                    format!("a {need} device is plugged into it"),
                )),
                None => out.push(waits(
                    CHANGE,
                    "it does not say what is attached",
                    "its build reports attached devices",
                )),
            }
        }

        // Runtime.
        if !job.platforms.is_empty() {
            match &ad.platform {
                Some(p) if job.platforms.contains(p) => {}
                Some(p) => out.push(never(format!(
                    "it runs {p}, the job needs {}",
                    job.platforms.join(" or ")
                ))),
                None => out.push(waits(
                    SMALL_STEP,
                    "it has not said what it runs",
                    "it reports in",
                )),
            }
        }
        for program in &job.programs {
            if !KNOWN_PROGRAMS.contains(&program.as_str()) {
                out.push(never(format!(
                    "HQ does not look for '{program}' on devices"
                )));
                continue;
            }
            match &ad.software {
                Some(has) if has.contains(program) => {}
                Some(_) => out.push(waits(
                    CHANGE,
                    format!("it has no {program}"),
                    format!("{program} is installed on it"),
                )),
                None => out.push(waits(
                    CHANGE,
                    "it does not say what programs it has",
                    "it reports its programs",
                )),
            }
        }

        // Freshness. Readings from after `now` are a wrong clock, not news.
        if ad.answered == Some(false) {
            out.push(waits(
                SMALL_STEP,
                "it did not answer its last look",
                "it answers a look",
            ));
        }
        match (ad.advertised_at, ad.expires_at) {
            (Some(at), Some(until)) if self.now >= until => out.push(waits(
                SMALL_STEP,
                format!(
                    "its readings are {} minutes old",
                    self.now.saturating_sub(at) / 60
                ),
                "it is asked again (hq machines look)",
            )),
            (Some(at), Some(_)) if at > self.now.saturating_add(300) => out.push(waits(
                SMALL_STEP,
                "its readings are dated in the future, so a clock is wrong",
                "the clocks agree and it is asked again",
            )),
            (Some(_), Some(_)) => {}
            _ => out.push(waits(SMALL_STEP, "it has never reported", "it reports in")),
        }

        // Resource limits.
        if let Some(why) = battery_hold(ad) {
            out.push(waits(SMALL_STEP, why, "it is charging and cool"));
        }
        if ad.memory_critical == Some(true) {
            out.push(waits(
                BY_ITSELF,
                "its memory is under critical pressure",
                "its memory frees up",
            ));
        }
        if !job.programs.is_empty() && ad.hot == Some(true) {
            out.push(waits(BY_ITSELF, "it is running hot", "it cools down"));
        }
        let keep = job.min_free_bytes.unwrap_or(if job.programs.is_empty() {
            0
        } else {
            self.compute_free
        });
        let to_move = self.to_move(id);
        let need = keep.saturating_add(to_move);
        if need > 0 {
            match ad.free_bytes {
                Some(free) if free.saturating_sub(held.disk) >= need => {}
                Some(free) => out.push(waits(
                    CHANGE,
                    format!(
                        "it has {} of disk free, the job needs {}",
                        size(free.saturating_sub(held.disk)),
                        size(need)
                    ),
                    "disk is freed on it",
                )),
                None => out.push(waits(
                    CHANGE,
                    "it does not say how much disk is free",
                    "it reports its disk",
                )),
            }
        }

        // Transfer.
        if to_move > 0 {
            let bulk = to_move > BULK_BYTES;
            let metered = owner.metered.or(ad.metered);
            match allowance(ad, owner) {
                Some((cap, Some(spent))) => {
                    let left = cap.saturating_sub(spent).saturating_sub(held.bytes);
                    if to_move > left {
                        let mut why = format!(
                            "{} is left of today's {}, the job moves {}",
                            size(left),
                            size(cap),
                            size(to_move)
                        );
                        if held.bytes > 0 {
                            why = format!("{why} ({} is held by other jobs)", size(held.bytes));
                        }
                        out.push(waits(
                            BY_ITSELF,
                            why,
                            "the daily allowance resets, or it is on a free link",
                        ));
                    }
                }
                Some((_, None)) if bulk => out.push(waits(
                    BY_ITSELF,
                    "how much of today's allowance is spent is not known",
                    "it counts today's use, or it is on a free link",
                )),
                None if bulk && metered == Some(true) => out.push(waits(
                    SMALL_STEP,
                    format!("{} is too much for a metered link", size(to_move)),
                    "it is on a free link",
                )),
                None if bulk && metered.is_none() => out.push(waits(
                    SMALL_STEP,
                    format!(
                        "nobody knows whether its link is metered, and {} is bulk",
                        size(to_move)
                    ),
                    "you say the link is free, or it moves to one known to be",
                )),
                _ => {}
            }
        }
        out
    }
}

/// What running there costs in power: nothing much on the mains, most on a battery.
fn power_cost(ad: &Advertisement) -> u8 {
    match (ad.on_charger, ad.battery_percent) {
        (Some(true), None) => 0,
        (Some(true), Some(_)) => 1,
        (None, _) => 2,
        (Some(false), _) => 3,
    }
}

/// The nearest way to unblock a job: the device asking the least of someone, among those that
/// waiting or a change can clear at all.
fn next_step(excluded: &[Excluded]) -> String {
    let nearest = excluded
        .iter()
        .filter(|e| e.blockers.iter().all(|b| b.unblocks_when.is_some()))
        .min_by_key(|e| {
            let effort: u32 = e.blockers.iter().map(|b| u32::from(b.effort)).sum();
            (effort, e.node_id.as_str())
        });
    let Some(e) = nearest else {
        return "no device here can take this job as written".into();
    };
    let mut steps: Vec<&str> = e
        .blockers
        .iter()
        .filter_map(|b| b.unblocks_when.as_deref())
        .collect();
    steps.dedup();
    format!("{}: {}", e.node_id, steps.join(", and "))
}

/// Places every job of `plan` on `devices` at `now`, reserving as it goes.
pub fn decide(plan: &Plan, devices: &[Advertisement], now: i64) -> Report {
    let nobody = Declared::default();
    let owner = |id: &str| plan.declared.get(id).unwrap_or(&nobody);
    let mut held: BTreeMap<&str, Reserved> = BTreeMap::new();
    let mut order: Vec<&Job> = plan.jobs.iter().collect();
    order.sort_by_key(|j| j.deadline.unwrap_or(i64::MAX));
    let mut decisions = Vec::new();
    for job in order {
        let ask = Ask {
            job,
            presence: &plan.presence,
            compute_free: plan.compute_free_bytes.unwrap_or(COMPUTE_FREE_BYTES),
            now,
        };
        let mut excluded = Vec::new();
        let mut fits = Vec::new();
        for ad in devices {
            let none = Reserved::default();
            let so_far = held.get(ad.node_id.as_str()).unwrap_or(&none);
            let blockers = ask.blockers(ad, owner(&ad.node_id), so_far);
            if !blockers.is_empty() {
                excluded.push(Excluded {
                    node_id: ad.node_id.clone(),
                    blockers,
                });
                continue;
            }
            let done_at = i64::try_from(so_far.seconds.saturating_add(job.seconds.unwrap_or(0)))
                .map_or(i64::MAX, |s| now.saturating_add(s));
            let late = job.deadline.is_some_and(|d| done_at > d);
            fits.push((
                (
                    late,
                    ask.to_move(&ad.node_id),
                    power_cost(ad),
                    so_far.seconds,
                    ad.running.saturating_add(so_far.jobs),
                ),
                ad,
            ));
        }
        excluded.sort_by(|a, b| a.node_id.cmp(&b.node_id));
        fits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.node_id.cmp(&b.1.node_id)));
        let Some(&((late, to_move, _, queued, running), ad)) = fits.first() else {
            decisions.push(Decision {
                job: job.id.clone(),
                status: Status::Deferred,
                node_id: None,
                why: "no device can take it now".into(),
                bytes_to_move: 0,
                meets_deadline: job.deadline.map(|_| false),
                next: Some(next_step(&excluded)),
                excluded,
            });
            continue;
        };
        let mut said = vec![if to_move == 0 {
            "nothing to move".to_string()
        } else {
            format!("{} to move", size(to_move))
        }];
        match (ad.on_charger, ad.battery_percent) {
            (Some(true), None) => said.push("on mains power".into()),
            (Some(true), Some(_)) => said.push("charging".into()),
            (Some(false), _) => said.push("on battery".into()),
            (None, _) => {}
        }
        if queued > 0 {
            said.push(format!("{queued} s queued first"));
        } else if running > 0 {
            said.push(format!("{running} already there"));
        }
        if late {
            said.push("too late for the deadline".into());
        }
        let keep = held.entry(ad.node_id.as_str()).or_default();
        keep.bytes = keep.bytes.saturating_add(to_move);
        keep.disk = keep.disk.saturating_add(to_move);
        keep.seconds = keep.seconds.saturating_add(job.seconds.unwrap_or(0));
        keep.jobs = keep.jobs.saturating_add(1);
        decisions.push(Decision {
            job: job.id.clone(),
            status: Status::Placed,
            node_id: Some(ad.node_id.clone()),
            why: said.join(", "),
            bytes_to_move: to_move,
            meets_deadline: job.deadline.map(|_| !late),
            next: None,
            excluded,
        });
    }
    let nodes = devices
        .iter()
        .filter_map(|ad| {
            let reserved = held.get(ad.node_id.as_str()).map_or(0, |r| r.bytes);
            let remaining = match allowance(ad, owner(&ad.node_id)) {
                Some((cap, Some(spent))) => {
                    Some(cap.saturating_sub(spent).saturating_sub(reserved))
                }
                _ => None,
            };
            (reserved > 0 || remaining.is_some()).then(|| NodeTotals {
                node_id: ad.node_id.clone(),
                reserved_bytes: reserved,
                remaining_today_bytes: remaining,
            })
        })
        .collect();
    Report {
        schema: REPORT_SCHEMA.into(),
        now,
        decisions,
        nodes,
    }
}
