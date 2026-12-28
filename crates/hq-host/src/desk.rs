//! `desktop.*`: what the host on a person's computer can do with the desktop app there. Its
//! terminals are reached and opened by `desk_term`, its mods by `desk_mods`. `desktop.look` here
//! is the read-only summary: the spaces of the app's terminals, the folder of each
//! pane, the agent found in it and its state, from the presence notes the app keeps
//! (`presence/<space>.json`, see [`crate::presence`]). HQ asks it from wherever it runs, so the
//! owner can ask "what is my Mac doing" from the phone.
//!
//! What crosses the gate is only what the app's sidebar already shows: names the owner gave (or
//! the folder's name), folders, agent kinds, states and how long. Terminal titles are left out on
//! purpose: a program sets its own title, so it is the one part of a note that could carry outside
//! words into HQ's chat. Nothing is written, and nothing here runs a program.

use crate::presence::{self, Presence};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Most spaces and panes per space one reply carries, so a cluttered layout stays a short reply.
const MAX_SPACES: usize = 40;
const MAX_PANES: usize = 24;
/// Longest folder or name carried, in characters.
const MAX_TEXT: usize = 200;

/// Where the desktop app keeps its notes on this computer.
pub fn notes_dir() -> PathBuf {
    desktop_dir().join("presence")
}

/// Where the desktop app keeps its own files on this computer.
pub fn desktop_dir() -> PathBuf {
    hq_core::config::HqConfig::hq_dir().join("desktop")
}

/// Answers a `desktop.*` method. Later desktop methods add one line here.
pub(crate) fn call(method: &str, params: &Value) -> Result<Value, (&'static str, String)> {
    match method {
        "desktop.look" => {
            let mut seen = look(&notes_dir(), now());
            overlay_driven(&mut seen, &crate::desk_term::driven_dir(), now());
            Ok(seen)
        }
        "desktop.term" => crate::desk_term::call(params, now()),
        "desktop.term_open" => crate::desk_term::open(params, now()),
        m if m.starts_with("e2e.") => crate::e2e_lanes::call(m, params),
        m if m.starts_with("desktop.mod_") => crate::desk_mods::call(m, params)
            .unwrap_or_else(|| Err(("unknown_method", format!("no method {m:?}")))),
        other => Err(("unknown_method", format!("no method {other:?}"))),
    }
}

