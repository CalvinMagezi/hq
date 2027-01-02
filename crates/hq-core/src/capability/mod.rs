//! What each device can do right now (`hq.capability.v1`), and a dry run of where work could go.
//!
//! This decides nothing for real: it starts no work, moves no byte and writes nothing. Helper
//! starts are still placed by `hq-tools` (`harness_session::placement`) and goal steps by
//! `goals::reach`. This is the same question asked ahead of time, for jobs that are not only
//! helpers, with the reason for every device that cannot take one (`decide`).
//!
//! Two kinds of input are kept apart. A device's [`Advertisement`] is what it measured about
//! itself and is untrusted. What it may work on, where it belongs and what its link costs are the
//! owner's [`Declared`] words: a device can never grant itself either.

use serde::{Deserialize, Serialize};

use crate::machine_facts::{HOT_CELSIUS, LOW_BATTERY_PERCENT, MachineFacts, NetworkKind};

mod decide;
pub use decide::{
    Blocker, Decision, Excluded, Job, Marker, NodeTotals, PLAN_SCHEMA, Plan, Presence,
    REPORT_SCHEMA, Report, Status, decide,
};

/// The advertisement's shape. A reader leaves a newer major version alone.
pub const ADVERTISEMENT_SCHEMA: &str = "hq.capability.v1";

/// Processor families an advertisement may name. Anything else is left out.
const ARCHES: &[&str] = &["aarch64", "x86_64", "arm"];

/// How a device is doing and what it has, as it last said. `None` means it did not say, which is
/// never read as zero or as fine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Advertisement {
    pub schema: String,
    /// The machine registry's id, the same from one look to the next.
    pub node_id: String,
    /// Where it is kept, as the owner declared it. Nothing is permitted or refused by this.
    #[serde(default)]
    pub site_id: Option<String>,
    /// `macos`, `linux` or `android`.
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub hq_version: Option<String>,
    /// Programs found on it. Their versions are not collected yet.
    #[serde(default)]
    pub software: Option<Vec<String>>,
    /// `serial` (a board or adapter) and `android` (a device on adb).
    #[serde(default)]
    pub peripherals: Option<Vec<String>>,
    #[serde(default)]
    pub free_bytes: Option<u64>,
    #[serde(default)]
    pub battery_percent: Option<u8>,
    #[serde(default)]
    pub on_charger: Option<bool>,
    #[serde(default)]
    pub battery_overheating: Option<bool>,
    /// Slowing itself down, or at the temperature HQ calls hot.
    #[serde(default)]
    pub hot: Option<bool>,
    #[serde(default)]
    pub memory_critical: Option<bool>,
    /// `wifi`, `ethernet`, `cellular` or `unknown`.
    #[serde(default)]
    pub link: Option<String>,
    /// Only `true` where the device is certain (mobile data).
    #[serde(default)]
    pub metered: Option<bool>,
    /// HQ's own traffic today, mobile and Wi-Fi, where the device counts it.
    #[serde(default)]
    pub hq_mobile_bytes_today: Option<u64>,
    #[serde(default)]
    pub hq_wifi_bytes_today: Option<u64>,
    /// Helpers HQ has running there.
    #[serde(default)]
    pub running: u32,
    /// `false` when the last look got no answer, `None` when it was never looked at.
    #[serde(default)]
    pub answered: Option<bool>,
    #[serde(default)]
    pub last_seen: Option<i64>,
    /// Unix seconds the readings were taken.
    #[serde(default)]
    pub advertised_at: Option<i64>,
    /// After this the readings say nothing about the device.
    #[serde(default)]
    pub expires_at: Option<i64>,
    /// The owner's roles for it (`hq machines set --roles`).
    #[serde(default)]
    pub roles: Vec<String>,
}

