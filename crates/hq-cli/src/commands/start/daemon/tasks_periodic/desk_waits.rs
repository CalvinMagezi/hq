//! An agent in one of the owner's own terminals (Claude Code, Codex and so on, in the desktop
//! app) that has stopped to ask them something and been left for ten minutes reaches Needs you,
//! so a question that waits at the Mac is not lost while they are away from it.
//!
//! Every few minutes, on the session supervisor's tick, each host that has the desktop app is
//! asked what its terminals show (`desktop.look`, read-only, no terminal titles). One Fyi item per
//! waiting pane is raised through `value_items::emit`, so it counts against the daily nudge budget
//! and is dropped, not queued, once the budget is spent. It names the agent kind, the space and the
//! computer, never what the agent printed, and is shown on the owner's own devices only. When the
//! pane stops waiting the item leaves (`hq_db::desk_waits::settle`).

use anyhow::Result;
use hq_core::types::{DESK_WAIT_SOURCE, ValueItem, ValueKind};
use hq_db::Database;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

/// How long an agent must have waited before it is raised.
pub const WAIT_SECS: u64 = 10 * 60;
/// How often the hosts are asked.
const INTERVAL_SECS: i64 = 3 * 60;
/// Longest a space name or agent kind is carried into an item, in characters.
const MAX_TEXT: usize = 60;

static NEXT_AT: AtomicI64 = AtomicI64::new(0);
/// A pass still running (a laptop that is asleep can hold a host call): the next tick skips.
static IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// What one host's desk says about waiting agents.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Looked {
    /// The note is fresh, so the absence of a pane here means it stopped waiting.
    pub answered: bool,
    /// Keys of every pane with an agent waiting for the owner, however long.
    pub live: HashSet<String>,
    /// The ones that have waited at least [`WAIT_SECS`].
    pub raise: Vec<Wait>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Wait {
    pub key: String,
    pub agent: String,
    pub space: String,
    pub secs: u64,
}

fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT)
        .collect()
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Reads one `desktop.look` reply for `host`. Anything that is not a fresh, well-formed note says
/// nothing (`answered` false), so a closed app or an old note never clears or raises anything.
pub fn read_look(host: &str, look: &Value) -> Looked {
    let mut out = Looked::default();
    if look.get("app").and_then(Value::as_str) != Some("running") {
        return out;
    }
    out.answered = true;
    let Some(spaces) = look.get("spaces").and_then(Value::as_array) else {
        return out;
    };
    for space in spaces {
        // A space whose own note is old says nothing about its panes.
        if space.get("stale").and_then(Value::as_bool) != Some(false) {
            if let Some(panes) = space.get("panes").and_then(Value::as_array) {
                for p in panes {
                    if let Some(pane) = p.get("pane").and_then(Value::as_str) {
                        // Not seen as stopped waiting: keep whatever item exists.
                        out.live.insert(hq_db::desk_waits::key(host, pane));
                    }
                }
            }
            continue;
        }
        let name = plain(
            space
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("a space"),
        );
        for p in space
            .get("panes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (Some(pane), Some(agent)) = (
                p.get("pane").and_then(Value::as_str),
                p.get("agent").and_then(Value::as_str),
            ) else {
                continue;
            };
            if p.get("state").and_then(Value::as_str) != Some("blocked") {
                continue;
            }
            let key = hq_db::desk_waits::key(host, pane);
            out.live.insert(key.clone());
            let secs = p.get("for_secs").and_then(Value::as_u64).unwrap_or(0);
            if secs >= WAIT_SECS {
                out.raise.push(Wait {
                    key,
                    agent: capitalised(&plain(agent)),
                    space: name.clone(),
                    secs,
                });
            }
        }
    }
    out
}

/// The item for one waiting agent: kind, space, computer and how long, nothing the agent printed.
pub fn item_for(host: &str, wait: &Wait) -> ValueItem {
    let after = hq_tools::host_run::jobs::took(wait.secs as i64);
    let mut item = ValueItem::new(
        DESK_WAIT_SOURCE,
        ValueKind::Fyi,
        format!(
            "{} in {} has waited {after} for you",
            wait.agent, wait.space
        ),
        format!(
            "It stopped to ask you something in the {} space on {}. Open the desktop app's Terminals to answer it.",
            wait.space,
            plain(host)
        ),
    );
    item.dedup_key = Some(wait.key.clone());
    item
}

