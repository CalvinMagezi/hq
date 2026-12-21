//! The machine registry's writer and reader: every computer HQ can ask and every phone that
//! reports in, with what each last said about itself (`hq_core::machine_facts`).
//!
//! A computer is asked `host.facts` on the same ten minute rhythm as the build look
//! (`host_builds`), and sooner while one is outside its targets. A phone, or any other device that
//! cannot be asked, pushes the same shape (`record_device_facts`), which is how round one's
//! `device_state` and the hosts' facts share one table. Nothing here runs a command: the host
//! answers a typed question, and a device-reported value is checked and bounded before it is kept.
//! Nothing leaves the device.

use std::time::Duration;

use hq_core::machine_facts::{
    self, Breach, MAX_DISKS, MAX_PROCESSES, MachineFacts, SCHEMA, Targets,
};
use hq_db::Database;
use hq_db::machines::{self, Machine};
use serde_json::{Value, json};

use crate::agent_host::{AgentHostError, Host};

/// Longest one host gets to answer; hosts are asked side by side.
const ASK_BOUND: Duration = Duration::from_secs(8);
/// Facts a device reports are refused above this many bytes of JSON.
pub const MAX_REPORT_BYTES: usize = 32 * 1024;
const MAX_INSTALLED: usize = 32;
const MAX_TEXT: usize = 64;
/// Facts older than this are shown as old, not as the machine's state now.
pub const STALE_SECS: i64 = 30 * 60;

/// What one look at a machine found.
#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    Facts(Box<MachineFacts>),
    /// It answered but cannot report facts (a host build older than `host.facts`).
    SeenOnly,
    Silent,
}

/// Turns the host's answer into a reading. A host that answers with an error is up: it only does
/// not know the question, or refused it.
pub fn outcome(answer: Result<Value, AgentHostError>) -> Reading {
    match answer {
        Ok(v) => match serde_json::from_value::<MachineFacts>(v) {
            Ok(facts) => Reading::Facts(Box::new(sanitize(facts))),
            Err(_) => Reading::SeenOnly,
        },
        Err(AgentHostError::Api { .. }) => Reading::SeenOnly,
        Err(AgentHostError::Unreachable { .. }) => Reading::Silent,
    }
}

/// Keeps a report inside the bounds the registry stores: list lengths, text lengths, ranges. A
/// report from a device is untrusted input, so a field outside its range is dropped, not clamped
/// into something that looks like a reading.
pub fn sanitize(mut f: MachineFacts) -> MachineFacts {
    let text = |s: &str| -> String {
        s.chars()
            .filter(|c| !c.is_control())
            .take(MAX_TEXT)
            .collect()
    };
    f.schema = SCHEMA;
    f.platform = text(&f.platform);
    f.disks.truncate(MAX_DISKS);
    for d in &mut f.disks {
        d.mount = text(&d.mount);
        d.free_bytes = d.free_bytes.min(d.total_bytes);
    }
    f.disks.retain(|d| d.total_bytes > 0 && !d.mount.is_empty());
    f.top_processes.truncate(MAX_PROCESSES);
    for p in &mut f.top_processes {
        p.name = text(&p.name);
        if !(0.0..=100_000.0).contains(&p.cpu_percent) || p.cpu_percent.is_nan() {
            p.cpu_percent = 0.0;
        }
    }
    f.installed.truncate(MAX_INSTALLED);
    f.installed = f.installed.iter().map(|s| text(s)).collect();
    if let Some(p) = &mut f.power
        && p.battery_percent.is_some_and(|b| b > 100)
    {
        p.battery_percent = None;
    }
    if let Some(t) = &mut f.thermal
        && t.celsius.is_some_and(|c| !(-50.0..=250.0).contains(&c))
    {
        t.celsius = None;
    }
    if let Some(m) = &mut f.memory {
        if m.free_percent.is_some_and(|p| !(0.0..=100.0).contains(&p)) {
            m.free_percent = None;
        }
        m.pressure = m
            .pressure
            .take()
            .filter(|p| matches!(p.as_str(), "normal" | "warn" | "critical"));
    }
    if let Some(h) = &mut f.hq {
        h.version = text(&h.version);
        h.build_sha = text(&h.build_sha);
    }
    f
}

/// What a machine most likely is, from what it reports. An owner's own choice always wins
/// (`machines::note_facts` only fills an unknown kind).
pub fn kind_guess(f: &MachineFacts) -> &'static str {
    if f.platform == "android" {
        "phone"
    } else if f
        .power
        .as_ref()
        .is_some_and(|p| p.battery_percent.is_some())
    {
        "laptop"
    } else if f.platform == "macos" {
        "desktop"
    } else {
        "unknown"
    }
}

fn breaches_json(b: &[Breach]) -> String {
    serde_json::to_string(b).unwrap_or_else(|_| "[]".into())
}

/// The breaches the machine row holds now.
pub fn stored_breaches(m: &Machine) -> Vec<Breach> {
    serde_json::from_str(&m.breaches).unwrap_or_default()
}

