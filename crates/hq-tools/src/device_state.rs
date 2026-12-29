//! `device_state`: how a machine is doing right now (battery, charger, disk, memory, load, heat,
//! network, uptime, the agent programs it has), read from the machine registry (`machines`).
//!
//! The answer is numbers, booleans and words from fixed lists, never a string a machine chose, so
//! reading it does not taint a session: a disk is `{free_gb, total_gb}` with no mount name, a tool
//! is shown only if it is one of `KNOWN_PROGRAMS`, the platform is one of three words. Every group
//! says how old it is and where it came from, and a group the machine cannot give is absent with
//! a reason, never a guessed zero. A machine that did not answer keeps its last facts, labelled
//! offline.
//!
//! `fresh` asks the machine now and writes the answer back to the registry, so a direct check by
//! the owner or an agent updates what every later question sees. Nothing is rate limited; an ask
//! that arrives within [`COALESCE_SECS`] of the machine's last look is answered with that look and
//! says so, so a burst of asks does not cost a phone's battery.

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::Utc;
use hq_core::machine_facts::{KNOWN_PROGRAMS, MachineFacts, NetworkKind, Traffic};
use hq_db::Database;
use hq_db::machines::{self, Machine};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str_list;
use serde_json::{Value, json};
use std::sync::Arc;

use crate::agent_host::{Host, all_hosts, blocking};
use crate::machines as registry;

pub mod access;

/// An ask this soon after the machine's last look is answered with that look.
pub const COALESCE_SECS: i64 = 30;
/// The groups a caller may ask for, in the order they are shown.
pub const GROUPS: &[&str] = &[
    "power", "storage", "memory", "load", "thermal", "network", "data", "uptime", "tools",
    "attached",
];
/// What a caller gets with no `groups`.
const SUMMARY: &[&str] = &["power", "storage", "memory", "network"];
/// Most machines one answer names.
pub(crate) const MAX_MACHINES: usize = 32;

/// The machine id of the device HQ itself runs on: the built-in host on a computer, the phone's
/// own row on a phone hub.
pub fn this_device(phone_hub: bool) -> &'static str {
    if phone_hub {
        registry::THIS_DEVICE_ID
    } else {
        hq_core::config::NATIVE_HOST
    }
}

fn gb(bytes: u64) -> f64 {
    ((bytes as f64 / (1024.0 * 1024.0 * 1024.0)) * 10.0).round() / 10.0
}

/// One group of one machine's facts, as typed values. `None` when the machine reported nothing
/// for it.
fn group_value(f: &MachineFacts, group: &str) -> Option<Value> {
    match group {
        "power" => f.power.as_ref().map(|p| {
            // Health and charge source are words from a closed list (`registry::sanitize`).
            json!({
                "battery_percent": p.battery_percent,
                "on_charger": p.on_charger,
                "health": p.health,
                "charge_type": p.charge_type,
                "battery_saver": p.saver,
                // How much the battery still holds against new, its cycles, and the time it has
                // left on the battery. A machine that cannot say leaves them out (null).
                "capacity_percent": p.capacity_percent,
                "cycles": p.cycles,
                "minutes_to_empty": p.minutes_to_empty,
            })
        }),
        "storage" => (!f.disks.is_empty()).then(|| {
            let mut disks: Vec<_> = f.disks.iter().collect();
            // The volume with the most room first: on a Mac that is the honest figure.
            disks.sort_by_key(|d| std::cmp::Reverse(d.free_bytes));
            json!({
                "free_gb": f.best_free_gib().map(|g| (g * 10.0).round() / 10.0),
                // No mount names: a volume's label is text somebody chose.
                "volumes": disks.iter().map(|d| json!({
                    "free_gb": gb(d.free_bytes), "total_gb": gb(d.total_bytes)
                })).collect::<Vec<_>>(),
            })
        }),
        "memory" => f.memory.as_ref().map(|m| {
            json!({ "free_percent": m.free_percent.map(|p| (p * 10.0).round() / 10.0),
                    "pressure": m.pressure,
                    "swap_used_percent": f.swap_used_percent })
        }),
        "load" => f
            .load_1m
            .map(|l| json!({ "load_1m": (l * 100.0).round() / 100.0, "cpus": f.cpus })),
        "thermal" => f.thermal.as_ref().map(|t| {
            json!({ "celsius": t.celsius.map(|c| (f64::from(c) * 10.0).round() / 10.0),
                    "throttled": t.throttled })
        }),
        "network" => f.network.as_ref().map(|n| {
            let kind = match n.kind {
                NetworkKind::Wifi => "wifi",
                NetworkKind::Ethernet => "ethernet",
                NetworkKind::Cellular => "cellular",
                NetworkKind::Unknown => "unknown",
            };
            json!({ "kind": kind, "metered": n.metered })
        }),
        "data" => f.data_use.map(|d| {
            let mb = |b: u64| (b as f64 / (1024.0 * 1024.0) * 10.0).round() / 10.0;
            let used = |t: Traffic| {
                json!({ "mobile_mb": mb(t.mobile_bytes), "wifi_mb": mb(t.wifi_bytes) })
            };
            let mut out = json!({
                "today": used(d.today),
                "last_7_days": used(d.last_7_days),
                "this_month": used(d.this_month),
                "counts": "hq_only",
            });
            if let Some(u) = d.updates {
                // Already inside the totals above: what HQ's own new versions cost.
                out["of_which_updates"] = json!({
                    "today": used(u.today),
                    "last_7_days": used(u.last_7_days),
                    "this_month": used(u.this_month),
                });
            }
            out
        }),
        "uptime" => f.uptime_secs.map(|s| json!({ "uptime_secs": s })),
        "tools" => (!f.installed.is_empty()).then(|| {
            let found: Vec<&str> = KNOWN_PROGRAMS
                .iter()
                .copied()
                .filter(|p| f.installed.iter().any(|i| i == p))
                .collect();
            json!({ "installed": found })
        }),
        "attached" => f.attached.as_ref().map(|a| {
            // Port names and model codes are held to fixed shapes (`registry::sanitize`). No
            // adb server running is `null`, not an empty list.
            json!({ "serial_ports": a.serial_ports, "android": a.android })
        }),
        _ => None,
    }
}