/// What the owner says about a device. Never taken from the device.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declared {
    /// Where it is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_id: Option<String>,
    /// The scopes it may work on. A job with a scope goes only to a device granted it.
    #[serde(default)]
    pub scopes: Vec<String>,
    /// When not empty, only jobs with one of these purposes may use it, so a capture phone is not
    /// given rendering.
    #[serde(default)]
    pub keeps_for: Vec<String>,
    /// The owner's word on the link, over the device's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metered: Option<bool>,
    /// What HQ may move in a day on a link that is not known to be free.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_cap_bytes: Option<u64>,
    /// What is already spent today, when the owner knows better than the device's own count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_today_bytes: Option<u64>,
}

/// What the registry knows about a machine besides its facts.
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub node_id: String,
    pub roles: Vec<String>,
    pub running: u32,
    pub answered: Option<bool>,
    pub last_seen: Option<i64>,
    pub facts_at: Option<i64>,
}

/// The advertisement of one machine from its registry row and last facts. `ttl_secs` is how long
/// facts stay good.
pub fn advertise(row: Row, facts: Option<&MachineFacts>, ttl_secs: i64) -> Advertisement {
    let mut ad = Advertisement {
        schema: ADVERTISEMENT_SCHEMA.into(),
        node_id: row.node_id,
        roles: row.roles,
        running: row.running,
        answered: row.answered,
        last_seen: row.last_seen,
        ..Default::default()
    };
    let Some(f) = facts else {
        return ad;
    };
    let word = |w: &str, known: &[&str]| known.contains(&w).then(|| w.to_string());
    ad.advertised_at = row.facts_at;
    ad.expires_at = row.facts_at.map(|t| t.saturating_add(ttl_secs));
    ad.platform = word(&f.platform, &["macos", "linux", "android"]);
    ad.arch = f
        .specs
        .as_ref()
        .and_then(|s| s.arch.as_deref())
        .and_then(|a| word(a, ARCHES));
    ad.hq_version = f.hq.as_ref().map(|h| h.version.clone());
    ad.software = (!f.installed.is_empty()).then(|| {
        crate::machine_facts::KNOWN_PROGRAMS
            .iter()
            .filter(|p| f.installed.iter().any(|i| i == **p))
            .map(|p| p.to_string())
            .collect()
    });
    ad.peripherals = f.attached.as_ref().map(|a| {
        let mut out = Vec::new();
        if !a.serial_ports.is_empty() {
            out.push("serial".to_string());
        }
        if a.android
            .iter()
            .flatten()
            .any(|device| device.state == "ready")
        {
            out.push("android".to_string());
        }
        out
    });
    ad.free_bytes = f.disks.iter().map(|d| d.free_bytes).max();
    if let Some(p) = &f.power {
        ad.battery_percent = p.battery_percent;
        ad.on_charger = p.on_charger;
        ad.battery_overheating = p.health.as_deref().map(|h| h == "overheat");
    }
    ad.hot = f.thermal.as_ref().and_then(|t| {
        let throttled = t.throttled;
        let warm = t.celsius.map(|c| c >= HOT_CELSIUS);
        (throttled.is_some() || warm.is_some())
            .then(|| throttled == Some(true) || warm == Some(true))
    });
    ad.memory_critical = f
        .memory
        .as_ref()
        .and_then(|m| m.pressure.as_deref())
        .map(|p| p == "critical");
    if let Some(n) = &f.network {
        ad.link = Some(
            match n.kind {
                NetworkKind::Wifi => "wifi",
                NetworkKind::Ethernet => "ethernet",
                NetworkKind::Cellular => "cellular",
                NetworkKind::Unknown => "unknown",
            }
            .into(),
        );
        ad.metered = n.metered;
    }
    if let Some(d) = &f.data_use {
        ad.hq_mobile_bytes_today = Some(d.today.mobile_bytes);
        ad.hq_wifi_bytes_today = Some(d.today.wifi_bytes);
    }
    ad
}

/// Low and not charging, or overheating: the line queued work already waits at.
fn battery_hold(ad: &Advertisement) -> Option<String> {
    if ad.battery_overheating == Some(true) {
        return Some("its battery is overheating".into());
    }
    match (ad.battery_percent, ad.on_charger) {
        (Some(pct), Some(false)) if pct < LOW_BATTERY_PERCENT => {
            Some(format!("its battery is at {pct}% and not on a charger"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