/// Writes what was found about `id` at `now`. Returns whether the set of breaches changed, so the
/// caller can look again sooner while something is wrong.
pub fn record(db: &Database, id: &str, name: &str, reading: &Reading, now: i64) -> bool {
    let before = machines::get(db, id)
        .ok()
        .flatten()
        .map(|m| stored_breaches(&m))
        .unwrap_or_default();
    let result = match reading {
        Reading::Facts(f) => {
            let breaches = f.breaches(&Targets::default());
            let changed = machine_facts::breach_set_changed(&before, &breaches);
            let json = serde_json::to_string(f.as_ref()).unwrap_or_else(|_| "{}".into());
            machines::note_facts(
                db,
                id,
                name,
                kind_guess(f),
                &json,
                f.taken_at,
                &breaches_json(&breaches),
                now,
            )
            .map(|()| changed)
        }
        Reading::SeenOnly => machines::note_seen_only(db, id, name, now).map(|()| false),
        Reading::Silent => machines::note_silent(db, id, name, now).map(|()| false),
    };
    match result {
        Ok(changed) => changed,
        Err(e) => {
            tracing::warn!(machine = %id, error = %e, "could not record a machine's facts");
            false
        }
    }
}

/// A device that cannot be asked (a phone) reports its own state in the same shape. The value is
/// parsed, bounded and checked before anything is kept; the id is the owner's own device name.
pub fn record_device_facts(
    db: &Database,
    id: &str,
    name: &str,
    report: &Value,
    now: i64,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !id.is_empty()
            && id.len() <= MAX_TEXT
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)),
        "a machine id is letters, digits, '-', '_' or '.' (up to {MAX_TEXT})"
    );
    let size = report.to_string().len();
    anyhow::ensure!(size <= MAX_REPORT_BYTES, "report too large ({size} bytes)");
    let facts: MachineFacts = serde_json::from_value(report.clone())
        .map_err(|e| anyhow::anyhow!("not machine facts: {e}"))?;
    anyhow::ensure!(
        facts.schema <= SCHEMA,
        "facts schema {} is newer than this HQ reads ({SCHEMA})",
        facts.schema
    );
    let mut facts = sanitize(facts);
    // A device's own clock is not trusted: the reading is as old as it was received.
    facts.taken_at = facts.taken_at.clamp(0, now);
    let label: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT)
        .collect();
    let label = if label.is_empty() { id } else { &label };
    record(db, id, label, &Reading::Facts(Box::new(facts)), now);
    Ok(())
}

/// Asks one host for its facts.
pub fn read(host: &Host) -> Reading {
    outcome(host.facts())
}

/// Looks at every host side by side (each bounded) and records what each said. Blocks. Returns
/// whether any machine is outside its targets afterwards, so the caller can look again sooner.
pub fn refresh(db: &Database, hosts: Vec<Host>) -> bool {
    let now = chrono::Utc::now().timestamp();
    let workers: Vec<_> = hosts
        .into_iter()
        .map(|host| {
            let db = db.clone();
            std::thread::spawn(move || {
                let bounded = host.with_command_timeout_dyn(ASK_BOUND);
                record(&db, host.name(), host.name(), &read(&bounded), now);
                // A machine under its disk target gets one line in Needs you (never a removal).
                if let Ok(Some(m)) = machines::get(&db, host.name())
                    && let Err(e) =
                        disk::pass_one(&db, || host.clean_look().ok(), &m, now)
                {
                    tracing::warn!(machine = %m.id, error = %e, "could not raise the low-disk item");
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    any_breach(db)
}

/// Whether any machine's last facts are outside its targets.
pub fn any_breach(db: &Database) -> bool {
    machines::list(db)
        .map(|rows| rows.iter().any(|m| !stored_breaches(m).is_empty()))
        .unwrap_or(false)
}

fn gib(bytes: u64) -> f64 {
    ((bytes as f64 / (1024.0 * 1024.0 * 1024.0)) * 10.0).round() / 10.0
}

/// One machine, as the overview and the CLI show it. Facts older than [`STALE_SECS`] say how old,
/// and a machine that did not answer its last look says so: an old reading is never the state now.
pub fn view(m: &Machine, now: i64) -> Value {
    let facts: Option<MachineFacts> = m
        .facts
        .as_deref()
        .and_then(|j| serde_json::from_str(j).ok());
    let age = m.facts_at.map(|t| (now - t).max(0));
    let mut out = json!({
        "id": m.id,
        "name": m.name,
        "kind": m.kind,
        "roles": m.roles,
        "priority": m.priority,
        "reachable": m.reachable(),
        "last_seen": m.last_seen,
        "facts_age_seconds": age,
        "facts_stale": age.is_none_or(|a| a > STALE_SECS) || !m.reachable(),
        "breaches": stored_breaches(m).iter().map(|b| b.text.clone()).collect::<Vec<_>>(),
    });
    if let Some(f) = facts {
        out["facts"] = json!({
            "platform": f.platform,
            "free_disk_gb": f.best_free_gib().map(|g| (g * 10.0).round() / 10.0),
            "disks": f.disks.iter().map(|d| json!({
                "mount": d.mount, "free_gb": gib(d.free_bytes), "total_gb": gib(d.total_bytes)
            })).collect::<Vec<_>>(),
            "battery_percent": f.power.as_ref().and_then(|p| p.battery_percent),
            "on_charger": f.power.as_ref().and_then(|p| p.on_charger),
            "thermal": f.thermal,
            "memory": f.memory,
            "load_1m": f.load_1m,
            "cpus": f.cpus,
            "network": f.network,
            "uptime_secs": f.uptime_secs,
            "hq": f.hq,
            "installed": f.installed,
            "top_processes": f.top_processes,
        });
    }
    out
}

/// Every machine, for `host_overview` and `hq machines`.
pub fn views(db: &Database, now: i64) -> Vec<Value> {
    machines::list(db)
        .unwrap_or_default()
        .iter()
        .map(|m| view(m, now))
        .collect()
}

pub mod disk;
#[cfg(test)]
mod tests;
