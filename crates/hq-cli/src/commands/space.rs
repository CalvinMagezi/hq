//! `hq space`: who else is working in the same space of the desktop app. An agent in one of its
//! terminals runs it before editing, so two agents in one folder do not undo each other. It reads
//! the note the app keeps for each space (`hq_host::presence`); nothing is sent anywhere.

use anyhow::Result;
use hq_host::{presence, space_events};
use std::path::PathBuf;

/// How many recent events `hq space` prints.
const RECENT_EVENTS: usize = 5;

const EVENT_SESSION_START: &str = "session-start";
const EVENT_PROMPT: &str = "prompt";
const EVENT_PRE_EDIT: &str = "pre-edit";
const EVENT_POST_EDIT: &str = "post-edit";

const HOOK_SESSION_START: &str = "SessionStart";
const HOOK_USER_PROMPT_SUBMIT: &str = "UserPromptSubmit";
const HOOK_PRE_TOOL_USE: &str = "PreToolUse";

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

/// How long the pane's credentials and HQ's answer may each take.
const STATUS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// What this pane is given to call HQ with: asked of the host with the pane's own token, which the
/// host accepts for this pane's own identity and nothing else.
#[cfg(unix)]
fn pane_credentials() -> Result<(String, String)> {
    let token = std::env::var(hq_host::PANE_TOKEN_ENV).ok();
    let dir = std::env::var_os(hq_host::RUN_DIR_ENV).map(PathBuf::from);
    let (Some(token), Some(dir)) = (token, dir) else {
        anyhow::bail!("this is not a terminal pane of the HQ desktop app");
    };
    let mut client = hq_host::Client::connect_pane(&dir, &token)?;
    client.set_timeout(Some(STATUS_TIMEOUT));
    let reply = client
        .call("agent.session_credentials", serde_json::json!({}))
        .map_err(|e| anyhow::anyhow!("HQ has not identified this pane yet: {e}"))?;
    let field = |k: &str| reply.get(k).and_then(|v| v.as_str()).map(str::to_string);
    match (field("url"), field("token")) {
        (Some(url), Some(token)) => Ok((url, token)),
        _ => anyhow::bail!("the host gave no credentials for this pane"),
    }
}

#[cfg(not(unix))]
fn pane_credentials() -> Result<(String, String)> {
    anyhow::bail!("desktop app terminal panes run on macOS and Linux only")
}

/// `hq space status`: the `space_status` tool, called as this pane. HQ attests the caller from the
/// secret, so nothing here says who is asking.
pub async fn run_status(json: bool) -> Result<()> {
    let (url, secret) = pane_credentials()?;
    let body = serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "hq_call", "arguments": { "tool": "space_status", "args": {} } }
    });
    let reply: serde_json::Value = reqwest::Client::builder()
        .timeout(STATUS_TIMEOUT)
        .build()?
        .post(&url)
        .bearer_auth(&secret)
        .json(&body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    if let Some(err) = reply.get("error") {
        anyhow::bail!("HQ refused: {err}");
    }
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("null");
    if json {
        println!("{text}");
    } else {
        println!("{}", status_text(text));
    }
    Ok(())
}

