//! `hq machines`: the machine registry. `list` shows every computer and phone HQ knows with its
//! last typed facts; `look` asks every computer for new facts now; `set` changes what a machine is
//! for (its roles, priority and kind), which a look never overwrites; `forget` removes one.
//!
//! Read and written on this machine's database. Facts are numbers and program names only.

use std::io::Write;

use anyhow::{Result, bail};
use clap::Subcommand;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::machines as registry;
use serde_json::Value;

#[derive(Subcommand)]
pub enum MachinesAction {
    /// List every machine with what it last reported
    List {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Ask every computer for its facts now, then list
    Look {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Change what a machine is for. Only the options you give are changed
    Set {
        /// The machine's id (see `hq machines list`)
        id: String,
        /// Its roles, comma separated: leader_candidate, voter, standby, helper_host,
        /// blind_store, model_worker, device_agent (an empty value clears them)
        #[arg(long)]
        roles: Option<String>,
        /// Lower is chosen first among machines with the same role
        #[arg(long)]
        priority: Option<i64>,
        /// phone, laptop, desktop, vps or unknown
        #[arg(long)]
        kind: Option<String>,
    },
    /// Show what could be given back on a computer's disk and what getting it back costs. It
    /// removes nothing: ask HQ in chat to clean it, which asks you once
    Clean {
        /// The computer, as `hq machines list` names it (default: the only one that answers)
        host: Option<String>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove a machine you no longer have
    Forget { id: String },
}

pub fn run(config: &HqConfig, action: MachinesAction) -> Result<()> {
    let db = Database::open(&config.db_path())?;
    let mut out = std::io::stdout();
    match action {
        MachinesAction::List { json } => show(&db, json, &mut out),
        MachinesAction::Look { json } => {
            let hosts = hq_tools::agent_host::all_hosts()?;
            hq_tools::machines::refresh(&db, hosts);
            show(&db, json, &mut out)
        }
        MachinesAction::Set {
            id,
            roles,
            priority,
            kind,
        } => {
            if roles.is_none() && priority.is_none() && kind.is_none() {
                bail!("nothing to change: give --roles, --priority or --kind");
            }
            if registry::get(&db, &id)?.is_none() {
                bail!("no machine '{id}' (see `hq machines list`)");
            }
            if let Some(roles) = roles {
                let roles: Vec<String> = roles
                    .split(',')
                    .map(|r| r.trim().to_string())
                    .filter(|r| !r.is_empty())
                    .collect();
                registry::set_roles(&db, &id, &roles)?;
            }
            if let Some(priority) = priority {
                registry::set_priority(&db, &id, priority)?;
            }
            if let Some(kind) = kind {
                registry::set_kind(&db, &id, &kind)?;
            }
            show(&db, false, &mut out)
        }
        MachinesAction::Clean { host, json } => {
            let host = match host {
                Some(name) => hq_tools::agent_host::host(Some(&name))?,
                None => hq_tools::helper_setup::only_reachable_host()?,
            };
            let reply = hq_tools::host_clean::look(&host)?;
            if json {
                writeln!(out, "{}", serde_json::to_string_pretty(&reply)?)?;
            } else {
                render_clean(&reply, &mut out)?;
            }
            Ok(())
        }
        MachinesAction::Forget { id } => {
            if registry::forget(&db, &id)? {
                writeln!(out, "Forgot {id}.")?;
            } else {
                bail!("no machine '{id}'");
            }
            Ok(())
        }
    }
}

fn render_clean(reply: &Value, out: &mut impl Write) -> Result<()> {
    let host = reply["host"].as_str().unwrap_or("?");
    match reply["free_gb"].as_f64() {
        Some(free) => writeln!(
            out,
            "{host}: {free:.1} GB free (it keeps {:.0} GB). Could give back {}.",
            reply["target_free_gb"].as_f64().unwrap_or(0.0),
            reply["can_give_back"].as_str().unwrap_or("nothing")
        )?,
        None => writeln!(out, "{host}: free space unknown.")?,
    }
    for item in reply["items"].as_array().into_iter().flatten() {
        writeln!(
            out,
            "  {:>12}  {}  [{}] ({})",
            item["size"].as_str().unwrap_or("?"),
            item["what"].as_str().unwrap_or("?"),
            item["id"].as_str().unwrap_or("?"),
            match item["getting_it_back_costs"].as_str() {
                Some("download") => "downloaded again, uses data",
                _ => "made again by compiling",
            }
        )?;
    }
    for kept in reply["kept"].as_array().into_iter().flatten() {
        writeln!(
            out,
            "  kept: {} ({})",
            kept["id"].as_str().unwrap_or("?"),
            kept["why"].as_str().unwrap_or("?")
        )?;
    }
    writeln!(out, "{}", reply["next"].as_str().unwrap_or(""))?;
    writeln!(
        out,
        "This removed nothing. To clean, ask HQ in chat: it lists what goes and asks once."
    )?;
    Ok(())
}

fn show(db: &Database, json: bool, out: &mut impl Write) -> Result<()> {
    let views = hq_tools::machines::views(db, chrono::Utc::now().timestamp());
    if json {
        writeln!(out, "{}", serde_json::to_string_pretty(&views)?)?;
    } else {
        render(&views, out)?;
    }
    Ok(())
}

fn render(views: &[Value], out: &mut impl Write) -> Result<()> {
    if views.is_empty() {
        writeln!(
            out,
            "No machines yet. The daemon asks every computer for its facts every ten minutes."
        )?;
        return Ok(());
    }
    for v in views {
        let roles = v["roles"]
            .as_array()
            .map(|r| {
                r.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| "no roles".into());
        let state = match (v["reachable"].as_bool(), v["facts_stale"].as_bool()) {
            (Some(true), Some(false)) => "answering",
            (Some(true), _) => "answering, facts old",
            _ => "not answering",
        };
        writeln!(
            out,
            "{} ({}, {}) {}: {}, priority {}",
            v["id"].as_str().unwrap_or("?"),
            v["name"].as_str().unwrap_or("?"),
            v["kind"].as_str().unwrap_or("unknown"),
            state,
            roles,
            v["priority"]
        )?;
        let f = &v["facts"];
        let mut bits = Vec::new();
        if let Some(g) = f["free_disk_gb"].as_f64() {
            bits.push(format!("{g:.1} GB free"));
        }
        if let Some(b) = f["battery_percent"].as_u64() {
            let charger = match f["on_charger"].as_bool() {
                Some(true) => ", charging",
                Some(false) => ", on battery",
                None => "",
            };
            bits.push(format!("battery {b}%{charger}"));
        }
        if let Some(k) = f["network"]["kind"].as_str() {
            bits.push(format!("network {k}"));
        }
        if let Some(s) = f["uptime_secs"].as_u64() {
            bits.push(format!("up {}h", s / 3600));
        }
        if !bits.is_empty() {
            writeln!(out, "  {}", bits.join(" · "))?;
        }
        for b in v["breaches"].as_array().into_iter().flatten() {
            if let Some(t) = b.as_str() {
                writeln!(out, "  ! {t}")?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_machine_prints_its_state_roles_facts_and_breaches_in_plain_words() {
        let v = json!([{
            "id": "native", "name": "native", "kind": "laptop", "roles": ["voter"], "priority": 10,
            "reachable": true, "facts_stale": false,
            "breaches": ["Only 9.0 GB of disk left."],
            "facts": {"free_disk_gb": 9.0, "battery_percent": 80, "on_charger": true,
                      "network": {"kind": "wifi"}, "uptime_secs": 7300}
        }]);
        let mut out = Vec::new();
        render(v.as_array().unwrap(), &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("native (native, laptop) answering: voter, priority 10"));
        assert!(text.contains("9.0 GB free · battery 80%, charging · network wifi · up 2h"));
        assert!(text.contains("! Only 9.0 GB of disk left."));
    }

    #[test]
    fn nothing_known_says_how_machines_appear() {
        let mut out = Vec::new();
        render(&[], &mut out).unwrap();
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("every ten minutes")
        );
    }
}
