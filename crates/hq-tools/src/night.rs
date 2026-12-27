//! `night_ready`: can HQ be left running tonight? One read from what the device already knows, with
//! no model call and no call to a computer: the hub's power, each computer's last look (answering,
//! build), the keep-awake setting it can see, the repositories HQ may publish to, the job card and
//! its end, and the helper allowance. The evening brief carries the same read as one row.
//!
//! The rules and the words are pure and live in `hq_core::night`; this module only gathers facts.
//! A fact it cannot read is left unknown, never guessed: the computer's own keep-awake setting is
//! not visible from the hub, so it reads as "cannot see" unless it is this machine's own host.

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hq_core::config::{HqConfig, KeepAwake, is_own_host};
use hq_core::night::{self, CardFact, HostFact, HubFact, NightFacts, Power, Readiness};
use hq_db::Database;
use hq_db::host_builds::HostBuild;
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};

use crate::briefs;
use crate::host_builds::{Build, behind};

/// A look older than this is no look: the same bound the host line uses.
const FRESH_SECS: i64 = 60 * 60;
/// A computer that has not answered for this long is not one the owner still uses.
const FORGET_OFFLINE_SECS: i64 = 7 * 24 * 60 * 60;

/// The hub's own power, read from the kernel's battery files. Only a phone is asked: a computer or
/// a server has no battery that matters to the night. Unreadable (Android may refuse) is unknown.
fn read_power() -> Power {
    if let Some(p) = app_power(chrono::Utc::now().timestamp()) {
        return p;
    }
    let Ok(dir) = std::fs::read_dir("/sys/class/power_supply") else {
        return Power::Unknown;
    };
    for entry in dir.flatten() {
        let p = entry.path();
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        if kind.trim() != "Battery" {
            continue;
        }
        let status = std::fs::read_to_string(p.join("status")).unwrap_or_default();
        return power_of(status.trim());
    }
    Power::Unknown
}

/// Whether work that runs the processor for a while may start now: never while the machine runs
/// hot, and on a phone only while it charges. A computer that cannot tell is let through.
pub fn hub_may_work_hard() -> bool {
    let on_battery = match read_power() {
        Power::Charging => false,
        Power::OnBattery => true,
        Power::Unknown => cfg!(target_os = "android"),
    };
    !on_battery && !app_says_hot(chrono::Utc::now().timestamp())
}

/// What the app last reported about heat, when it is recent.
fn app_says_hot(now: i64) -> bool {
    use crate::machines::own_device;
    let Some(report) = std::fs::read(own_device::report_path())
        .ok()
        .and_then(|bytes| own_device::parse(&bytes))
    else {
        return false;
    };
    let at = report
        .parts_at
        .get("thermal")
        .copied()
        .unwrap_or(report.taken_at);
    (0..=own_device::FRESH_SECS).contains(&(now - at))
        && report.thermal.is_some_and(|t| {
            t.throttled == Some(true)
                || t.celsius
                    .is_some_and(|c| c >= hq_core::machine_facts::HOT_CELSIUS)
        })
}

/// What the app reported about the charger (`device-facts.json`), when it is recent. Android often
/// refuses the kernel's battery files to an app's own process, and the app can always read its own
/// battery.
fn app_power(now: i64) -> Option<Power> {
    use crate::machines::own_device;
    let report = own_device::parse(&std::fs::read(own_device::report_path()).ok()?)?;
    let at = report
        .parts_at
        .get("power")
        .copied()
        .unwrap_or(report.taken_at);
    if !(0..=own_device::FRESH_SECS).contains(&(now - at)) {
        return None;
    }
    match report.power?.on_charger? {
        true => Some(Power::Charging),
        false => Some(Power::OnBattery),
    }
}

/// `Charging`, `Full` and `Not charging` all mean mains power is connected.
fn power_of(status: &str) -> Power {
    match status {
        "Charging" | "Full" | "Not charging" => Power::Charging,
        "Discharging" => Power::OnBattery,
        _ => Power::Unknown,
    }
}

fn host_fact(row: &HostBuild, own: &Build, config: &HqConfig, now: i64) -> HostFact {
    let name = if is_own_host(&row.host) {
        "this computer".to_string()
    } else {
        row.host.clone()
    };
    let fresh = now - row.checked_at <= FRESH_SECS;
    let answering = fresh.then_some(row.reachable);
    HostFact {
        name,
        answering,
        out_of_date: row.reachable && behind::is_stale(row, own, now),
        // Only this machine's own setting is in the config HQ reads; a remote computer keeps its own.
        keep_awake: is_own_host(&row.host)
            .then_some(config.agent_host.keep_awake == KeepAwake::WhileSessions),
    }
}

