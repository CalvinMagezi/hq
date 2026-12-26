//! `host_overview` in `brief` mode: one short row per computer that answers "can work go there, and
//! if not, what would fix it". The full overview is long enough that an outside agent gets it with
//! rows cut out of the middle, so this is the view that always arrives whole.

use serde_json::{Value, json};

use crate::host_builds::{FIRST_MAC_POINTER_BUILD, main_build};

/// Behind by fewer builds than this is ordinary: HQ releases several times a day.
const WORTH_SAYING: u64 = 25;

/// The brief view of a full overview. `state` is whether the reader may see how each machine is
/// doing (disk, power, what is wrong with it); an outside agent may not without the owner's card.
pub(super) fn brief(overview: &Value, hub_version: &str, state: bool) -> Value {
    let none = Vec::new();
    let hosts = overview["hosts"].as_array().unwrap_or(&none);
    let machines = overview["machines"].as_array().unwrap_or(&none);
    let newest = hosts
        .iter()
        .filter_map(|h| h["version"].as_str())
        .chain([hub_version])
        .filter_map(main_build)
        .max();
    let mut rows: Vec<Value> = hosts
        .iter()
        .filter(|h| h["reachability"] != "this_device")
        .map(|h| {
            let name = h["host"].as_str().unwrap_or_default();
            let machine = machines.iter().find(|m| m["id"].as_str() == Some(name));
            row(h, machine, newest, state)
        })
        .collect();
    // The phone HQ runs on has no terminal host, so it is in the machines and not the hosts.
    rows.extend(
        machines
            .iter()
            .filter(|m| m["id"].as_str() == Some(crate::machines::THIS_DEVICE_ID))
            .map(|m| {
                let mut r = json!({
                    "machine": m["name"], "reachable": true, "build": hub_version,
                    "runs_helpers": "no: HQ itself runs here",
                });
                if state {
                    readings(&mut r, m);
                }
                r
            }),
    );
    let mut out = json!({
        "generated_at": overview["generated_at"],
        "hub_build": hub_version,
        "computers": rows,
    });
    if !overview["kept"].is_null() {
        out["kept"] = overview["kept"].clone();
    }
    out
}

fn row(host: &Value, machine: Option<&Value>, newest: Option<u64>, state: bool) -> Value {
    let name = host["host"].as_str().unwrap_or_default();
    let up = host["reachability"] == "reachable";
    let mut needs: Vec<String> = Vec::new();
    let mut out = json!({ "machine": name, "reachable": host["reachability"] == "reachable" });
    if !up {
        out["runs_helpers"] = json!("no: it does not answer");
        if let Some(why) = host["reason"].as_str() {
            needs.push(why.chars().take(120).collect());
        }
        if let Some(step) = machine.and_then(|m| m["next_step"].as_str()) {
            needs.push(step.to_string());
        }
        out["needs"] = json!(needs);
        return out;
    }
    let facts = machine.map(|m| &m["facts"]);
    let version = host["version"].as_str().unwrap_or_default();
    out["build"] = json!(version);
    let installed: Vec<&str> = host["harnesses"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|h| h["installed"] == true)
                .filter_map(|h| h["name"].as_str())
                .collect()
        })
        .unwrap_or_default();
    let sandbox = facts.and_then(|f| f["sandbox"].as_bool());
    out["runs_helpers"] = json!(match sandbox {
        Some(true) => "yes",
        Some(false) => "only with sandbox off, which you approve in HQ's chat",
        None => "not known: this build does not say whether it can sandbox one",
    });
    if sandbox == Some(false) {
        needs.push(
            "No sandbox program here, so outside agents and unattended work cannot start a helper on it."
                .into(),
        );
    }
    out["agents"] = json!(installed);
    out["helpers_open"] = json!(host["agents"].as_array().map_or(0, Vec::len));
    let service = facts.and_then(|f| f["hq"]["service"].as_bool());
    // A build that says whether it updates itself does so however it was started; an older one
    // only under a service manager.
    let itself = facts.and_then(|f| f["hq"]["updates_itself"].as_bool());
    let updates = itself.or(service);
    out["updates_itself"] = match updates {
        Some(yes) => json!(yes),
        None => json!("not known"),
    };
    let build = main_build(version);
    let behind = newest.zip(build).map_or(0, |(n, b)| n.saturating_sub(b));
    if behind > 0 {
        out["builds_behind"] = json!(behind);
    }
    let mac = facts.is_some_and(|f| f["platform"] == "macos");
    if mac && build.is_some_and(|b| b < FIRST_MAC_POINTER_BUILD) {
        needs.push(
            "This Mac's build looks for updates where Mac builds are no longer listed, so it needs one reinstall: host_update check gives the command."
                .into(),
        );
    } else if itself.is_none() && service == Some(false) {
        needs.push(
            "Its host was started by hand on a build that cannot update such a host: it needs one reinstall and a restart. host_update check gives the steps."
                .into(),
        );
    } else if itself == Some(false) {
        needs.push("It cannot update itself: host_update check says why.".into());
    } else if behind >= WORTH_SAYING {
        needs.push(format!(
            "{behind} builds behind: host_update check, then apply."
        ));
    }
    if state && let Some(m) = machine {
        readings(&mut out, m);
        needs.extend(
            m["breaches"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|b| b.as_str().map(str::to_string)),
        );
    }
    if !needs.is_empty() {
        out["needs"] = json!(needs);
    }
    out
}

