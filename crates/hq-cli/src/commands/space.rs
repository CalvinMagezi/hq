//! `hq space`: who else is working in the same space of the desktop app. An agent in one of its
//! terminals runs it before editing, so two agents in one folder do not undo each other. It reads
//! the note the app keeps for each space (`hq_host::presence`); nothing is sent anywhere.

use anyhow::Result;
use hq_host::{presence, space_events};
use std::path::PathBuf;

/// How many recent events `hq space` prints.
const RECENT_EVENTS: usize = 5;

/// Where the app keeps its notes: what its terminals were told, else the usual place.
fn notes_dir() -> PathBuf {
    match std::env::var_os("HQ_PRESENCE_DIR") {
        Some(dir) if !dir.is_empty() => dir.into(),
        _ => hq_core::config::HqConfig::hq_dir()
            .join("desktop")
            .join("presence"),
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn format_recent_events(events: &[space_events::Entry], now: i64) -> String {
    if events.is_empty() {
        return String::new();
    }
    let mut out = String::from("Recent events:\n");
    for entry in events.iter().rev() {
        let age = presence::age((now - entry.at).max(0) as u64);
        out.push_str(&format!(
            "- {} ({age} ago)\n",
            space_events::format_event(&entry.event)
        ));
    }
    out
}

pub fn run(json: bool) -> Result<()> {
    let dir = notes_dir();
    let all = presence::read_all(&dir);
    let pane = std::env::var("HQ_PANE").ok();
    let cwd = std::env::current_dir().ok();
    let Some(space) = presence::find(&all, pane.as_deref(), cwd.as_deref()) else {
        if json {
            println!("null");
        } else {
            println!(
                "This folder is not in a space of the HQ desktop app, so there is nothing to compare with."
            );
        }
        return Ok(());
    };
    let key = presence::scope_key(&space);
    let recent = space_events::read_recent(&dir, &key, RECENT_EVENTS);
    if json {
        let mut value = serde_json::to_value(&space)?;
        value["you"] = serde_json::json!(pane);
        value["events"] = serde_json::to_value(&recent)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else {
        let current = now();
        print!("{}", presence::describe(&space, pane.as_deref(), current));
        print!("{}", format_recent_events(&recent, current));
    }
    Ok(())
}

/// What a hook of Claude Code is run with: where the notes are, who is asking, when it is.
pub struct HookContext {
    pub dir: PathBuf,
    pub pane: Option<String>,
    pub cwd: Option<PathBuf>,
    pub now: i64,
}

fn context_reply(event: &str, text: &str) -> String {
    serde_json::json!({
        "hookSpecificOutput": { "hookEventName": event, "additionalContext": text }
    })
    .to_string()
}

/// What to print for one hook event, or nothing. `event` is `session-start`, `pre-edit` or
/// `post-edit`; `input` is the JSON Claude Code sends on stdin. A hook only informs: it never
/// refuses a tool and every problem is silence.
pub fn hook_reply(event: &str, input: &str, ctx: &HookContext) -> Option<String> {
    let input: serde_json::Value = serde_json::from_str(input).unwrap_or_default();
    let cwd = input
        .get("cwd")
        .and_then(|c| c.as_str())
        .map(PathBuf::from)
        .or_else(|| ctx.cwd.clone());
    let all = presence::read_all(&ctx.dir);
    let space = presence::find(&all, ctx.pane.as_deref(), cwd.as_deref())?;
    let me = ctx.pane.as_deref();
    match event {
        "session-start" => {
            if presence::others(&space, me).is_empty() {
                return None;
            }
            Some(context_reply(
                "SessionStart",
                &presence::describe(&space, me, ctx.now),
            ))
        }
        "pre-edit" | "post-edit" => {
            let tool = input.get("tool_input")?;
            let path = tool
                .get("file_path")
                .or_else(|| tool.get("notebook_path"))?
                .as_str()?;
            let key = presence::scope_key(&space);
            let norm = presence::normalize_touch_path(path, cwd.as_deref());
            if event == "post-edit" {
                let _ = presence::record_touch(
                    &ctx.dir,
                    &key,
                    &presence::Touch {
                        pane: ctx.pane.clone()?,
                        path: norm,
                        at: ctx.now,
                    },
                );
                return None;
            }
            let other = presence::touched_by_other(&ctx.dir, &key, me, &norm, ctx.now)?;
            let who = space
                .panes
                .iter()
                .find(|p| p.pane == other.pane)
                .and_then(|p| p.agent.clone())
                .unwrap_or_else(|| "another agent".to_string());
            Some(context_reply(
                "PreToolUse",
                &format!(
                    "Heads up: {} (terminal {}) in this space wrote {} {} ago. Read the file again before you change it, keep the edit small, and tell the person if the two changes collide.",
                    presence::plain(&who),
                    presence::plain(&other.pane),
                    presence::plain(path),
                    presence::age((ctx.now - other.at).max(0) as u64),
                ),
            ))
        }
        _ => None,
    }
}

/// `hq space hook <event>`: reads the hook input from stdin and prints the reply, if any.
pub fn run_hook(event: &str) -> Result<()> {
    use std::io::Read;
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    let ctx = HookContext {
        dir: notes_dir(),
        pane: std::env::var("HQ_PANE").ok(),
        cwd: std::env::current_dir().ok(),
        now: now(),
    };
    if let Some(reply) = hook_reply(event, &input, &ctx) {
        println!("{reply}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_host::presence::{PanePresence, Presence};

    fn pane(id: &str, agent: Option<&str>) -> PanePresence {
        PanePresence {
            asks: None,
            pane: id.into(),
            tab: "b".into(),
            cwd: "/w".into(),
            agent: agent.map(str::to_string),
            state: "working".into(),
            since_secs: 5,
            title: String::new(),
        }
    }

    fn setup(panes: Vec<PanePresence>) -> (tempfile::TempDir, HookContext) {
        let dir = tempfile::tempdir().unwrap();
        presence::write(
            dir.path(),
            &Presence {
                space: "s1".into(),
                name: "w".into(),
                folder: "/w".into(),
                repo: None,
                updated: 1000,
                panes,
            },
        )
        .unwrap();
        let ctx = HookContext {
            dir: dir.path().to_path_buf(),
            pane: Some("t1".into()),
            cwd: None,
            now: 1010,
        };
        (dir, ctx)
    }

    fn edit(path: &str) -> String {
        serde_json::json!({"tool_name": "Edit", "tool_input": {"file_path": path}}).to_string()
    }

    #[test]
    fn a_session_starting_beside_another_agent_is_told_and_a_lone_one_hears_nothing() {
        let (_d, ctx) = setup(vec![pane("t1", Some("claude")), pane("t2", Some("codex"))]);
        let reply = hook_reply("session-start", "{}", &ctx).unwrap();
        let v: serde_json::Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(v["hookSpecificOutput"]["hookEventName"], "SessionStart");
        assert!(
            v["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .unwrap()
                .contains("codex t2")
        );
        let (_d2, alone) = setup(vec![pane("t1", Some("claude")), pane("t3", None)]);
        assert!(hook_reply("session-start", "{}", &alone).is_none());
    }

    #[test]
    fn an_edit_after_another_agents_edit_of_the_same_file_gets_a_heads_up_and_never_a_refusal() {
        let (_d, mut ctx) = setup(vec![pane("t1", Some("claude")), pane("t2", Some("codex"))]);
        // t2 wrote the file two minutes ago.
        ctx.pane = Some("t2".into());
        ctx.now = 900;
        assert!(hook_reply("post-edit", &edit("/w/src/a.rs"), &ctx).is_none());
        ctx.pane = Some("t1".into());
        ctx.now = 1020;
        let reply = hook_reply("pre-edit", &edit("/w/src/a.rs"), &ctx).unwrap();
        let v: serde_json::Value = serde_json::from_str(&reply).unwrap();
        let text = v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(text.contains("codex") && text.contains("/w/src/a.rs") && text.contains("2 min"));
        assert!(v["hookSpecificOutput"].get("permissionDecision").is_none());
        // Another file, or the agent's own earlier write, is quiet.
        assert!(hook_reply("pre-edit", &edit("/w/src/b.rs"), &ctx).is_none());
        ctx.pane = Some("t2".into());
        assert!(hook_reply("pre-edit", &edit("/w/src/a.rs"), &ctx).is_none());
    }

    #[test]
    fn junk_input_and_unknown_events_are_silence() {
        let (_d, ctx) = setup(vec![pane("t1", Some("claude"))]);
        assert!(hook_reply("pre-edit", "not json", &ctx).is_none());
        assert!(hook_reply("pre-edit", "{}", &ctx).is_none());
        assert!(hook_reply("later", "{}", &ctx).is_none());
        let outside = HookContext {
            pane: None,
            cwd: Some("/elsewhere".into()),
            ..ctx
        };
        assert!(hook_reply("session-start", "{}", &outside).is_none());
    }

    #[test]
    fn recent_events_render_newest_first() {
        let events = vec![
            space_events::Entry {
                seq: 1,
                at: 900,
                event: space_events::Event::Left {
                    pane: "t2".into(),
                    agent: "claude".into(),
                },
            },
            space_events::Entry {
                seq: 2,
                at: 1000,
                event: space_events::Event::Joined {
                    pane: "t4".into(),
                    agent: "codex".into(),
                    folder: "/w/example-app".into(),
                    branch: Some("main".into()),
                },
            },
        ];
        let text = format_recent_events(&events, 1020);
        let joined_pos = text.find("codex (pane t4) joined on branch main").unwrap();
        let left_pos = text.find("claude t2 left").unwrap();
        assert!(joined_pos < left_pos);
        assert!(format_recent_events(&[], 1020).is_empty());
    }
}
