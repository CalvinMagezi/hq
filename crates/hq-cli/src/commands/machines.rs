//! `hq machines`: the machine registry. `list` shows every computer and phone HQ knows with its
//! last typed facts; `look` asks every computer for new facts now; `set` changes what a machine is
//! for (its roles, priority and kind), which a look never overwrites; `forget` removes one.
//! `inventory` and `plan` are the dry run of `hq_core::capability`: they start and send nothing.
//!
//! Read and written on this machine's database. Facts are numbers and program names only.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use hq_core::capability::{self, Advertisement, Plan, Report, Status};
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
    /// What each machine can take now, as JSON (hq.capability.v1). Changes nothing
    Inventory {
        /// A plan file whose `declared` section names each machine's site
        #[arg(long)]
        plan: Option<PathBuf>,
    },
    /// Dry run: where each job in a plan file could go and why not elsewhere. Starts and sends
    /// nothing. A plan that lists its own `devices` replays offline
    Plan {
        /// The plan (hq.placement_plan.v1, see docs/DEVICE_PLACEMENT.md)
        file: PathBuf,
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
    /// Show what could be fixed on a computer: HQ's services, programs HQ started that still run,
    /// and whether it can sleep or restart. It changes nothing: ask HQ in chat to fix it
    Fix {
        /// The computer, as `hq machines list` names it (default: the only one that answers)
        host: Option<String>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove a machine you no longer have
    Forget { id: String },
    /// Who asked how a machine is: every read an outside agent tried, newest first, allowed or not
    Audit {
        /// How many reads to show
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
}

pub fn run(config: &HqConfig, action: MachinesAction) -> Result<()> {
    let mut out = std::io::stdout();
    // A replay reads the file and nothing else, so it runs on a machine with no HQ data.
    if let MachinesAction::Plan { file, json } = &action {
        return plan(config, file, *json, &mut out);
    }
    let db = Database::open(&config.db_path())?;
    match action {
        MachinesAction::List { json } => show(&db, json, &mut out),
        MachinesAction::Plan { .. } => unreachable!("answered above"),
        MachinesAction::Inventory { plan } => {
            let declared = match plan {
                Some(file) => read_plan(&file)?.declared,
                None => Default::default(),
            };
            let mut ads = advertisements(&db, chrono::Utc::now().timestamp())?;
            for ad in &mut ads {
                ad.site_id = declared.get(&ad.node_id).and_then(|d| d.site_id.clone());
            }
            writeln!(out, "{}", serde_json::to_string_pretty(&ads)?)?;
            Ok(())
        }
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
                None => hq_tools::host_ready::only_reachable_host()?,
            };
            let reply = hq_tools::host_clean::look(&host)?;
            if json {
                writeln!(out, "{}", serde_json::to_string_pretty(&reply)?)?;
            } else {
                render_clean(&reply, &mut out)?;
            }
            Ok(())
        }
        MachinesAction::Fix { host, json } => {
            let host = match host {
                Some(name) => hq_tools::agent_host::host(Some(&name))?,
                None => hq_tools::host_ready::only_reachable_host()?,
            };
            let reply = hq_tools::host_fix::look(&host)?;
            if json {
                writeln!(out, "{}", serde_json::to_string_pretty(&reply)?)?;
            } else {
                render_fix(&reply, &mut out)?;
            }
            Ok(())
        }
        MachinesAction::Audit { limit, json } => {
            let rows = hq_db::machine_grants::audit_list(&db, limit.clamp(1, 500))?;
            if json {
                let rows: Vec<Value> = rows
                    .iter()
                    .map(|a| {
                        serde_json::json!({
                            "at": a.at, "actor": a.actor, "machine": a.machine,
                            "groups": a.groups, "fresh": a.fresh, "outcome": a.outcome,
                        })
                    })
                    .collect();
                writeln!(out, "{}", serde_json::to_string_pretty(&rows)?)?;
            } else {
                render_audit(&rows, &mut out)?;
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

fn read_plan(file: &Path) -> Result<Plan> {
    let text = std::fs::read_to_string(file)
        .with_context(|| format!("could not read {}", file.display()))?;
    Plan::parse(&text).with_context(|| format!("{} is not a plan HQ can read", file.display()))
}

/// Every machine HQ knows as an advertisement, from the registry alone: no machine is asked.
fn advertisements(db: &Database, now: i64) -> Result<Vec<Advertisement>> {
    let running = db.with_conn(hq_db::harness_sessions_registry::count_active_by_host)?;
    let phone = hq_tools::machines::on_phone_hub();
    if phone {
        hq_tools::machines::own_device::look(db, now);
    }
    Ok(hq_tools::machines::listed(db, phone)
        .into_iter()
        .map(|m| {
            let facts = m
                .facts
                .as_deref()
                .and_then(|j| serde_json::from_str(j).ok());
            let row = capability::Row {
                answered: m.checked_at.map(|_| m.reachable()),
                running: running
                    .get(&m.id)
                    .map_or(0, |n| u32::try_from(*n).unwrap_or(0)),
                node_id: m.id,
                roles: m.roles,
                last_seen: m.last_seen,
                facts_at: m.facts_at,
            };
            capability::advertise(row, facts.as_ref(), hq_tools::machines::STALE_SECS)
        })
        .collect())
}

fn plan(config: &HqConfig, file: &Path, json: bool, out: &mut impl Write) -> Result<()> {
    let mut plan = read_plan(file)?;
    let (devices, now) = match plan.devices.take() {
        Some(devices) => (
            devices,
            plan.now
                .context("a plan that lists its own devices must say `now`")?,
        ),
        None => {
            let db = Database::open(&config.db_path())?;
            let now = chrono::Utc::now().timestamp();
            let gib = config.agent_host.placement.need_gib();
            plan.compute_free_bytes
                .get_or_insert((gib * f64::from(1u32 << 30)) as u64);
            (advertisements(&db, now)?, now)
        }
    };
    let report = capability::decide(&plan, &devices, now);
    if json {
        writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
    } else {
        render_report(&report, out)?;
    }
    Ok(())
}

fn render_report(report: &Report, out: &mut impl Write) -> Result<()> {
    writeln!(out, "Dry run: nothing was started or sent.")?;
    for d in &report.decisions {
        match (d.status, &d.node_id) {
            (Status::Placed, Some(node)) => writeln!(out, "{}: {node} ({})", d.job, d.why)?,
            _ => writeln!(out, "{}: waits, {}", d.job, d.why)?,
        }
        if let Some(next) = &d.next {
            writeln!(out, "  next: {next}")?;
        }
        for e in &d.excluded {
            let why: Vec<&str> = e.blockers.iter().map(|b| b.reason.as_str()).collect();
            writeln!(out, "  not {}: {}", e.node_id, why.join("; "))?;
        }
    }
    Ok(())
}

fn render_audit(rows: &[hq_db::machine_grants::Audit], out: &mut impl Write) -> Result<()> {
    if rows.is_empty() {
        writeln!(out, "No outside agent has asked how a machine is.")?;
        return Ok(());
    }
    for a in rows {
        let when = super::own_clock_secs(a.at);
        let how = match a.outcome.as_str() {
            "allowed" => "was shown",
            "no_grant" | "not_covered" => "was refused",
            "unknown_machine" => "asked for a machine HQ does not know",
            other => other,
        };
        writeln!(
            out,
            "{when}  {} {how}: {} ({}){}",
            a.actor,
            a.machine,
            a.groups,
            if a.fresh { ", asked it now" } else { "" }
        )?;
    }
    Ok(())
}

fn render_fix(reply: &Value, out: &mut impl Write) -> Result<()> {
    writeln!(out, "{}", reply["summary"].as_str().unwrap_or("?"))?;
    for s in reply["services"].as_array().into_iter().flatten() {
        let why = s["why_not"].as_str().filter(|w| !w.is_empty());
        writeln!(
            out,
            "  {:8} {}{}",
            s["service"].as_str().unwrap_or("?"),
            if s["running"] == true {
                "running"
            } else {
                "DOWN"
            },
            why.map(|w| format!(" (cannot restart it from here: {w})"))
                .unwrap_or_default()
        )?;
    }
    for p in reply["processes_hq_started"]
        .as_array()
        .into_iter()
        .flatten()
    {
        writeln!(
            out,
            "  {:>4}% {:>6} MB  {}  [{}] {}{}",
            p["cpu_percent"].as_f64().unwrap_or(0.0),
            p["memory_mb"].as_u64().unwrap_or(0),
            p["program"].as_str().unwrap_or("?"),
            p["id"].as_str().unwrap_or("?"),
            if p["left_over"] == true {
                "left over "
            } else {
                ""
            },
            p["from"].as_str().unwrap_or("")
        )?;
    }
    let back = match reply["why_not_come_back"]
        .as_str()
        .filter(|w| !w.is_empty())
    {
        Some(why) => format!("would not come back after a restart: {why}"),
        None => "would come back after a restart".into(),
    };
    writeln!(out, "  {back}")?;
    Ok(())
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
    fn the_audit_names_who_asked_what_and_whether_it_was_shown() {
        let row = |outcome: &str| hq_db::machine_grants::Audit {
            at: 1_766_000_000,
            actor: "pr_codex".into(),
            machine: "laptop".into(),
            groups: "power,storage".into(),
            fresh: true,
            outcome: outcome.into(),
        };
        let mut out = Vec::new();
        render_audit(&[row("allowed"), row("no_grant")], &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(
            text.contains("pr_codex was shown: laptop (power,storage), asked it now"),
            "{text}"
        );
        assert!(text.contains("pr_codex was refused"), "{text}");
        let mut none = Vec::new();
        render_audit(&[], &mut none).unwrap();
        assert!(
            String::from_utf8(none)
                .unwrap()
                .contains("No outside agent")
        );
    }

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
    fn a_plan_with_its_own_devices_replays_with_no_database() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("plan.json");
        std::fs::write(
            &file,
            include_str!("../../../hq-core/src/capability/samples/h1-lab-plan.json"),
        )
        .unwrap();
        let mut out = Vec::new();
        plan(&HqConfig::default(), &file, false, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("render-room: node-b ("), "{text}");
        assert!(text.contains("send-model: waits"), "{text}");
        assert!(text.contains("  not node-a: 1.9 MB is left"), "{text}");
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