/// Repositories HQ may publish to: the config list, the owner's standing repository rules, and the
/// repository of a card in force.
fn repos(
    db: &Database,
    config: &HqConfig,
    cards: &[hq_db::job_cards::CardRow],
    now: i64,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |r: &str| {
        let r = r.trim();
        if !r.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(r)) {
            out.push(r.to_string());
        }
    };
    config.github_write.repos.iter().for_each(|r| add(r));
    for g in hq_db::sandbox_grants::all_rules(db, now).unwrap_or_default() {
        if g.scope == "repo"
            && let Some(r) = g.session_id.strip_prefix(hq_db::sandbox_grants::REPO_SCOPE)
        {
            add(r);
        }
    }
    cards.iter().for_each(|c| add(&c.repo));
    out
}

/// Gathers every fact the night read needs. A part that cannot be read stays at its unknown value.
pub fn gather(db: &Database, config: &HqConfig, now: DateTime<Utc>) -> NightFacts {
    let now_ts = now.timestamp();
    let (_, now_minute) = briefs::local_clock(db, now);
    let phone = cfg!(target_os = "android");
    let own = Build::own();

    let mut hosts: Vec<HostFact> = hq_db::host_builds::list(db)
        .unwrap_or_default()
        .iter()
        // A host this phone never ran helpers on is not a computer that failed to answer.
        .filter(|r| !(phone && is_own_host(&r.host) && !r.reachable))
        .filter(|r| {
            r.answered_at
                .is_some_and(|a| now_ts - a <= FORGET_OFFLINE_SECS)
                || r.reachable
        })
        .map(|r| host_fact(r, &own, config, now_ts))
        .collect();
    hosts.sort_by(|a, b| a.name.cmp(&b.name));

    let mut cards = hq_db::job_cards::active(db, now_ts).unwrap_or_default();
    // The card that ends last decides whether the night is covered.
    cards.sort_by_key(|c| std::cmp::Reverse(c.ends_at));
    let card = cards.first().map(|c| CardFact {
        ends_in_minutes: ((c.ends_at - now_ts).max(0)) / 60,
    });
    let skip = hq_db::briefs::dismissed(db, now_ts).unwrap_or_default();
    let ready_tasks = briefs::ready_tasks(db, &skip).map_or(0, |t| t.len());
    let mut signals = hq_core::briefs::Signals::default();
    let _ = briefs::allowance(db, config, now, &mut signals);

    NightFacts {
        hub: HubFact {
            phone,
            power: if phone { read_power() } else { Power::Unknown },
        },
        hosts,
        repos: repos(db, config, &cards, now_ts),
        card,
        ready_tasks,
        allowance_ok: signals.allowance_ok,
        low_lanes: signals.low_lanes,
        now_minute: i64::from(now_minute),
    }
}

/// The night read for `now`.
pub fn readiness(db: &Database, config: &HqConfig, now: DateTime<Utc>) -> Readiness {
    night::read(&gather(db, config, now))
}

/// The reply of the `night_ready` tool.
pub fn report(r: &Readiness) -> Value {
    json!({
        "headline": r.headline(),
        "status": r.worst().as_str(),
        "checks": r.lines.iter().map(|l| json!({
            "check": l.check,
            "mark": l.mark.as_str(),
            "text": l.text,
        })).collect::<Vec<_>>(),
        "note": "Read from what HQ last saw; no computer was called just now.",
    })
}

pub struct NightReadyTool {
    db: Arc<Database>,
}

impl NightReadyTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for NightReadyTool {
    fn name(&self) -> &str {
        "night_ready"
    }
    fn description(&self) -> &str {
        "Can HQ be left running tonight? One quick read, no model and no call to a computer: whether \
         the phone running HQ is charging, each computer answering and up to date, whether a computer \
         stays awake, which repository HQ may publish to, when the job card ends and whether the \
         helper allowance has room. Say it in a sentence or two and name only what needs the owner. \
         Never changes anything."
    }
    fn parameters(&self) -> Value {
        json!({ "type": "object", "properties": {} })
    }
    fn category(&self) -> &str {
        "agents"
    }
    fn is_read_only(&self) -> bool {
        true
    }
    async fn execute(&self, _args: Value) -> Result<Value> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let config = HqConfig::load_cached().unwrap_or_default();
            report(&readiness(&db, &config, Utc::now()))
        })
        .await
        .map_err(|e| anyhow::anyhow!("the night read did not finish: {e}"))
    }
}

#[cfg(test)]
mod tests;