/// Asks every host once and raises or settles. Blocking: call it from a blocking thread.
fn pass(db: &Database, hosts: Vec<hq_tools::agent_host::Host>) -> Result<(usize, usize)> {
    let mut answered = HashSet::new();
    let mut live = HashSet::new();
    let mut raised = 0;
    for host in hosts {
        let look = match host.desk() {
            Ok(look) => {
                // It knows the question: any earlier refusal for being too old no longer stands.
                let _ = hq_db::host_builds::clear_refused(db, host.name());
                look
            }
            Err(e) => {
                // A host too old for the desktop look is raised as out of date (`host_builds::behind`).
                if hq_tools::host_builds::behind::is_refusal(&e) {
                    let _ = hq_db::host_builds::note_refused(
                        db,
                        host.name(),
                        chrono::Utc::now().timestamp(),
                    );
                }
                continue;
            }
        };
        let read = read_look(host.name(), &look);
        if !read.answered {
            continue;
        }
        answered.insert(host.name().to_string());
        live.extend(read.live);
        for wait in &read.raise {
            let item = item_for(host.name(), wait);
            hq_db::value_items::emit(db, &item)?;
            raised += 1;
        }
    }
    let settled = hq_db::desk_waits::settle(db, &answered, &live, chrono::Utc::now())?;
    Ok((raised, settled))
}