/// The key a group has in `MachineFacts::parts_at`.
fn part_key(group: &str) -> &str {
    match group {
        "storage" => "disks",
        "data" => "data_use",
        _ => group,
    }
}

/// The three platform words a reader may show.
fn platform_word(p: &str) -> Option<&'static str> {
    ["macos", "linux", "android"].into_iter().find(|w| *w == p)
}

/// A name as it is compared: lowercase letters and digits only.
fn plain(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The machine a caller means by `want`: the exact id, else the one machine whose id or name holds
/// the words (`note 10` finds `phone-note-10`). Two matches is no match: the caller is shown the
/// known names and says which.
pub fn resolve<'a>(all: &'a [Machine], want: &str) -> Result<&'a Machine, Vec<&'a Machine>> {
    if let Some(m) = all.iter().find(|m| m.id == want) {
        return Ok(m);
    }
    let w = plain(want);
    if w.is_empty() {
        return Err(Vec::new());
    }
    let exact: Vec<&Machine> = all
        .iter()
        .filter(|m| plain(&m.id) == w || plain(&m.name) == w)
        .collect();
    if let [m] = exact.as_slice() {
        return Ok(m);
    }
    let holds: Vec<&Machine> = all
        .iter()
        .filter(|m| plain(&m.id).contains(&w) || plain(&m.name).contains(&w))
        .collect();
    match holds.as_slice() {
        [m] => Ok(m),
        _ => Err(holds),
    }
}

fn resolves_to(all: &[Machine], want: Option<&str>, m: &Machine) -> bool {
    want.is_some_and(|w| resolve(all, w).is_ok_and(|r| r.id == m.id))
}

/// One machine's answer: its status, then each asked group with its age and where it came from.
pub fn machine_answer(
    m: &Machine,
    groups: &[&str],
    now: i64,
    source: &str,
    coalesced: bool,
) -> Value {
    let (status, why, next_step) = registry::status(m, now, None);
    let facts: Option<MachineFacts> = m
        .facts
        .as_deref()
        .and_then(|j| serde_json::from_str(j).ok());
    let mut out = json!({
        "host": m.id,
        "kind": m.kind,
        "status": status.word(),
        "why": why,
        "next_step": next_step,
        "source": source,
        "coalesced": coalesced,
        "last_seen": m.last_seen,
    });
    let Some(f) = facts else {
        return out;
    };
    out["platform"] = json!(platform_word(&f.platform));
    out["measured_by"] = json!(f.measured_by);
    for g in groups {
        out[*g] = match group_value(&f, g) {
            Some(mut v) => {
                // A part the phone's app measured on its own clock carries its own time.
                let at = f.parts_at.get(part_key(g)).copied().or(m.facts_at);
                v["as_of"] = json!(at);
                v["age_s"] = json!(at.map(|t| (now - t).max(0)));
                v
            }
            None => json!({ "why": "not_reported" }),
        };
    }
    out
}

