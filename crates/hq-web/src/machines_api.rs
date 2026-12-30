//! `GET /api/machines`: every machine HQ knows, with what each one is and how it is doing, for the
//! owner's Settings. It reads the machine registry (the ten minute look in `hq_tools::machines`)
//! and the paired computers, so it answers at once and asks no machine anything.
//!
//! This is an owner's view: it carries each machine's own words for its system and hardware
//! (`Specs`), which `device_state` and `host_overview` deliberately keep from a model.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::extract::State;
use axum::response::IntoResponse;
use hq_core::config::{HqConfig, NATIVE_HOST};
use hq_core::machine_facts::{MachineFacts, NetworkKind};
use hq_db::Database;
use hq_db::machines::Machine;
use hq_tools::agent_host::bridge_hosts;
use hq_tools::machines as registry;
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;

/// A row for a computer HQ is paired with but has not looked at yet.
const UNCHECKED: &str = "unchecked";

/// The computers HQ can start work on: configured by hand or made by pairing. The built-in host is
/// not one of them.
pub(crate) fn computer_names(config: &HqConfig, db: &Database) -> Vec<String> {
    let setups = hq_db::bridge_setup::list(db).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "could not read the paired computers");
        Vec::new()
    });
    bridge_hosts::merged(config.agent_host.clone(), &bridge_hosts::from_rows(&setups))
        .hosts
        .into_keys()
        .filter(|name| name != NATIVE_HOST)
        .collect()
}

struct Here<'a> {
    /// The registry id of the machine this HQ runs on.
    id: &'a str,
    version: &'a str,
    phone: bool,
}

fn network_word(kind: NetworkKind) -> Option<&'static str> {
    match kind {
        NetworkKind::Wifi => Some("wifi"),
        NetworkKind::Ethernet => Some("ethernet"),
        NetworkKind::Cellular => Some("cellular"),
        NetworkKind::Unknown => None,
    }
}

/// The facts of one machine as the screen shows them. Anything a machine did not say is left out.
fn facts_fields(row: &mut Value, f: &MachineFacts) {
    let specs = f.specs.clone().unwrap_or_default();
    row["platform"] = json!(f.platform);
    row["os"] = json!(specs.os);
    row["model"] = json!(specs.model);
    row["chip"] = json!(specs.chip);
    row["arch"] = json!(specs.arch);
    row["memory_bytes"] = json!(specs.memory_bytes);
    row["cpus"] = json!((f.cpus > 0).then_some(f.cpus));
    // The roomiest volume, so a Mac's system volumes are not counted over again.
    if let Some(disk) = f.disks.iter().max_by_key(|d| d.free_bytes) {
        row["disk_free_bytes"] = json!(disk.free_bytes);
        row["disk_total_bytes"] = json!(disk.total_bytes);
    }
    if let Some(p) = &f.power {
        row["battery_percent"] = json!(p.battery_percent);
        row["on_charger"] = json!(p.on_charger);
    }
    row["memory_free_percent"] = json!(f.memory.as_ref().and_then(|m| m.free_percent));
    row["network"] = json!(f.network.as_ref().and_then(|n| network_word(n.kind)));
    row["uptime_secs"] = json!(f.uptime_secs);
    row["programs"] = json!(f.installed);
    if let Some(hq) = &f.hq {
        row["version"] = json!(hq.version);
        row["agents_working"] = json!(hq.agents_working);
    }
}

fn machine_row(id: &str, m: Option<&Machine>, here: &Here<'_>, now: i64) -> Value {
    let this_hq = id == here.id;
    let status = m.map_or(UNCHECKED, |m| registry::status(m, now, None).0.word());
    let mut row = json!({
        "id": id,
        "name": m.map_or(id, |m| m.name.as_str()),
        "kind": m.map_or("unknown", |m| m.kind.as_str()),
        "this_hq": this_hq,
        "status": status,
        "last_seen": m.and_then(|m| m.last_seen),
        "facts_at": m.and_then(|m| m.facts_at),
        "problems": [],
    });
    if let Some(m) = m {
        row["problems"] = json!(
            registry::stored_breaches(m)
                .iter()
                .map(|b| b.text.clone())
                .collect::<Vec<_>>()
        );
        if let Some(f) = m
            .facts
            .as_deref()
            .and_then(|j| serde_json::from_str::<MachineFacts>(j).ok())
        {
            facts_fields(&mut row, &f);
        }
    }
    // The hub's own build is known here; a phone's report does not carry it.
    if this_hq {
        row["version"] = json!(here.version);
    }
    row
}