pub async fn run_desk_waits(db: &Database) -> Result<()> {
    let now = chrono::Utc::now().timestamp();
    if now < NEXT_AT.load(Ordering::Relaxed) || IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    NEXT_AT.store(now + INTERVAL_SECS, Ordering::Relaxed);
    let db = db.clone();
    // Detached on purpose: a host that does not answer holds only this thread, never the tick.
    tokio::task::spawn_blocking(move || {
        match hq_tools::agent_host::all_hosts().map(|hosts| pass(&db, hosts)) {
            Ok(Ok((raised, settled))) if raised > 0 || settled > 0 => {
                tracing::debug!(raised, settled, "desk-waits: pass done")
            }
            Ok(Ok(_)) => {}
            Ok(Err(e)) | Err(e) => tracing::warn!(error = %e, "desk-waits: pass failed"),
        }
        IN_FLIGHT.store(false, Ordering::Release);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn look(app: &str, stale: bool, panes: Value) -> Value {
        json!({ "app": app, "spaces": [{
            "name": "kola\u{7}", "folder": "/Users/alice/kola", "stale": stale, "panes": panes
        }] })
    }

    fn pane(id: &str, agent: Option<&str>, state: &str, secs: u64) -> Value {
        json!({ "pane": id, "agent": agent, "state": state, "for_secs": secs })
    }

    #[test]
    fn only_a_blocked_agent_that_waited_ten_minutes_is_raised() {
        let l = look(
            "running",
            false,
            json!([
                pane("p1", Some("claude"), "blocked", 11 * 60),
                pane("p2", Some("codex"), "blocked", 9 * 60),
                pane("p3", Some("claude"), "working", 3_000),
                pane("p4", None, "blocked", 3_000),
                pane("p5", Some("claude"), "idle", 3_000),
            ]),
        );
        let got = read_look("mac", &l);
        assert!(got.answered);
        assert_eq!(got.raise.len(), 1);
        assert_eq!(got.raise[0].agent, "Claude");
        assert_eq!(got.raise[0].space, "kola");
        assert_eq!(
            got.live,
            HashSet::from([
                hq_db::desk_waits::key("mac", "p1"),
                hq_db::desk_waits::key("mac", "p2"),
            ])
        );
    }

    #[test]
    fn a_closed_app_or_an_old_note_says_nothing() {
        for app in ["stale", "not_running", "unknown"] {
            let got = read_look(
                "mac",
                &look(
                    app,
                    false,
                    json!([pane("p1", Some("claude"), "blocked", 9_999)]),
                ),
            );
            assert_eq!(got, Looked::default(), "{app}");
        }
        let old_space = read_look(
            "mac",
            &look(
                "running",
                true,
                json!([pane("p1", Some("claude"), "blocked", 9_999)]),
            ),
        );
        assert!(old_space.answered);
        assert!(old_space.raise.is_empty());
        assert!(
            old_space
                .live
                .contains(&hq_db::desk_waits::key("mac", "p1")),
            "an old note keeps what was raised, it does not clear it"
        );
    }

    #[test]
    fn the_item_names_agent_space_computer_and_time_and_nothing_else() {
        let wait = Wait {
            key: hq_db::desk_waits::key("mac", "p1"),
            agent: "Claude".into(),
            space: "kola".into(),
            secs: 12 * 60 + 5,
        };
        let item = item_for("mac", &wait);
        assert_eq!(item.title, "Claude in kola has waited 12 min for you");
        assert!(item.body.contains("on mac"));
        assert_eq!(item.kind, ValueKind::Fyi);
        assert_eq!(item.dedup_key.as_deref(), Some(wait.key.as_str()));
        assert!(item.counts_against_nudge_budget());
        assert!(item.is_device_only());
    }

    #[test]
    fn a_raised_wait_is_not_raised_twice_and_the_budget_still_applies() {
        let db = Database::open_memory().unwrap();
        let wait = Wait {
            key: hq_db::desk_waits::key("mac", "p1"),
            agent: "Claude".into(),
            space: "kola".into(),
            secs: 700,
        };
        hq_db::value_items::emit(&db, &item_for("mac", &wait)).unwrap();
        hq_db::value_items::emit(&db, &item_for("mac", &wait)).unwrap();
        let count = |db: &Database| -> i64 {
            db.with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM value_items WHERE source_task = ?1",
                    [DESK_WAIT_SOURCE],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
        };
        assert_eq!(count(&db), 1);
        for i in 0..hq_core::types::NUDGE_DAILY_CAP {
            let mut other = Wait {
                key: hq_db::desk_waits::key("mac", &format!("q{i}")),
                agent: "Codex".into(),
                space: "x".into(),
                secs: 700,
            };
            other.space = format!("s{i}");
            hq_db::value_items::emit(&db, &item_for("mac", &other)).unwrap();
        }
        assert_eq!(
            count(&db),
            hq_core::types::NUDGE_DAILY_CAP as i64,
            "past the daily budget a wait is dropped, not queued"
        );
    }

    /// A scripted host whose `desk` answer is the file `desk.json` beside it.
    #[cfg(unix)]
    fn desk_host(dir: &std::path::Path) -> hq_tools::agent_host::Host {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("scripted-host");
        std::fs::write(
            &path,
            "#!/bin/sh\nd=\"$(dirname \"$0\")\"\ncase \"$1\" in desk) cat \"$d/desk.json\" ;; esac\n",
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::sync::Arc::new(
            hq_tools::agent_host::scripted::ScriptedHost::new(path)
                .named("mac")
                .without_binary_preflight(),
        )
    }

    #[cfg(unix)]
    #[test]
    fn a_pass_raises_a_long_wait_once_and_clears_it_when_the_agent_moves_on() {
        let db = Database::open_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let host = desk_host(dir.path());
        let say = |panes: Value| {
            std::fs::write(
                dir.path().join("desk.json"),
                json!({ "result": look("running", false, panes) }).to_string(),
            )
            .unwrap();
        };
        let open = |db: &Database| -> i64 {
            db.with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM value_items WHERE source_task = ?1 \
                     AND state IN ('pending','routed','delivered')",
                    [DESK_WAIT_SOURCE],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
        };
        say(json!([pane("p1", Some("claude"), "blocked", 12 * 60)]));
        assert_eq!(pass(&db, vec![host.clone()]).unwrap(), (1, 0));
        assert_eq!(
            pass(&db, vec![host.clone()]).unwrap().0,
            1,
            "asked again, same item"
        );
        assert_eq!(open(&db), 1);
        say(json!([pane("p1", Some("claude"), "working", 5)]));
        assert_eq!(pass(&db, vec![host.clone()]).unwrap(), (0, 1));
        assert_eq!(open(&db), 0);
    }
}
