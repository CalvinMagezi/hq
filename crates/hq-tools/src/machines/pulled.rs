//! Other devices' facts, pulled over the bridge (`docs/plans/host-state-tools.md`, slice S3).
//!
//! The bridge process asks each paired device that lists this one in its `bridge.facts_peers` for a
//! report (`hq_bridge::facts`) and hands the bytes here. Nothing in a report is trusted: it goes
//! through the same parsing and bounds as a phone's own (`record_device_facts`), the time is the time
//! it was received, and the reader, not the sender, says who measured it (`bridge`).
//!
//! The bridge runs as its own process, so a `fresh` ask from chat reaches it through a request file
//! beside the config file, the way the app is asked for a report.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::machines;
use serde_json::{Value, json};

use super::MAX_REPORT_BYTES;

/// Written by the hub when a chat wants a pulled device measured now; read by the bridge process.
pub const WANT: &str = "device-facts.pull";
/// How long a `fresh` ask waits for the pull to land.
pub const WAIT: Duration = Duration::from_secs(8);

pub fn want_path() -> PathBuf {
    HqConfig::config_file_path().with_file_name(WANT)
}

/// A machine id for a device the bridge knows by `label`: letters, digits and dashes, with a prefix
/// that says what it is, so it cannot be mistaken for a terminal host of the same name.
pub fn machine_id(label: &str, platform: &str) -> String {
    let mut slug = String::new();
    for c in label.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    let slug: String = slug.chars().take(40).collect();
    let slug = if slug.is_empty() { "device" } else { &slug };
    let prefix = if platform == "android" {
        "phone"
    } else {
        "peer"
    };
    format!("{prefix}-{slug}")
}

/// Records what a paired device said about itself. Returns the machine id it was kept under.
pub fn record(db: &Database, label: &str, body: &[u8], now: i64) -> anyhow::Result<String> {
    anyhow::ensure!(
        body.len() <= MAX_REPORT_BYTES,
        "report too large ({} bytes)",
        body.len()
    );
    let mut report: Value =
        serde_json::from_slice(body).map_err(|e| anyhow::anyhow!("not a facts report: {e}"))?;
    let Some(obj) = report.as_object_mut() else {
        anyhow::bail!("not a facts report");
    };
    // The reader says who measured it.
    obj.insert("measured_by".into(), json!("bridge"));
    let platform = obj
        .get("platform")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let id = machine_id(label, &platform);
    super::record_device_facts(db, &id, label, &report, now)?;
    Ok(id)
}

/// The device did not answer: keeps what was known, marks it unanswered. Only a device that has
/// been pulled before has a row to mark; one that never agreed is not made one.
pub fn silent(db: &Database, label: &str, now: i64) -> bool {
    for platform in ["android", ""] {
        let id = machine_id(label, platform);
        if matches!(machines::get(db, &id), Ok(Some(_))) {
            super::record(db, &id, label, &super::Reading::Silent, now);
            return true;
        }
    }
    false
}

/// Whether a stored machine was pulled over the bridge.
pub fn is_pulled(m: &machines::Machine) -> bool {
    m.facts
        .as_deref()
        .and_then(|j| serde_json::from_str::<hq_core::machine_facts::MachineFacts>(j).ok())
        .is_some_and(|f| f.measured_by.as_deref() == Some("bridge"))
}

/// Asks the bridge process to pull now and waits for the machine's last look to change. `true` when
/// it did.
pub fn ask_now(db: &Database, id: &str) -> bool {
    let before = machines::get(db, id)
        .ok()
        .flatten()
        .and_then(|m| m.checked_at);
    let _ = std::fs::write(want_path(), chrono::Utc::now().timestamp().to_string());
    let start = Instant::now();
    while start.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(250));
        let now = machines::get(db, id)
            .ok()
            .flatten()
            .and_then(|m| m.checked_at);
        if now.is_some() && now != before {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
