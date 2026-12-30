//! A phone hub's own device: what the app reports (battery, health, heat, network, memory, data use) joined
//! to what the hub can read for itself (disk, load, uptime).
//!
//! The hub and the app share one Android uid, but a battery, a thermal status and a network type
//! are Java APIs only. So the app writes `device-facts.json` beside the config file (the shape of
//! [`MachineFacts`], each group timed separately in `parts_at`), and this module reads it, drops any
//! group older than [`FRESH_SECS`] (an old battery figure is worse than none), fills the rest from
//! the hub's own reads and records the result in the machine registry as `this-device`.
//!
//! A computer hub never calls this: its own machine is the `native` host.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use hq_core::config::HqConfig;
use hq_core::machine_facts::{MachineFacts, SCHEMA};
use hq_db::Database;

use super::{self as registry, MAX_REPORT_BYTES, Reading, THIS_DEVICE_ID};

/// The app's report, beside the config file.
pub const FILE: &str = "device-facts.json";
/// Touched by the hub to ask the app for a report now.
pub const WANT: &str = "device-facts.want";
/// A part the app measured longer ago than this is not shown.
pub const FRESH_SECS: i64 = 15 * 60;
/// How long a `fresh` ask waits for the app to answer.
pub const WAIT: Duration = Duration::from_secs(3);
/// What the phone is called in the registry.
pub const NAME: &str = "this phone";

/// The groups the app measures. The rest the hub reads for itself.
const APP_PARTS: &[&str] = &["power", "thermal", "memory", "network", "data_use"];

pub fn report_path() -> PathBuf {
    HqConfig::config_file_path().with_file_name(FILE)
}

pub fn want_path() -> PathBuf {
    HqConfig::config_file_path().with_file_name(WANT)
}

/// Parses the app's file. Anything that is not a report this HQ reads is `None`: too big, not
/// JSON, a newer schema.
pub fn parse(body: &[u8]) -> Option<MachineFacts> {
    if body.len() > MAX_REPORT_BYTES {
        return None;
    }
    let f: MachineFacts = serde_json::from_slice(body).ok()?;
    (f.schema <= SCHEMA).then(|| registry::sanitize(f))
}

/// When the app measured `part`, in unix seconds.
fn part_time(app: &MachineFacts, part: &str) -> i64 {
    app.parts_at.get(part).copied().unwrap_or(app.taken_at)
}

/// What the hub read for itself, joined with what the app reported. `own` has the disk, load and
/// uptime (and whatever battery, heat or network the kernel showed); `app` the rest. A part the app
/// measured more than [`FRESH_SECS`] ago, or in the future (a wrong clock), is not used, and the
/// hub's own reading of that group stands, or the group is left out.
pub fn merge(own: MachineFacts, app: Option<&MachineFacts>, now: i64) -> MachineFacts {
    let mut out = MachineFacts {
        schema: SCHEMA,
        platform: "android".into(),
        taken_at: now,
        uptime_secs: own.uptime_secs,
        disks: own.disks,
        load_1m: own.load_1m,
        cpus: own.cpus,
        power: own.power,
        thermal: own.thermal,
        memory: own.memory,
        network: own.network,
        data_use: own.data_use,
        specs: own.specs,
        measured_by: Some("self".into()),
        ..Default::default()
    };
    if !out.disks.is_empty() {
        out.parts_at.insert("disks".into(), now);
    }
    // What the hub read itself was read now.
    for part in APP_PARTS {
        if has(&out, part) {
            out.parts_at.insert((*part).into(), now);
        }
    }
    let Some(app) = app else {
        return out;
    };
    for part in APP_PARTS {
        let at = part_time(app, part);
        if !(0..=FRESH_SECS).contains(&(now - at)) || !has(app, part) {
            continue;
        }
        match *part {
            "power" => out.power = app.power.clone(),
            "thermal" => out.thermal = app.thermal.clone(),
            "memory" => out.memory = app.memory.clone(),
            "network" => out.network = app.network.clone(),
            "data_use" => out.data_use = app.data_use,
            _ => continue,
        }
        out.parts_at.insert((*part).into(), at);
    }
    out
}

fn has(f: &MachineFacts, part: &str) -> bool {
    match part {
        "power" => f.power.is_some(),
        "thermal" => f.thermal.is_some(),
        "memory" => f.memory.is_some(),
        "network" => f.network.is_some(),
        "data_use" => f.data_use.is_some(),
        _ => false,
    }
}

/// Why queued work should wait for this phone's battery, from what its app last reported. A
/// report older than [`FRESH_SECS`] holds nothing: a stopped app must not stall the queue.
pub fn hold_reason_from(app: &MachineFacts, now: i64) -> Option<String> {
    let at = part_time(app, "power");
    if !(0..=FRESH_SECS).contains(&(now - at)) {
        return None;
    }
    app.power.as_ref()?.hold_reason()
}

/// [`hold_reason_from`] the app's file.
pub fn hold_reason(now: i64) -> Option<String> {
    let app = parse(&std::fs::read(report_path()).ok()?)?;
    hold_reason_from(&app, now)
}

/// Reads the app's file and the hub's own facts, and records `this-device`. Returns whether a
/// breach appeared or went away, like [`registry::record`].
pub fn look(db: &Database, now: i64) -> bool {
    let app = std::fs::read(report_path())
        .ok()
        .and_then(|body| parse(&body));
    #[cfg(unix)]
    let own = hq_host::own_facts();
    #[cfg(not(unix))]
    let own = MachineFacts::default();
    let merged = merge(own, app.as_ref(), now);
    registry::record(
        db,
        THIS_DEVICE_ID,
        NAME,
        &Reading::Facts(Box::new(registry::sanitize(merged))),
        now,
    )
}

/// Asks the app for a report now and waits a few seconds for the file to change. `true` when it
/// did. The app answers while its service runs; if it does not, the cached report is all there is.
pub fn ask_app_now() -> bool {
    let before = std::fs::metadata(report_path())
        .and_then(|m| m.modified())
        .ok();
    let _ = std::fs::write(want_path(), chrono::Utc::now().timestamp().to_string());
    let start = Instant::now();
    while start.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(150));
        let now = std::fs::metadata(report_path())
            .and_then(|m| m.modified())
            .ok();
        if now.is_some() && now != before {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