/// Every machine: the one HQ runs on first, then those answering, then the rest, each group by
/// name. `computers` are the hosts, so one paired a minute ago is listed before its first look.
fn machine_rows(
    known: &[Machine],
    computers: &[String],
    default_host: &str,
    here: &Here<'_>,
    now: i64,
) -> Vec<Value> {
    let by_id: BTreeMap<&str, &Machine> = known.iter().map(|m| (m.id.as_str(), m)).collect();
    let mut ids: BTreeSet<&str> = by_id.keys().copied().collect();
    ids.extend(computers.iter().map(String::as_str));
    ids.insert(here.id);
    // A phone runs no built-in terminal host: its own row is `this-device`.
    if here.phone {
        ids.remove(NATIVE_HOST);
    }
    let mut rows: Vec<Value> = ids
        .into_iter()
        .map(|id| {
            let mut row = machine_row(id, by_id.get(id).copied(), here, now);
            row["default"] = json!(id == default_host);
            row
        })
        .collect();
    rows.sort_by_key(|r| {
        let silent = !matches!(r["status"].as_str(), Some("ok" | "stale" | "unsupported"));
        (
            r["this_hq"] != true,
            silent,
            r["name"].as_str().unwrap_or_default().to_lowercase(),
        )
    });
    rows
}

pub(crate) async fn machines_handler(
    State(state): State<Arc<WsState>>,
) -> Result<impl IntoResponse, ApiError> {
    let db = state.db.clone();
    let view = tokio::task::spawn_blocking(move || -> anyhow::Result<Value> {
        let config = HqConfig::load()?;
        let phone = registry::on_phone_hub();
        let here = Here {
            id: hq_tools::device_state::this_device(phone),
            version: hq_core::build_info::version(),
            phone,
        };
        let now = chrono::Utc::now().timestamp();
        let machines = machine_rows(
            &registry::listed(&db, phone),
            &computer_names(&config, &db),
            &config.agent_host.default_host,
            &here,
            now,
        );
        Ok(json!({ "machines": machines, "now": now }))
    })
    .await
    .map_err(|e| ApiError::internal(format!("machines task failed: {e}")))?
    .map_err(|e| ApiError::internal(format!("could not list the machines: {e}")))?;
    Ok(axum::Json(view))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::machine_facts::{Disk, Specs};

    const NOW: i64 = 1_800_000_000;
    const HERE: Here<'static> = Here {
        id: "this-device",
        version: "1.0.0",
        phone: true,
    };

    fn machine(id: &str, last_seen: Option<i64>, facts: Option<MachineFacts>) -> Machine {
        Machine {
            id: id.into(),
            name: id.into(),
            kind: "laptop".into(),
            roles: Vec::new(),
            priority: 0,
            facts: facts.as_ref().map(|f| serde_json::to_string(f).unwrap()),
            facts_at: facts.as_ref().map(|_| NOW - 60),
            breaches: "[]".into(),
            checked_at: Some(NOW - 60),
            last_seen,
            created_at: NOW - 1000,
        }
    }

    fn facts() -> MachineFacts {
        MachineFacts {
            platform: "linux".into(),
            cpus: 8,
            disks: vec![
                Disk {
                    mount: "/boot".into(),
                    total_bytes: 10,
                    free_bytes: 1,
                },
                Disk {
                    mount: "/".into(),
                    total_bytes: 500,
                    free_bytes: 200,
                },
            ],
            specs: Some(Specs {
                os: Some("Ubuntu 24.04 LTS".into()),
                memory_bytes: Some(8_000),
                ..Specs::default()
            }),
            ..MachineFacts::default()
        }
    }

    #[test]
    fn every_machine_is_listed_with_this_one_first_and_silent_ones_last() {
        let known = [
            machine("old-pairing", None, None),
            machine("laptop", Some(NOW - 60), Some(facts())),
            machine("this-device", Some(NOW - 60), Some(facts())),
        ];
        let computers = [
            "laptop".to_string(),
            "new-pc".to_string(),
            "old-pairing".to_string(),
        ];
        let rows = machine_rows(&known, &computers, "laptop", &HERE, NOW);
        let seen: Vec<(&str, &str)> = rows
            .iter()
            .map(|r| (r["id"].as_str().unwrap(), r["status"].as_str().unwrap()))
            .collect();
        assert_eq!(
            seen,
            [
                ("this-device", "ok"),
                ("laptop", "ok"),
                ("new-pc", "unchecked"),
                ("old-pairing", "not_reported"),
            ]
        );
        assert_eq!(rows[0]["version"], "1.0.0");
        assert_eq!(rows[1]["default"], true);
        assert_eq!(rows[1]["os"], "Ubuntu 24.04 LTS");
        assert_eq!(rows[1]["memory_bytes"], 8_000);
        assert_eq!(rows[1]["disk_free_bytes"], 200);
        assert_eq!(rows[1]["disk_total_bytes"], 500);
    }

    #[test]
    fn a_phone_hub_does_not_list_its_built_in_host() {
        let computers = [NATIVE_HOST.to_string()];
        let rows = machine_rows(&[], &computers, "", &HERE, NOW);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], "this-device");
    }
}
