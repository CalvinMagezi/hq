//! The owner's own terminals from another of their devices: the web app's Terminals page, on a
//! tablet or a phone. This is the owner at the keyboard, so there is no card and no grant, and it
//! is no tool: nothing an agent can call reaches it (`hq-web` serves it to the signed-in owner and
//! refuses it while HQ is working a screen).
//!
//! A computer has two places terminals live: the desktop app's (`<computer>:desk`, the tabs the
//! owner works in) and its own host (helpers, and shells opened there).

use anyhow::Result;
use serde_json::{Value, json};

use super::rows::{Floors, Row};
use super::{MAX_WHY_CHARS, nonce};
use crate::agent_host::{self, AgentInfo, DESK_SUFFIX, Host};
use crate::computer_screen::one_line;
use hq_core::redact::redact_secrets;

/// Characters of a random name a new terminal gets.
const NAME_CHARS: usize = 10;

/// Every computer HQ knows, by name.
pub fn computers() -> Result<Vec<String>> {
    Ok(agent_host::all_hosts()?
        .iter()
        .map(|h| h.name().to_string())
        .collect())
}

/// The computer itself, or its desktop app's terminals.
pub fn on(computer: &str, desk: bool) -> Result<Host> {
    let base = computer.trim_end_matches(DESK_SUFFIX);
    let name = if desk {
        format!("{base}{DESK_SUFFIX}")
    } else {
        base.to_string()
    };
    agent_host::host(Some(&name))
}

/// The terminals of one computer, the desktop app's first.
pub fn list(computer: &str) -> Value {
    match (on(computer, false), on(computer, true)) {
        (Ok(machine), Ok(desk)) => listed(computer, &machine, &desk),
        (Err(e), _) | (_, Err(e)) => silent(computer, &format!("{e:#}")),
    }
}

fn silent(computer: &str, why: &str) -> Value {
    json!({
        "host": computer,
        "reachable": false,
        "note": one_line(&redact_secrets(why), MAX_WHY_CHARS),
        "terminals": [],
    })
}

fn listed(computer: &str, machine: &Host, desk: &Host) -> Value {
    let own = match machine.agents() {
        Ok(panes) => panes,
        Err(e) => return silent(computer, &e.to_string()),
    };
    // A computer with no desktop app answers for itself only.
    let tabs = desk.agents().unwrap_or_default();
    let floors = Floors::read(&machine.desk().unwrap_or_default());
    let none = Floors::default();
    let row = |info: &AgentInfo, floors: &Floors, on_desk: bool| {
        let mut row = Row::new(computer, info, floors).json(true);
        if let Some(fields) = row.as_object_mut() {
            fields.remove("allowed");
            fields.remove("id");
            fields.insert("desk".into(), Value::Bool(on_desk));
        }
        row
    };
    // An ACP agent is driven by messages and has no screen to draw.
    let drawn = |i: &&AgentInfo| !i.exited && i.acp.is_none();
    let terminals: Vec<Value> = tabs
        .iter()
        .filter(drawn)
        .map(|i| row(i, &floors, true))
        .chain(own.iter().filter(drawn).map(|i| row(i, &none, false)))
        .collect();
    json!({ "host": computer, "reachable": true, "terminals": terminals })
}

/// A new terminal of the owner's on `computer`, in `folder` (the home folder when `None`): a tab
/// of the desktop app where its terminals are running, else a shell of the computer's host.
pub fn open(computer: &str, folder: Option<&str>) -> Result<Value> {
    opened(&on(computer, false)?, folder)
}

fn opened(machine: &Host, folder: Option<&str>) -> Result<Value> {
    let suffix = &nonce()[..NAME_CHARS];
    let tab = format!("{}{suffix}", hq_host::DESK_OPENED_PREFIX);
    if let Ok(cwd) = machine.desk_open(&tab, folder, false) {
        return Ok(json!({ "pane": tab, "desk": true, "folder": cwd }));
    }
    let shell = format!("{}{suffix}", hq_host::TERMINAL_PREFIX);
    let cwd = machine.terminal_open(&shell, folder)?;
    Ok(json!({ "pane": shell, "desk": false, "folder": cwd }))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::agent_host::test_computer::Computer;

    #[test]
    fn both_places_a_computer_keeps_terminals_are_listed_and_followed() {
        let machine = Computer::start();
        let desk = Computer::desktop();
        desk.shell("t1", desk.path());
        let listed = listed("laptop", &machine.host(), &desk.host());
        assert_eq!(listed["reachable"], true);
        let rows = listed["terminals"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{listed}");
        assert_eq!(rows[0]["pane"], "t1");
        assert_eq!(rows[0]["desk"], true);
        assert!(rows[0].get("allowed").is_none());

        let first = desk
            .host()
            .owner_terminal("agent.follow", json!({ "name": "t1" }))
            .unwrap();
        assert!(first["paint"].is_object(), "{first}");
        let other = desk
            .host()
            .owner_terminal("agent.kill", json!({ "name": "t1" }));
        assert!(other.is_err(), "only draws, types and sizes");
    }

    #[test]
    fn a_computer_with_no_desktop_app_gets_a_shell_of_its_host() {
        let machine = Computer::start();
        let made = opened(&machine.host(), None).unwrap();
        assert_eq!(made["desk"], false);
        let pane = made["pane"].as_str().unwrap();
        assert!(pane.starts_with(hq_host::TERMINAL_PREFIX));
        let reply = machine
            .host()
            .owner_terminal("agent.follow", json!({ "name": pane }))
            .unwrap();
        assert!(reply["paint"].is_object());
    }
}