/// One line per machine, for "how is everything".
fn summary_line(m: &Machine, groups: &[&str], now: i64) -> Value {
    let (status, _, _) = registry::status(m, now, None);
    let f: Option<MachineFacts> = m
        .facts
        .as_deref()
        .and_then(|j| serde_json::from_str(j).ok());
    let mut line = json!({
        "host": m.id,
        "kind": m.kind,
        "status": status.word(),
        "battery_percent": f.as_ref().and_then(|f| f.power.as_ref()).and_then(|p| p.battery_percent),
        "on_charger": f.as_ref().and_then(|f| f.power.as_ref()).and_then(|p| p.on_charger),
        "free_disk_gb": f.as_ref().and_then(MachineFacts::best_free_gib).map(|g| (g * 10.0).round() / 10.0),
        "age_s": m.facts_at.map(|t| (now - t).max(0)),
    });
    // "Which computer has the board" in one call: only when asked for, so an outside caller's
    // approval covers it.
    if groups.contains(&"attached")
        && let Some(a) = f.as_ref().and_then(|f| f.attached.as_ref())
    {
        line["attached"] = json!({ "serial_ports": a.serial_ports, "android": a.android });
    }
    line
}

/// Whether the machine's last look is recent enough to answer a `fresh` ask without a new one.
pub fn coalesced(m: &Machine, now: i64) -> bool {
    m.checked_at
        .is_some_and(|t| (now - t).max(0) < COALESCE_SECS)
}

/// The arguments, checked.
#[derive(Debug, PartialEq)]
pub struct Ask {
    pub host: Option<String>,
    pub groups: Vec<&'static str>,
    pub fresh: bool,
}

pub fn parse(args: &Value) -> Result<Ask> {
    let host = args
        .get("host")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_string);
    let wanted = arg_str_list(args, "groups");
    let mut groups: Vec<&'static str> = Vec::new();
    for w in &wanted {
        match GROUPS.iter().find(|g| **g == w.as_str()) {
            Some(g) => {
                if !groups.contains(g) {
                    groups.push(g);
                }
            }
            None => bail!("groups are any of {}, not '{w}'", GROUPS.join(", ")),
        }
    }
    if groups.is_empty() {
        groups = SUMMARY.to_vec();
    }
    // Always in the documented order.
    groups.sort_by_key(|g| GROUPS.iter().position(|x| x == g));
    let fresh = args.get("fresh").and_then(Value::as_bool).unwrap_or(false);
    Ok(Ask {
        host,
        groups,
        fresh,
    })
}