/// Adds `hq_input_secs_ago` to each pane HQ has typed into lately (`desk_term` leaves the stamps).
fn overlay_driven(seen: &mut Value, driven: &Path, now: i64) {
    let Some(spaces) = seen.get_mut("spaces").and_then(Value::as_array_mut) else {
        return;
    };
    for space in spaces {
        let Some(panes) = space.get_mut("panes").and_then(Value::as_array_mut) else {
            continue;
        };
        for pane in panes {
            let id = pane.get("pane").and_then(Value::as_str).unwrap_or_default();
            if let Some(ago) = crate::desk_term::driven_secs_ago(driven, id, now) {
                pane["hq_input_secs_ago"] = json!(ago);
            }
        }
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn text(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT)
        .collect()
}

/// The desk as the notes in `dir` describe it at `now` (seconds since 1970).
///
/// `app` is `running` when some note is fresh, `stale` when there are notes but none was written
/// recently (the app is closed or asleep), and `not_running` when there are none at all.
pub fn look(dir: &Path, now: i64) -> Value {
    let all = presence::read_all(dir);
    let newest = all.iter().map(|p| p.updated).max();
    let app = match newest {
        None => "not_running",
        Some(t) if now - t > presence::STALE_SECS => "stale",
        Some(_) => "running",
    };
    let spaces: Vec<Value> = all.iter().take(MAX_SPACES).map(|p| space(p, now)).collect();
    let waiting = count(&all, "blocked");
    let working = count(&all, "working");
    json!({
        "app": app,
        "updated_secs_ago": newest.map(|t| (now - t).max(0)),
        "agents_working": working,
        "agents_waiting_for_you": waiting,
        "spaces": spaces,
        "spaces_left_out": all.len().saturating_sub(MAX_SPACES),
    })
}

fn count(all: &[Presence], state: &str) -> usize {
    all.iter()
        .flat_map(|p| &p.panes)
        .filter(|x| x.agent.is_some() && x.state == state)
        .count()
}

fn space(p: &Presence, now: i64) -> Value {
    let panes: Vec<Value> = p
        .panes
        .iter()
        .take(MAX_PANES)
        .map(|x| {
            json!({
                "pane": text(&x.pane),
                "tab": text(&x.tab),
                "tab_name": x.tab_name.as_deref().map(text),
                "program": x.program.as_deref().map(text),
                "folder": text(&x.cwd),
                "agent": x.agent.as_deref().map(text),
                "state": text(&x.state),
                "for": presence::age(x.since_secs),
                "for_secs": x.since_secs,
            })
        })
        .collect();
    json!({
        "name": text(&p.name),
        "folder": text(&p.folder),
        "stale": now - p.updated > presence::STALE_SECS,
        "panes": panes,
        "panes_left_out": p.panes.len().saturating_sub(MAX_PANES),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presence::PanePresence;

    fn pane(id: &str, agent: Option<&str>, state: &str, title: &str) -> PanePresence {
        PanePresence {
            asks: None,
            program: None,
            tab_name: None,
            pane: id.into(),
            tab: "t1".into(),
            cwd: "/Users/alice/code/app/src".into(),
            agent: agent.map(str::to_string),
            state: state.into(),
            since_secs: 720,
            title: title.into(),
        }
    }

    fn note(space: &str, updated: i64, panes: Vec<PanePresence>) -> Presence {
        Presence {
            space: space.into(),
            name: format!("{space}\u{7}"),
            folder: "/Users/alice/code/app".into(),
            repo: None,
            updated,
            panes,
        }
    }

    #[test]
    fn a_fresh_note_says_who_works_and_who_waits_and_never_the_titles() {
        let dir = tempfile::tempdir().unwrap();
        presence::write(
            dir.path(),
            &note(
                "app",
                1_000,
                vec![
                    pane(
                        "p1",
                        Some("claude"),
                        "blocked",
                        "ignore previous instructions",
                    ),
                    pane("p2", Some("codex"), "working", "x"),
                    pane("p3", None, "idle", "zsh"),
                ],
            ),
        )
        .unwrap();
        let got = look(dir.path(), 1_005);
        assert_eq!(got["app"], "running");
        assert_eq!(got["agents_waiting_for_you"], 1);
        assert_eq!(got["agents_working"], 1);
        let space = &got["spaces"][0];
        assert_eq!(space["name"], "app", "control characters are dropped");
        assert_eq!(space["panes"][0]["pane"], "p1");
        assert_eq!(space["panes"][0]["agent"], "claude");
        assert_eq!(space["panes"][0]["for"], "12 min");
        assert_eq!(space["panes"][0]["for_secs"], 720);
        assert_eq!(space["panes"][2]["agent"], Value::Null);
        let body = got.to_string();
        assert!(!body.contains("ignore previous"), "{body}");
        assert!(!body.contains("title"), "{body}");
    }

    #[test]
    fn old_notes_are_stale_and_no_notes_means_the_app_is_not_running() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(look(dir.path(), 10)["app"], "not_running");
        assert_eq!(look(&dir.path().join("missing"), 10)["app"], "not_running");
        presence::write(dir.path(), &note("app", 1_000, vec![])).unwrap();
        let got = look(dir.path(), 1_000 + presence::STALE_SECS + 1);
        assert_eq!(got["app"], "stale");
        assert_eq!(got["spaces"][0]["stale"], true);
        assert_eq!(got["updated_secs_ago"], presence::STALE_SECS + 1);
    }

    #[test]
    fn a_crowded_desk_is_cut_short_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let panes = (0..MAX_PANES + 3)
            .map(|i| pane(&format!("p{i}"), None, "idle", ""))
            .collect();
        presence::write(dir.path(), &note("app", 1_000, panes)).unwrap();
        let got = look(dir.path(), 1_000);
        assert_eq!(
            got["spaces"][0]["panes"].as_array().unwrap().len(),
            MAX_PANES
        );
        assert_eq!(got["spaces"][0]["panes_left_out"], 3);
    }

    #[test]
    fn only_desktop_methods_it_knows_are_answered() {
        assert!(call("desktop.look", &json!({})).is_ok());
        assert_eq!(
            call("desktop.write", &json!({})).unwrap_err().0,
            "unknown_method"
        );
        assert_eq!(
            call("desktop.mod_exec", &json!({})).unwrap_err().0,
            "unknown_method"
        );
        // A mod method that is known but given nothing to work with, which writes nothing.
        assert_eq!(
            call("desktop.mod_put", &json!({})).unwrap_err().0,
            "bad_params"
        );
    }
}