/// The reply as a few plain lines.
fn status_text(reply: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(reply).unwrap_or_default();
    let others = v["others"].as_array().cloned().unwrap_or_default();
    let name = v["space"]["name"].as_str().unwrap_or("(no space)");
    let mut out = format!("Space {name}: {} other agent(s)\n", others.len());
    for o in &others {
        out.push_str(&format!(
            "  {} {} {}\n",
            o["pane"].as_str().unwrap_or("?"),
            o["agent"].as_str().unwrap_or("?"),
            o["state"].as_str().unwrap_or("?"),
        ));
    }
    out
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

fn prompt_reply(space: &presence::Presence, ctx: &HookContext) -> Option<String> {
    let pane = ctx.pane.as_deref()?;
    let key = presence::scope_key(space);
    let cursor = space_events::read_cursor(&ctx.dir, &key, pane);
    let unseen = space_events::unseen(&ctx.dir, &key, Some(pane), cursor);
    let newest = unseen.iter().map(|e| e.seq).max()?;
    let reply = space_events::fold(&unseen, ctx.now)
        .map(|line| context_reply(HOOK_USER_PROMPT_SUBMIT, &line));
    // Advance only after the reply is built; a write failure stays silent so hooks never block a prompt.
    let _ = space_events::write_cursor(&ctx.dir, &key, pane, newest);
    reply
}

fn session_start_reply(space: &presence::Presence, ctx: &HookContext) -> Option<String> {
    let me = ctx.pane.as_deref();
    let roster =
        (!presence::others(space, me).is_empty()).then(|| presence::describe(space, me, ctx.now));
    let Some(pane) = me else {
        return roster.map(|text| context_reply(HOOK_SESSION_START, &text));
    };

    let key = presence::scope_key(space);
    if !space_events::cursor_path(&ctx.dir, &key, pane).exists() {
        // Seed a brand new pane at the log head so first contact never replays backlog.
        let head = space_events::read_recent(&ctx.dir, &key, 1)
            .last()
            .map_or(0, |e| e.seq);
        let reply = roster.map(|text| context_reply(HOOK_SESSION_START, &text));
        let _ = space_events::write_cursor(&ctx.dir, &key, pane, head);
        return reply;
    }

    let cursor = space_events::read_cursor(&ctx.dir, &key, pane);
    let unseen = space_events::unseen(&ctx.dir, &key, Some(pane), cursor);
    let newest = unseen.iter().map(|e| e.seq).max();
    let folded = space_events::fold(&unseen, ctx.now);
    let text = match (roster, folded) {
        (Some(mut r), Some(line)) => {
            r.push_str(&line);
            Some(r)
        }
        (Some(r), None) => Some(r),
        (None, Some(line)) => Some(line),
        (None, None) => None,
    };
    let reply = text.map(|t| context_reply(HOOK_SESSION_START, &t));
    if let Some(seq) = newest {
        let _ = space_events::write_cursor(&ctx.dir, &key, pane, seq);
    }
    reply
}

/// What to print for one hook event, or nothing. `event` is `session-start`, `prompt`, `pre-edit`
/// or `post-edit`; `input` is the JSON Claude Code sends on stdin. A hook only informs: it never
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
        EVENT_SESSION_START => session_start_reply(&space, ctx),
        EVENT_PROMPT => prompt_reply(&space, ctx),
        EVENT_PRE_EDIT | EVENT_POST_EDIT => {
            let tool = input.get("tool_input")?;
            let path = tool
                .get("file_path")
                .or_else(|| tool.get("notebook_path"))?
                .as_str()?;
            let key = presence::scope_key(&space);
            let norm = presence::normalize_touch_path(path, cwd.as_deref());
            if event == EVENT_POST_EDIT {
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
                HOOK_PRE_TOOL_USE,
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

    #[test]
    fn prompt_hook_reports_unseen_join_once_and_ignores_own_events() {
        let (_d, ctx) = setup(vec![pane("t1", Some("claude")), pane("t2", Some("codex"))]);

        // Own events never produce output.
        space_events::append(
            &ctx.dir,
            "s1",
            1005,
            &[space_events::Event::Joined {
                pane: "t1".into(),
                agent: "claude".into(),
                folder: "/w".into(),
                branch: Some("main".into()),
            }],
        )
        .unwrap();
        assert!(hook_reply("prompt", "{}", &ctx).is_none());

        // Another agent joining produces one line on the next prompt, then silence after.
        space_events::append(
            &ctx.dir,
            "s1",
            1008,
            &[space_events::Event::Joined {
                pane: "t2".into(),
                agent: "codex".into(),
                folder: "/w".into(),
                branch: Some("main".into()),
            }],
        )
        .unwrap();
        let reply = hook_reply("prompt", "{}", &ctx).unwrap();
        let v: serde_json::Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(v["hookSpecificOutput"]["hookEventName"], "UserPromptSubmit");
        let text = v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(!text.contains('\n'));
        assert!(text.contains("codex") && text.contains("t2"));

        assert!(hook_reply("prompt", "{}", &ctx).is_none());

        let no_pane = HookContext {
            pane: None,
            cwd: Some("/w".into()),
            ..ctx
        };
        assert!(hook_reply("prompt", "{}", &no_pane).is_none());
    }

    #[test]
    fn first_session_start_seeds_cursor_without_backlog_and_resume_appends_unseen() {
        let (_d, ctx) = setup(vec![pane("t1", Some("claude")), pane("t2", Some("codex"))]);
        space_events::append(
            &ctx.dir,
            "s1",
            900,
            &[
                space_events::Event::Joined {
                    pane: "t3".into(),
                    agent: "gemini".into(),
                    folder: "/w".into(),
                    branch: Some("dev".into()),
                },
                space_events::Event::Left {
                    pane: "t4".into(),
                    agent: "codex".into(),
                },
            ],
        )
        .unwrap();

        let first = hook_reply("session-start", "{}", &ctx).unwrap();
        let v: serde_json::Value = serde_json::from_str(&first).unwrap();
        assert_eq!(v["hookSpecificOutput"]["hookEventName"], "SessionStart");
        let text = v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(text.contains("codex t2"));
        assert!(!text.contains("HQ space:"));
        assert!(!text.contains("t3"));
        assert_eq!(space_events::read_cursor(&ctx.dir, "s1", "t1"), 2);
        assert!(hook_reply("prompt", "{}", &ctx).is_none());

        space_events::append(
            &ctx.dir,
            "s1",
            1009,
            &[space_events::Event::Joined {
                pane: "t5".into(),
                agent: "gemini".into(),
                folder: "/w".into(),
                branch: Some("feat".into()),
            }],
        )
        .unwrap();
        let resumed = hook_reply("session-start", "{}", &ctx).unwrap();
        let v2: serde_json::Value = serde_json::from_str(&resumed).unwrap();
        let text2 = v2["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(text2.contains("codex t2"));
        assert!(text2.contains("HQ space: gemini (pane t5) joined on branch feat"));
        assert_eq!(space_events::read_cursor(&ctx.dir, "s1", "t1"), 3);
        assert!(hook_reply("prompt", "{}", &ctx).is_none());
    }
}