/// Answers `ask` from the registry. `hosts` are the machines that can be asked now, used only for
/// `fresh`; `phone_hub` says whether this hub is a phone.
pub fn answer(db: &Database, ask: &Ask, hosts: Vec<Host>, phone_hub: bool) -> Value {
    let now = Utc::now().timestamp();
    let all = registry::listed(db, phone_hub);
    // Ask now the machines that are asked for, can be asked and were not looked at a moment ago.
    let mut source = "cached";
    let mut skipped: Vec<String> = Vec::new();
    if ask.fresh {
        let names: Vec<&str> = match ask.host.as_deref() {
            Some("all") => all.iter().map(|m| m.id.as_str()).collect(),
            Some(n) => vec![resolve(&all, n).map_or(n, |m| m.id.as_str())],
            None => vec![this_device(phone_hub)],
        };
        let to_ask: Vec<Host> = hosts
            .into_iter()
            .filter(|h| names.contains(&h.name()))
            .filter(|h| {
                let recent = all
                    .iter()
                    .find(|m| m.id == h.name())
                    .is_some_and(|m| coalesced(m, now));
                if recent {
                    skipped.push(h.name().to_string());
                }
                !recent
            })
            .collect();
        // The phone itself is not a host: its app is asked to write a report now, and the hub joins it.
        let this_recent = all
            .iter()
            .find(|m| m.id == registry::THIS_DEVICE_ID)
            .is_some_and(|m| coalesced(m, now));
        let this_asked = phone_hub && names.contains(&registry::THIS_DEVICE_ID) && !this_recent;
        if this_asked {
            registry::own_device::ask_app_now();
        } else if phone_hub && names.contains(&registry::THIS_DEVICE_ID) {
            skipped.push(registry::THIS_DEVICE_ID.to_string());
        }
        // A paired phone is asked by the bridge process, which watches for a request file.
        let mut pulled = false;
        for m in &all {
            let asked =
                ask.host.as_deref() == Some("all") || resolves_to(&all, ask.host.as_deref(), m);
            if asked && registry::pulled::is_pulled(m) {
                if coalesced(m, now) {
                    skipped.push(m.id.clone());
                } else {
                    pulled |= registry::pulled::ask_now(db, &m.id);
                }
            }
        }
        if pulled {
            source = "measured_now";
        }
        if !to_ask.is_empty() || this_asked {
            registry::refresh_on(db, to_ask, phone_hub);
            source = "measured_now";
        }
    }
    // Read again: a fresh look changed the registry.
    let now = Utc::now().timestamp();
    let all = registry::listed(db, phone_hub);
    if ask.host.as_deref() == Some("all") {
        return json!({
            "machines": all.iter().take(MAX_MACHINES).map(|m| summary_line(m, &ask.groups, now)).collect::<Vec<_>>(),
            "source": source,
        });
    }
    let id = ask
        .host
        .clone()
        .unwrap_or_else(|| this_device(phone_hub).to_string());
    match resolve(&all, &id) {
        Ok(m) => machine_answer(m, &ask.groups, now, source, skipped.contains(&m.id)),
        Err(several) if !several.is_empty() => json!({
            "status": "ambiguous",
            "host": id,
            "why": "More than one machine matches that name. Say which.",
            "known": several.iter().take(MAX_MACHINES).map(|m| m.id.clone()).collect::<Vec<_>>(),
        }),
        Err(_) => json!({
            "status": "unknown_machine",
            "host": id,
            "why": "HQ has no reading for that machine. Say host: all to list the machines it knows.",
            "known": all.iter().take(MAX_MACHINES).map(|m| m.id.clone()).collect::<Vec<_>>(),
        }),
    }
}

/// Reads how a machine is doing. See the module notes.
pub struct DeviceStateTool {
    db: Arc<Database>,
}

impl DeviceStateTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for DeviceStateTool {
    fn name(&self) -> &str {
        "device_state"
    }
    fn description(&self) -> &str {
        "How a machine is doing and what is plugged into it. host is a name from host_overview (omit for this device; \"all\" for one line each). groups picks any of power, storage, memory, load, thermal, network, data (HQ's own use on a phone), uptime, tools (agent programs), attached (serial boards and Android devices on a computer; ask with host \"all\" to find which has one). Default: power, storage, memory, network. Each group says how old it is or why it is missing; an offline machine shows its last facts labelled offline. fresh asks the machine now."
    }
    fn search_hint(&self) -> Option<&str> {
        Some(
            "How a computer or phone is doing and what is plugged into it. \
             battery power disk memory usb serial board esp32 arduino attached device",
        )
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "host": { "type": "string", "description": "A machine name, or \"all\"" },
                "groups": { "type": "array", "items": { "type": "string", "enum": GROUPS } },
                "fresh": { "type": "boolean", "description": "Ask the machine now" }
            }
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    fn is_read_only(&self) -> bool {
        true
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let mut ask = parse(&args)?;
        let caller = access::classify(&args);
        let db = self.db.clone();
        let phone = registry::on_phone_hub();
        blocking(move || {
            // An outside caller reads only what the owner approved on a card.
            if let access::Caller::Outside(actor) = &caller {
                let all = machines::list(&db).unwrap_or_default();
                match access::authorize(&db, actor, &ask, &all) {
                    access::Decision::Allowed(groups) => ask.groups = groups,
                    access::Decision::Denied(v) => return v,
                }
            }
            // Hosts are only built when a machine is to be asked.
            let hosts = if ask.fresh {
                all_hosts().unwrap_or_default()
            } else {
                Vec::new()
            };
            answer(&db, &ask, hosts, phone)
        })
        .await
    }
}

#[cfg(test)]
mod tests;
