//! `hq space`: who else is working in the same space of the desktop app. An agent in one of its
//! terminals runs it before editing, so two agents in one folder do not undo each other. It reads
//! the note the app keeps for each space (`hq_host::presence`); nothing is sent anywhere.

use anyhow::{Result, bail};
use hq_host::{presence, space_claims, space_events};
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
const HOOK_POST_TOOL_USE: &str = "PostToolUse";
const HOOK_PRE_INVOCATION: &str = "PreInvocation";
/// What Antigravity reads as "nothing to add"; its output is parsed strictly, so silence is `{}`.
const ANTIGRAVITY_EMPTY_REPLY: &str = "{}";

const PATCH_PATH_PREFIXES: [&str; 4] = [
    "*** Update File: ",
    "*** Add File: ",
    "*** Delete File: ",
    "*** Move to: ",
];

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

fn minutes_left(expires: i64, now: i64) -> i64 {
    ((expires - now).max(0) + 59) / 60
}

fn format_claims(claims: &[space_claims::Claim], now: i64) -> String {
    if claims.is_empty() {
        return String::new();
    }
    let mut out = String::from("Claims:\n");
    for claim in claims {
        let mins = minutes_left(claim.expires, now);
        let label = presence::plain(&claim.label);
        out.push_str(&format!(
            "- {} {} ({mins} min left): {} ({label:?})\n",
            presence::plain(&claim.agent),
            presence::plain(&claim.pane),
            claim.paths.join(", "),
        ));
    }
    out
}

fn claims_json(claims: &[space_claims::Claim], now: i64) -> serde_json::Value {
    let items: Vec<serde_json::Value> = claims
        .iter()
        .map(|c| {
            serde_json::json!({
                "pane": c.pane,
                "agent": c.agent,
                "paths": c.paths,
                "label": c.label,
                "at": c.at,
                "expires": c.expires,
                "minutes_left": minutes_left(c.expires, now),
            })
        })
        .collect();
    serde_json::Value::Array(items)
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
    let current = now();
    let key = presence::scope_key(&space);
    let recent = space_events::read_recent(&dir, &key, RECENT_EVENTS);
    let claims = space_claims::read_live(&dir, &key, current);
    if json {
        let mut value = serde_json::to_value(&space)?;
        value["you"] = serde_json::json!(pane);
        value["claims"] = claims_json(&claims, current);
        value["events"] = serde_json::to_value(&recent)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else {
        print!("{}", presence::describe(&space, pane.as_deref(), current));
        print!("{}", format_claims(&claims, current));
        print!("{}", format_recent_events(&recent, current));
    }
    Ok(())
}

fn require_pane_and_space() -> Result<(PathBuf, String, Option<PathBuf>, presence::Presence)> {
    let pane = std::env::var("HQ_PANE")
        .ok()
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!("HQ_PANE is not set; run this from a pane inside the HQ desktop app.")
        })?;
    let dir = notes_dir();
    let cwd = std::env::current_dir().ok();
    let all = presence::read_all(&dir);
    let Some(space) = presence::find(&all, Some(&pane), cwd.as_deref()) else {
        bail!("This folder is not in a space of the HQ desktop app.");
    };
    Ok((dir, pane, cwd, space))
}

/// `hq space claim <paths...> --label <text>`: declares the area this pane is about to change.
pub fn run_claim(paths: &[String], label: &str) -> Result<()> {
    let (dir, pane, cwd, space) = require_pane_and_space()?;
    let agent = space
        .panes
        .iter()
        .find(|p| p.pane == pane)
        .and_then(|p| p.agent.clone())
        .unwrap_or_else(|| "agent".to_string());
    let sanitized = space_claims::sanitize_paths(paths, cwd.as_deref());
    if sanitized.is_empty() {
        bail!("No valid paths to claim.");
    }
    let current = now();
    let key = presence::scope_key(&space);
    let claim = space_claims::Claim {
        pane: pane.clone(),
        agent,
        paths: sanitized,
        label: label.to_string(),
        at: current,
        expires: current + space_claims::CLAIM_TTL_SECS,
    };
    let result = space_claims::record_claim(&dir, &key, claim, cwd.as_deref(), current)?;
    let mins = minutes_left(result.claim.expires, current);
    let clean_label = presence::plain(&result.claim.label);
    println!(
        "Claimed {} ({clean_label:?}) for {} {} ({mins} min).",
        result.claim.paths.join(", "),
        presence::plain(&result.claim.agent),
        presence::plain(&result.claim.pane),
    );
    for ov in &result.overlaps {
        let other_label = presence::plain(&ov.claim.label);
        println!(
            "Overlap with {} {} ({other_label:?}) on: {}",
            presence::plain(&ov.claim.agent),
            presence::plain(&ov.claim.pane),
            ov.paths.join(", "),
        );
    }
    Ok(())
}