fn readings(out: &mut Value, machine: &Value) {
    for key in ["free_disk_gb", "battery_percent", "on_charger"] {
        if let Some(v) = machine["facts"].get(key).filter(|v| !v.is_null()) {
            out[key] = v.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overview() -> Value {
        json!({
            "generated_at": "2026-01-01T00:00:00Z",
            "hosts": [
                { "host": "native", "reachability": "this_device" },
                { "host": "old-mac", "reachability": "reachable", "version": "0.9.2-main.1474",
                  "harnesses": [ { "name": "claude-code", "installed": true },
                                 { "name": "codex", "installed": false } ],
                  "agents": [] },
                { "host": "phone-linux", "reachability": "reachable", "version": "0.9.2-main.1650",
                  "harnesses": [], "agents": [ {} ] },
                { "host": "gone", "reachability": "unreachable", "reason": "connection refused" },
            ],
            "machines": [
                { "id": "old-mac", "facts": { "platform": "macos", "free_disk_gb": 200.0 },
                  "breaches": [] },
                { "id": "phone-linux", "breaches": ["battery low"],
                  "facts": { "platform": "linux", "sandbox": false, "hq": { "service": false } } },
                { "id": "gone", "next_step": "Remove it if it is gone for good." },
                { "id": crate::machines::THIS_DEVICE_ID, "name": "this phone",
                  "facts": { "battery_percent": 26 } },
            ],
        })
    }

    fn named<'a>(out: &'a Value, name: &str) -> &'a Value {
        out["computers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["machine"] == name)
            .unwrap()
    }

    #[test]
    fn each_computer_says_whether_work_can_go_there_and_what_would_fix_it() {
        let out = brief(&overview(), "0.9.2-main.1654", true);
        let mac = named(&out, "old-mac");
        assert_eq!(mac["agents"], json!(["claude-code"]));
        assert_eq!(mac["builds_behind"], 180);
        assert!(mac["needs"][0].as_str().unwrap().contains("reinstall"));
        assert_eq!(mac["free_disk_gb"], 200.0);
        let phone = named(&out, "phone-linux");
        assert!(
            phone["runs_helpers"]
                .as_str()
                .unwrap()
                .starts_with("only with")
        );
        assert_eq!(phone["updates_itself"], false);
        assert_eq!(phone["helpers_open"], 1);
        let needs = phone["needs"].to_string();
        assert!(
            needs.contains("one reinstall") && needs.contains("battery low"),
            "{needs}"
        );
        assert_eq!(named(&out, "gone")["reachable"], false);
        assert_eq!(named(&out, "this phone")["battery_percent"], 26);
        assert_eq!(out["computers"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn an_outside_agent_gets_what_can_run_and_not_how_the_machine_is() {
        let out = brief(&overview(), "0.9.2-main.1654", false);
        let text = out.to_string();
        for state in ["free_disk_gb", "battery_percent", "battery low"] {
            assert!(!text.contains(state), "{state} leaked: {text}");
        }
        assert!(text.contains("only with sandbox off"));
    }
}
