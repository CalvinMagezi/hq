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
    self, Breach, MAX_ATTACHED, MAX_DISKS, MAX_PROCESSES, MachineFacts, SCHEMA, Targets,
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
/// The groups a report may time separately (`MachineFacts::parts_at`).
pub const PART_KEYS: &[&str] = &["power", "thermal", "memory", "network", "data_use", "disks"];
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
        // An older host sends whatever `ps` said, arguments included.
        p.name = text(&machine_facts::program_name(&p.name));
        if !(0.0..=100_000.0).contains(&p.cpu_percent) || p.cpu_percent.is_nan() {
            p.cpu_percent = 0.0;
        }
    }
    f.specs = f.specs.take().and_then(machine_facts::Specs::sanitized);
    f.installed.truncate(MAX_INSTALLED);
    f.installed = f.installed.iter().map(|s| text(s)).collect();
    if let Some(a) = &mut f.attached {
        a.serial_ports.retain(|p| machine_facts::is_serial_port(p));
        a.serial_ports.truncate(MAX_ATTACHED);
        if let Some(devices) = &mut a.android {
            devices.truncate(MAX_ATTACHED);
            for d in devices {
                if !machine_facts::ANDROID_STATE_WORDS.contains(&d.state.as_str()) {
                    d.state = "other".into();
                }
                d.model = d.model.take().filter(|m| machine_facts::is_model_code(m));
            }
        }
    }
    if let Some(p) = &mut f.power {
        if p.battery_percent.is_some_and(|b| b > 100) {
            p.battery_percent = None;
        }
        // Words, from a closed list: a device cannot put text of its own choosing in a reading.
        p.capacity_percent = p.capacity_percent.filter(|c| *c <= 100);
        p.cycles = p.cycles.filter(|c| *c < 100_000);
        p.minutes_to_empty = p.minutes_to_empty.filter(|m| *m <= 100 * 60);
        p.health = p
            .health
            .take()
            .filter(|w| machine_facts::BATTERY_HEALTH_WORDS.contains(&w.as_str()));
        p.charge_type = p
            .charge_type
            .take()
            .filter(|w| machine_facts::CHARGE_TYPE_WORDS.contains(&w.as_str()));
    }
    f.swap_used_percent = f.swap_used_percent.filter(|p| (0.0..=100.0).contains(p));
    f.parts_at.retain(|k, _| PART_KEYS.contains(&k.as_str()));
    f.measured_by = f
        .measured_by
        .take()
        .filter(|w| machine_facts::MEASURED_BY_WORDS.contains(&w.as_str()));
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
    match outcome(host.facts()) {
        Reading::Facts(mut f) => {
            f.measured_by = Some("host".into());
            Reading::Facts(f)
        }
        other => other,
    }
}

/// The machine id of the phone HQ itself runs on, when this hub is a phone. A computer hub's own
/// machine is `native`.
pub const THIS_DEVICE_ID: &str = "this-device";

/// Whether `name` is the built-in host on a phone hub. A phone runs HQ but no terminal host, so
/// asking `native` through the gate can only fail ("operator token: No such file"); the phone's own
/// state is reported by the app (`record_device_facts`), not asked of a host.
pub fn is_phone_hub_native(name: &str, phone: bool) -> bool {
    phone && name == hq_core::config::NATIVE_HOST
}

/// Whether this build is a phone hub.
pub const fn on_phone_hub() -> bool {
    cfg!(target_os = "android")
}

/// Looks at every host side by side (each bounded) and records what each said. Blocks. Returns
/// whether any machine is outside its targets afterwards, so the caller can look again sooner.
pub fn refresh(db: &Database, hosts: Vec<Host>) -> bool {
    refresh_on(db, hosts, on_phone_hub())
}

/// [`refresh`] with the answer to "is this a phone hub" given, so a test can say yes on a computer.
pub fn refresh_on(db: &Database, hosts: Vec<Host>, phone_hub: bool) -> bool {
    let now = chrono::Utc::now().timestamp();
    if phone_hub {
        // The phone's own state: what its app reported, joined to what the hub reads itself.
        own_device::look(db, now);
    }
    let workers: Vec<_> = hosts
        .into_iter()
        .filter(|h| !is_phone_hub_native(h.name(), phone_hub))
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

/// Why queued work should wait for power: the computer it would run on, or the phone HQ runs on,
/// is low and off its charger (or its battery is overheating). `None` when both are fine or
/// neither said lately: an old or missing reading never stalls the queue.
pub fn power_hold(db: &Database, host: &str, now: i64) -> Option<String> {
    computer_hold(db, host, now).or_else(|| {
        on_phone_hub()
            .then(|| own_device::hold_reason(now))
            .flatten()
            .map(|why| format!("the phone HQ runs on: {why}"))
    })
}

/// [`power_hold`] for the computer alone, from its last facts.
fn computer_hold(db: &Database, host: &str, now: i64) -> Option<String> {
    let m = machines::get(db, host).ok().flatten()?;
    if now - m.facts_at? > STALE_SECS {
        return None;
    }
    let facts: MachineFacts = serde_json::from_str(m.facts.as_deref()?).ok()?;
    let why = facts.power?.hold_reason()?;
    Some(format!("{host}: {why}"))
}

fn gib(bytes: u64) -> f64 {
    ((bytes as f64 / (1024.0 * 1024.0 * 1024.0)) * 10.0).round() / 10.0
}

/// Where a machine stands, in a closed list of words, with one plain sentence. `next_step` says
/// what the owner can do, only where there is something to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Answered its last look and the facts are recent.
    Ok,
    /// Answered, but the facts are older than [`STALE_SECS`].
    Stale,
    /// Did not answer its last look. The last facts, if any, are kept and labelled.
    Offline,
    /// Answers, but its host is too old to report facts.
    Unsupported,
    /// Never reported anything.
    NotReported,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Stale => "stale",
            Status::Offline => "offline",
            Status::Unsupported => "unsupported",
            Status::NotReported => "not_reported",
        }
    }
}