/// `hq space unclaim`: removes this pane's active claim.
pub fn run_unclaim() -> Result<()> {
    let (dir, pane, _cwd, space) = require_pane_and_space()?;
    let key = presence::scope_key(&space);
    let removed = space_claims::remove_claim(&dir, &key, &pane, now())?;
    if removed {
        println!("Removed claim for pane {}.", presence::plain(&pane));
    } else {
        println!("No active claim for pane {}.", presence::plain(&pane));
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

/// Which coding agent invoked `hq space hook`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookAgent {
    Claude,
    Codex,
    Antigravity,
}

impl HookAgent {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "antigravity" | "agy" => Some(Self::Antigravity),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HookEvent {
    SessionStart,
    Prompt,
    PreEdit,
    PostEdit,
}

impl HookEvent {
    fn parse(agent: HookAgent, raw: &str) -> Option<Self> {
        // Antigravity denies an edit when a PreToolUse hook answers without a decision (checked
        // with agy 1.5.29), and a decision would override the person's permissions, so it gets no
        // pre-edit hook at all.
        if agent == HookAgent::Antigravity {
            return match raw {
                EVENT_SESSION_START | HOOK_SESSION_START => Some(Self::SessionStart),
                EVENT_PROMPT | HOOK_PRE_INVOCATION => Some(Self::Prompt),
                EVENT_POST_EDIT | HOOK_POST_TOOL_USE => Some(Self::PostEdit),
                _ => None,
            };
        }
        match raw {
            EVENT_SESSION_START => return Some(Self::SessionStart),
            EVENT_PROMPT => return Some(Self::Prompt),
            EVENT_PRE_EDIT => return Some(Self::PreEdit),
            EVENT_POST_EDIT => return Some(Self::PostEdit),
            _ => {}
        }
        match (agent, raw) {
            (HookAgent::Claude | HookAgent::Codex, HOOK_SESSION_START) => Some(Self::SessionStart),
            (HookAgent::Claude | HookAgent::Codex, HOOK_USER_PROMPT_SUBMIT) => Some(Self::Prompt),
            (HookAgent::Claude | HookAgent::Codex, HOOK_PRE_TOOL_USE) => Some(Self::PreEdit),
            (HookAgent::Claude | HookAgent::Codex, HOOK_POST_TOOL_USE) => Some(Self::PostEdit),
            _ => None,
        }
    }
}

fn context_reply(event: &str, text: &str) -> String {
    serde_json::json!({
        "hookSpecificOutput": { "hookEventName": event, "additionalContext": text }
    })
    .to_string()
}

fn format_reply(agent: HookAgent, event: HookEvent, text: &str) -> Option<String> {
    match (agent, event) {
        (HookAgent::Claude | HookAgent::Codex, HookEvent::SessionStart) => {
            Some(context_reply(HOOK_SESSION_START, text))
        }
        (HookAgent::Claude | HookAgent::Codex, HookEvent::Prompt) => {
            Some(context_reply(HOOK_USER_PROMPT_SUBMIT, text))
        }
        (HookAgent::Claude | HookAgent::Codex, HookEvent::PreEdit) => {
            Some(context_reply(HOOK_PRE_TOOL_USE, text))
        }
        (HookAgent::Antigravity, HookEvent::SessionStart | HookEvent::Prompt) => Some(
            serde_json::json!({
                "injectSteps": [{ "systemMessage": { "systemMessage": text } }]
            })
            .to_string(),
        ),
        (HookAgent::Antigravity, HookEvent::PreEdit) | (_, HookEvent::PostEdit) => None,
    }
}

fn patch_paths(patch: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in patch.lines() {
        let Some(path) = PATCH_PATH_PREFIXES
            .iter()
            .find_map(|prefix| line.strip_prefix(prefix))
            .map(str::trim)
            .filter(|p| !p.is_empty())
        else {
            continue;
        };
        if !paths.iter().any(|seen| seen == path) {
            paths.push(path.to_string());
        }
    }
    paths
}

fn extract_edit_paths(agent: HookAgent, input: &serde_json::Value) -> Vec<String> {
    if agent == HookAgent::Antigravity {
        return input
            .pointer("/toolCall/args/Path")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| vec![s.to_string()])
            .unwrap_or_default();
    }
    let Some(tool) = input.get("tool_input") else {
        return Vec::new();
    };
    match agent {
        HookAgent::Claude => tool
            .get("file_path")
            .or_else(|| tool.get("notebook_path"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| vec![s.to_string()])
            .unwrap_or_default(),
        HookAgent::Antigravity => Vec::new(),
        HookAgent::Codex => {
            if let Some(raw) = tool.as_str() {
                return patch_paths(raw);
            }
            if let Some(path) = tool
                .get("file_path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                return vec![path.to_string()];
            }
            ["input", "patch", "command"]
                .iter()
                .find_map(|key| tool.get(*key).and_then(|v| v.as_str()))
                .map(patch_paths)
                .unwrap_or_default()
        }
    }
}

fn prompt_text(space: &presence::Presence, ctx: &HookContext) -> Option<String> {
    let pane = ctx.pane.as_deref()?;
    let key = presence::scope_key(space);
    let cursor = space_events::read_cursor(&ctx.dir, &key, pane);
    let unseen = space_events::unseen(&ctx.dir, &key, Some(pane), cursor);
    let newest = unseen.iter().map(|e| e.seq).max()?;
    let reply = space_events::fold(&unseen, ctx.now);
    // Advance only after the reply is built; a write failure stays silent so hooks never block a prompt.
    let _ = space_events::write_cursor(&ctx.dir, &key, pane, newest);
    reply
}

fn session_start_text(space: &presence::Presence, ctx: &HookContext) -> Option<String> {
    let me = ctx.pane.as_deref();
    let roster =
        (!presence::others(space, me).is_empty()).then(|| presence::describe(space, me, ctx.now));
    let Some(pane) = me else {
        return roster;
    };

    let key = presence::scope_key(space);
    if !space_events::cursor_path(&ctx.dir, &key, pane).exists() {
        // Seed a brand new pane at the log head so first contact never replays backlog.
        let head = space_events::read_recent(&ctx.dir, &key, 1)
            .last()
            .map_or(0, |e| e.seq);
        let _ = space_events::write_cursor(&ctx.dir, &key, pane, head);
        return roster;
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
    if let Some(seq) = newest {
        let _ = space_events::write_cursor(&ctx.dir, &key, pane, seq);
    }
    text
}

fn pre_edit_warning(
    space: &presence::Presence,
    ctx: &HookContext,
    paths: &[String],
    cwd: Option<&std::path::Path>,
) -> Option<String> {
    let key = presence::scope_key(space);
    let me = ctx.pane.as_deref();
    for path in paths {
        let norm = presence::normalize_touch_path(path, cwd);
        let touch_msg =
            presence::touched_by_other(&ctx.dir, &key, me, &norm, ctx.now).map(|other| {
                let who = space
                    .panes
                    .iter()
                    .find(|p| p.pane == other.pane)
                    .and_then(|p| p.agent.clone())
                    .unwrap_or_else(|| "another agent".to_string());
                format!(
                    "{} (terminal {}) wrote {} {} ago",
                    presence::plain(&who),
                    presence::plain(&other.pane),
                    presence::plain(path),
                    presence::age((ctx.now - other.at).max(0) as u64),
                )
            });
        let claim_msg = space_claims::claimed_by_other(&ctx.dir, &key, me, &norm, ctx.now).map(
            |(claim, claimed_path)| {
                let label = presence::plain(&claim.label);
                format!(
                    "{} (terminal {}) claimed {} ({label:?})",
                    presence::plain(&claim.agent),
                    presence::plain(&claim.pane),
                    presence::plain(&claimed_path),
                )
            },
        );
        return Some(match (claim_msg, touch_msg) {
            (Some(c), Some(t)) => format!(
                "Heads up: {c}; {t}. Read the file again before you change it, keep the edit small, and tell the person if the two changes collide."
            ),
            (Some(c), None) => format!(
                "Heads up: {c} in this space. Check with them before changing it, keep the edit small, and tell the person if the two changes collide."
            ),
            (None, Some(t)) => format!(
                "Heads up: {t} in this space. Read the file again before you change it, keep the edit small, and tell the person if the two changes collide."
            ),
            (None, None) => continue,
        });
    }
    None
}

/// What to print for one Claude hook event, or nothing. Kept for existing tests.
#[cfg(test)]
pub fn hook_reply(event: &str, input: &str, ctx: &HookContext) -> Option<String> {
    hook_reply_for(HookAgent::Claude, event, input, ctx)
}

/// What to print for one hook event of `agent`, or nothing. `event` is `session-start`, `prompt`,
/// `pre-edit`, `post-edit`, or `agent`'s native event name; `input` is the JSON sent on stdin. A
/// hook only informs: it never refuses a tool and every problem is silence.
pub fn hook_reply_for(
    agent: HookAgent,
    event: &str,
    input: &str,
    ctx: &HookContext,
) -> Option<String> {
    let mapped = HookEvent::parse(agent, event)?;
    let input: serde_json::Value = serde_json::from_str(input).unwrap_or_default();
    let cwd = input
        .get("cwd")
        .and_then(|c| c.as_str())
        .map(PathBuf::from)
        .or_else(|| ctx.cwd.clone());
    let all = presence::read_all(&ctx.dir);
    let space = presence::find(&all, ctx.pane.as_deref(), cwd.as_deref())?;
    match mapped {
        HookEvent::SessionStart => {
            session_start_text(&space, ctx).and_then(|t| format_reply(agent, mapped, &t))
        }
        HookEvent::Prompt => prompt_text(&space, ctx).and_then(|t| format_reply(agent, mapped, &t)),
        HookEvent::PostEdit => {
            let pane = ctx.pane.as_ref()?;
            let key = presence::scope_key(&space);
            for path in extract_edit_paths(agent, &input) {
                let norm = presence::normalize_touch_path(&path, cwd.as_deref());
                let _ = presence::record_touch(
                    &ctx.dir,
                    &key,
                    &presence::Touch {
                        pane: pane.clone(),
                        path: norm,
                        at: ctx.now,
                    },
                );
            }
            None
        }
        HookEvent::PreEdit => {
            let paths = extract_edit_paths(agent, &input);
            pre_edit_warning(&space, ctx, &paths, cwd.as_deref())
                .and_then(|t| format_reply(agent, mapped, &t))
        }
    }
}

/// `hq space hook [--agent claude|codex|antigravity] <event>`: reads the hook input from stdin and
/// prints the reply, if any.
pub fn run_hook(event: &str, agent: &str) -> Result<()> {
    let Some(agent) = HookAgent::parse(agent) else {
        return Ok(());
    };
    use std::io::Read;
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    let ctx = HookContext {
        dir: notes_dir(),
        pane: std::env::var("HQ_PANE").ok(),
        cwd: std::env::current_dir().ok(),
        now: now(),
    };
    match hook_reply_for(agent, event, &input, &ctx) {
        Some(reply) => println!("{reply}"),
        None if agent == HookAgent::Antigravity && HookEvent::parse(agent, event).is_some() => {
            println!("{ANTIGRAVITY_EMPTY_REPLY}")
        }
        None => {}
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
    fn pre_edit_warns_on_other_claim_stays_silent_on_unclaimed_and_own_claim() {
        let (_d, mut ctx) = setup(vec![pane("t1", Some("claude")), pane("t2", Some("codex"))]);
        space_claims::record_claim(
            &ctx.dir,
            "s1",
            space_claims::Claim {
                pane: "t2".into(),
                agent: "codex".into(),
                paths: vec!["/w/src/auth/**".into()],
                label: "session refresh".into(),
                at: 1000,
                expires: 1000 + space_claims::CLAIM_TTL_SECS,
            },
            None,
            1000,
        )
        .unwrap();

        // t1 editing a path inside t2's claim gets a warning with pane, agent, quoted label, path.
        let reply = hook_reply("pre-edit", &edit("/w/src/auth/login.rs"), &ctx).unwrap();
        let v: serde_json::Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PreToolUse");
        assert!(v["hookSpecificOutput"].get("permissionDecision").is_none());
        let text = v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(!text.contains('\n'));
        assert!(text.contains("codex"));
        assert!(text.contains("t2"));
        assert!(text.contains("\"session refresh\""));
        assert!(text.contains("/w/src/auth/**"));

        // Unclaimed path stays silent.
        assert!(hook_reply("pre-edit", &edit("/w/src/other.rs"), &ctx).is_none());

        // Own claim stays silent.
        ctx.pane = Some("t2".into());
        assert!(hook_reply("pre-edit", &edit("/w/src/auth/login.rs"), &ctx).is_none());
    }

    #[test]
    fn pre_edit_combines_claim_and_touch_warnings_into_one_line() {
        let (_d, mut ctx) = setup(vec![pane("t1", Some("claude")), pane("t2", Some("codex"))]);
        space_claims::record_claim(
            &ctx.dir,
            "s1",
            space_claims::Claim {
                pane: "t2".into(),
                agent: "codex".into(),
                paths: vec!["/w/src/auth/**".into()],
                label: "token refactor".into(),
                at: 900,
                expires: 900 + space_claims::CLAIM_TTL_SECS,
            },
            None,
            900,
        )
        .unwrap();
        ctx.pane = Some("t2".into());
        ctx.now = 950;
        assert!(hook_reply("post-edit", &edit("/w/src/auth/login.rs"), &ctx).is_none());

        ctx.pane = Some("t1".into());
        ctx.now = 1070;
        let reply = hook_reply("pre-edit", &edit("/w/src/auth/login.rs"), &ctx).unwrap();
        let v: serde_json::Value = serde_json::from_str(&reply).unwrap();
        let text = v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(!text.contains('\n'));
        assert!(text.contains("\"token refactor\""));
        assert!(text.contains("wrote /w/src/auth/login.rs 2 min ago"));
        assert!(v["hookSpecificOutput"].get("permissionDecision").is_none());
    }

    #[test]
    fn format_claims_and_json_show_quoted_label_and_minutes_left() {
        let claims = vec![space_claims::Claim {
            pane: "t2".into(),
            agent: "codex".into(),
            paths: vec!["src/auth/**".into()],
            label: "session refresh".into(),
            at: 1000,
            expires: 1000 + 600,
        }];
        let text = format_claims(&claims, 1000);
        assert!(text.contains("codex t2 (10 min left): src/auth/** (\"session refresh\")"));
        let j = claims_json(&claims, 1000);
        assert_eq!(j[0]["pane"], "t2");
        assert_eq!(j[0]["agent"], "codex");
        assert_eq!(j[0]["minutes_left"], 10);
        assert_eq!(j[0]["label"], "session refresh");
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

    #[test]
    fn codex_hooks_cover_session_start_prompt_and_multi_file_apply_patch() {
        let (_d, mut ctx) = setup(vec![pane("t1", Some("codex")), pane("t2", Some("claude"))]);

        let start =
            hook_reply_for(HookAgent::Codex, "SessionStart", r#"{"cwd":"/w"}"#, &ctx).unwrap();
        let sv: serde_json::Value = serde_json::from_str(&start).unwrap();
        assert_eq!(sv["hookSpecificOutput"]["hookEventName"], "SessionStart");
        assert!(
            sv["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .unwrap()
                .contains("claude t2")
        );

        space_events::append(
            &ctx.dir,
            "s1",
            1008,
            &[space_events::Event::Joined {
                pane: "t3".into(),
                agent: "gemini".into(),
                folder: "/w".into(),
                branch: Some("main".into()),
            }],
        )
        .unwrap();
        let prompt = hook_reply_for(HookAgent::Codex, "UserPromptSubmit", "{}", &ctx).unwrap();
        let pv: serde_json::Value = serde_json::from_str(&prompt).unwrap();
        assert_eq!(
            pv["hookSpecificOutput"]["hookEventName"],
            "UserPromptSubmit"
        );
        assert!(
            pv["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .unwrap()
                .contains("gemini")
        );

        // t2 writes src/second.rs via apply_patch, then t1 patches two files where the second collides.
        let patch_t2 = serde_json::json!({
            "cwd": "/w",
            "tool_name": "apply_patch",
            "tool_input": {
                "input": "*** Begin Patch\n*** Update File: src/second.rs\n@@\n-a\n+b\n*** End Patch"
            }
        })
        .to_string();
        ctx.pane = Some("t2".into());
        ctx.now = 950;
        assert!(hook_reply_for(HookAgent::Codex, "PostToolUse", &patch_t2, &ctx).is_none());

        let patch_t1 = serde_json::json!({
            "cwd": "/w",
            "tool_name": "apply_patch",
            "tool_input": {
                "input": "*** Begin Patch\n*** Update File: src/first.rs\n@@\n-x\n+y\n*** Update File: src/second.rs\n@@\n-b\n+c\n*** End Patch"
            }
        })
        .to_string();
        ctx.pane = Some("t1".into());
        ctx.now = 1010;
        let pre = hook_reply_for(HookAgent::Codex, "PreToolUse", &patch_t1, &ctx).unwrap();
        let ev: serde_json::Value = serde_json::from_str(&pre).unwrap();
        assert_eq!(ev["hookSpecificOutput"]["hookEventName"], "PreToolUse");
        let msg = ev["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(msg.contains("claude") && msg.contains("src/second.rs"));
        assert!(ev.get("decision").is_none());
    }

    #[test]
    fn antigravity_hooks_inject_steps_record_edits_and_never_answer_pre_edit() {
        let (_d, mut ctx) = setup(vec![
            pane("t1", Some("antigravity")),
            pane("t2", Some("claude")),
        ]);
        let injected = |reply: &str| -> String {
            let v: serde_json::Value = serde_json::from_str(reply).unwrap();
            v["injectSteps"][0]["systemMessage"]["systemMessage"]
                .as_str()
                .unwrap()
                .to_string()
        };

        let start = hook_reply_for(
            HookAgent::Antigravity,
            "SessionStart",
            r#"{"cwd":"/w"}"#,
            &ctx,
        )
        .unwrap();
        assert!(injected(&start).contains("claude t2"));

        space_events::append(
            &ctx.dir,
            "s1",
            1008,
            &[space_events::Event::Joined {
                pane: "t3".into(),
                agent: "codex".into(),
                folder: "/w".into(),
                branch: Some("main".into()),
            }],
        )
        .unwrap();
        let prompt = hook_reply_for(HookAgent::Antigravity, "PreInvocation", "{}", &ctx).unwrap();
        assert!(injected(&prompt).contains("codex"));
        assert!(hook_reply_for(HookAgent::Antigravity, "PreInvocation", "{}", &ctx).is_none());

        // agy's real PostToolUse shape: the edited file is toolCall.args.Path.
        let edit = serde_json::json!({
            "cwd": "/w",
            "hookEventName": "PostToolUse",
            "toolCall": { "id": "c1", "name": "edit_file",
                "args": { "Path": "/w/src/lib.rs", "Target": "a", "Replacement": "b" } }
        })
        .to_string();
        ctx.now = 950;
        assert!(hook_reply_for(HookAgent::Antigravity, "PostToolUse", &edit, &ctx).is_none());

        ctx.pane = Some("t2".into());
        ctx.now = 1010;
        let claude_pre = serde_json::json!({
            "cwd": "/w", "tool_input": { "file_path": "/w/src/lib.rs" }
        })
        .to_string();
        let warn = hook_reply("pre-edit", &claude_pre, &ctx).unwrap();
        assert!(warn.contains("antigravity") && warn.contains("/w/src/lib.rs"));

        for event in ["PreToolUse", "pre-edit"] {
            assert!(HookEvent::parse(HookAgent::Antigravity, event).is_none());
            assert!(hook_reply_for(HookAgent::Antigravity, event, &edit, &ctx).is_none());
        }
    }
}