/// The closed list of reasons a machine did not answer, from the error its last look gave. The
/// raw transport text is for the log, not for an owner or a model.
pub fn offline_reason(error: &str) -> &'static str {
    let e = error.to_ascii_lowercase();
    if e.contains("refused") {
        "connection_refused"
    } else if e.contains("not allowed") || e.contains("key") || e.contains("permission denied") {
        "key_not_allowed"
    } else if e.contains("timed out") || e.contains("time limit") || e.contains("no answer") {
        "timed_out"
    } else if e.contains("no route")
        || e.contains("network is unreachable")
        || e.contains("resolve")
    {
        "no_route"
    } else if e.contains("operator token") || e.contains("no such file") {
        "host_not_running"
    } else {
        "unknown"
    }
}

fn offline_words(reason: &str) -> &'static str {
    match reason {
        "connection_refused" => {
            "its host refused the connection (the computer may be off, or HQ's host is not running on it)"
        }
        "key_not_allowed" => "its host did not accept this hub's key",
        "timed_out" => "it did not answer in time",
        "no_route" => "there is no network route to it",
        "host_not_running" => "HQ's host is not running on it",
        _ => "it did not answer",
    }
}

/// The status of one machine at `now`, and what to tell the owner. `reason` is a value of
/// [`offline_reason`] when the caller knows why the last look failed.
pub fn status(m: &Machine, now: i64, reason: Option<&str>) -> (Status, String, Option<String>) {
    let age = m.facts_at.map(|t| (now - t).max(0));
    match (m.facts.is_some(), m.reachable()) {
        (false, true) => (
            Status::Unsupported,
            "It answers, but its host is older than the build that reports machine facts.".into(),
            Some("Update its host with host_update.".into()),
        ),
        (false, false) if m.last_seen.is_none() => (
            Status::NotReported,
            "It has never answered a look, so nothing is known about it.".into(),
            Some(format!(
                "If it is gone for good, remove it with `hq machines forget {}`.",
                m.id
            )),
        ),
        (_, false) => {
            let why = offline_words(reason.unwrap_or("unknown"));
            let kept = match age {
                Some(a) => format!(" The facts shown are the last it gave, {} old.", ago(a)),
                None => String::new(),
            };
            (
                Status::Offline,
                format!("Did not answer its last look: {why}.{kept}"),
                None,
            )
        }
        (true, true) if age.is_none_or(|a| a > STALE_SECS) => (
            Status::Stale,
            format!("Its facts are {} old.", ago(age.unwrap_or(0))),
            None,
        ),
        (true, true) => (Status::Ok, "Answered its last look.".into(), None),
    }
}

fn ago(secs: i64) -> String {
    if secs < 90 {
        format!("{secs} seconds")
    } else if secs < 90 * 60 {
        format!("{} minutes", (secs + 30) / 60)
    } else if secs < 48 * 3600 {
        format!("{} hours", (secs + 1800) / 3600)
    } else {
        format!("{} days", secs / 86400)
    }
}

/// One machine, as the overview and the CLI show it. Facts older than [`STALE_SECS`] say how old,
/// and a machine that did not answer its last look says so: an old reading is never the state now.
pub fn view(m: &Machine, now: i64) -> Value {
    let facts: Option<MachineFacts> = m
        .facts
        .as_deref()
        .and_then(|j| serde_json::from_str(j).ok());
    let age = m.facts_at.map(|t| (now - t).max(0));
    let (state, why, next_step) = status(m, now, None);
    let mut out = json!({
        "status": state.word(),
        "why": why,
        "next_step": next_step,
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
            "attached": f.attached,
            "sandbox": f.sandbox,
        });
    }
    out
}

/// The machines worth showing. On a phone hub, `native` is not a machine: no terminal host runs
/// there and the phone's own row is `this-device`. A row an older build left behind, which never
/// answered, is not shown.
pub fn listed(db: &Database, phone_hub: bool) -> Vec<Machine> {
    machines::list(db)
        .unwrap_or_default()
        .into_iter()
        .filter(|m| !(is_phone_hub_native(&m.id, phone_hub) && m.facts.is_none()))
        .collect()
}

/// Every machine, for `host_overview` and `hq machines`.
pub fn views(db: &Database, now: i64) -> Vec<Value> {
    listed(db, on_phone_hub())
        .iter()
        .map(|m| view(m, now))
        .collect()
}

pub mod disk;
pub mod own_device;
pub mod pulled;
#[cfg(test)]
mod tests;
