//! The opt-in switches that let coding agents (Claude Code, Codex CLI and Gemini CLI) hear about
//! the other agents in their space. Each switch adds HQ's marked hooks to that agent's own config
//! file (`~/.claude/settings.json`, `~/.codex/hooks.json`, `~/.gemini/settings.json`) running
//! `hq space hook ...`: one tells a session that starts beside other agents who they are, one
//! reports joins and leaves on the next prompt, and the other two note which files an agent writes
//! and warn the next agent about to edit the same file. Nothing runs unless the person turns a
//! switch on; turning it off takes exactly HQ's entries out again. Other settings and other hooks
//! are never touched, and a file that does not parse is left alone.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// What identifies a hook entry as ours when it is read back.
const MARK: &str = " space hook ";
const CLAUDE_EDIT_TOOLS: &str = "Edit|Write|MultiEdit|NotebookEdit";
const CODEX_EDIT_TOOLS: &str = "apply_patch|Edit|Write";
const GEMINI_EDIT_TOOLS: &str = "write_file|replace";
const HOOK_TIMEOUT_SECS: u32 = 5;
/// Gemini CLI hook timeouts are in milliseconds (default 60000 ms).
const GEMINI_HOOK_TIMEOUT_MS: u32 = 5000;

const CLAUDE_EVENTS: [&str; 4] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
];
const CODEX_EVENTS: [&str; 4] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
];
const GEMINI_EVENTS: [&str; 4] = ["SessionStart", "BeforeAgent", "BeforeTool", "AfterTool"];

/// Coding agents that support HQ space-awareness hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    #[default]
    Claude,
    Codex,
    Gemini,
}

impl AgentKind {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Gemini];

    fn events(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &CLAUDE_EVENTS,
            Self::Codex => &CODEX_EVENTS,
            Self::Gemini => &GEMINI_EVENTS,
        }
    }
}

/// Per-agent switch status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentAwareness {
    pub agent: AgentKind,
    pub on: bool,
    /// The config file this switch edits.
    pub file: String,
    /// Why the switch cannot be used (the file does not parse, there is no `hq` path), if so.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AwarenessView {
    /// Claude Code's status, kept at the top level so existing UI callers keep working.
    pub on: bool,
    /// Claude Code's settings file.
    pub file: String,
    /// Why Claude Code's switch cannot be used, if so.
    pub problem: Option<String>,
    /// Per-agent status for every supported CLI.
    pub agents: Vec<AgentAwareness>,
}

/// Config file path for `agent`: respects `CLAUDE_CONFIG_DIR` for Claude and `CODEX_HOME` for
/// Codex, falling back to `~/.claude/settings.json`, `~/.codex/hooks.json`, and
/// `~/.gemini/settings.json`.
pub fn settings_path_for(agent: AgentKind, home: &Path) -> PathBuf {
    match agent {
        AgentKind::Claude => match std::env::var_os("CLAUDE_CONFIG_DIR") {
            Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("settings.json"),
            _ => home.join(".claude").join("settings.json"),
        },
        AgentKind::Codex => match std::env::var_os("CODEX_HOME") {
            Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("hooks.json"),
            _ => home.join(".codex").join("hooks.json"),
        },
        AgentKind::Gemini => home.join(".gemini").join("settings.json"),
    }
}

/// Claude Code's settings file: under `CLAUDE_CONFIG_DIR` when set, else `~/.claude`.
pub fn settings_path(home: &Path) -> PathBuf {
    settings_path_for(AgentKind::Claude, home)
}

fn quote(path: &Path) -> String {
    let p = path.to_string_lossy();
    if p.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+=:@".contains(c))
    {
        p.into_owned()
    } else {
        format!("'{}'", p.replace('\'', "'\\''"))
    }
}

fn entry(matcher: Option<&str>, name: Option<&str>, command: String, timeout: u32) -> Value {
    let mut hook = json!({ "type": "command", "command": command, "timeout": timeout });
    if let Some(n) = name {
        hook["name"] = json!(n);
    }
    let mut e = json!({ "hooks": [hook] });
    if let Some(m) = matcher {
        e["matcher"] = json!(m);
    }
    e
}

fn is_ours(entry: &Value) -> bool {
    entry
        .get("hooks")
        .and_then(Value::as_array)
        .is_some_and(|hooks| {
            hooks.iter().any(|h| {
                h.get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|c| c.contains(MARK))
            })
        })
}

fn claude_ours(bin: &str) -> Vec<(&'static str, Value)> {
    let run = |ev: &str| format!("{bin} space hook {ev}");
    vec![
        (
            "SessionStart",
            entry(
                Some("startup|resume"),
                None,
                run("session-start"),
                HOOK_TIMEOUT_SECS,
            ),
        ),
        (
            "UserPromptSubmit",
            entry(None, None, run("prompt"), HOOK_TIMEOUT_SECS),
        ),
        (
            "PreToolUse",
            entry(
                Some(CLAUDE_EDIT_TOOLS),
                None,
                run("pre-edit"),
                HOOK_TIMEOUT_SECS,
            ),
        ),
        (
            "PostToolUse",
            entry(
                Some(CLAUDE_EDIT_TOOLS),
                None,
                run("post-edit"),
                HOOK_TIMEOUT_SECS,
            ),
        ),
    ]
}

fn codex_ours(bin: &str) -> Vec<(&'static str, Value)> {
    let run = |ev: &str| format!("{bin} space hook --agent codex {ev}");
    vec![
        (
            "SessionStart",
            entry(
                Some("startup|resume"),
                None,
                run("session-start"),
                HOOK_TIMEOUT_SECS,
            ),
        ),
        (
            "UserPromptSubmit",
            entry(None, None, run("prompt"), HOOK_TIMEOUT_SECS),
        ),
        (
            "PreToolUse",
            entry(
                Some(CODEX_EDIT_TOOLS),
                None,
                run("pre-edit"),
                HOOK_TIMEOUT_SECS,
            ),
        ),
        (
            "PostToolUse",
            entry(
                Some(CODEX_EDIT_TOOLS),
                None,
                run("post-edit"),
                HOOK_TIMEOUT_SECS,
            ),
        ),
    ]
}

fn gemini_ours(bin: &str) -> Vec<(&'static str, Value)> {
    let run = |ev: &str| format!("{bin} space hook --agent gemini {ev}");
    vec![
        (
            "SessionStart",
            entry(
                Some("*"),
                Some("hq-space-session-start"),
                run("session-start"),
                GEMINI_HOOK_TIMEOUT_MS,
            ),
        ),
        (
            "BeforeAgent",
            entry(
                None,
                Some("hq-space-prompt"),
                run("prompt"),
                GEMINI_HOOK_TIMEOUT_MS,
            ),
        ),
        (
            "BeforeTool",
            entry(
                Some(GEMINI_EDIT_TOOLS),
                Some("hq-space-pre-edit"),
                run("pre-edit"),
                GEMINI_HOOK_TIMEOUT_MS,
            ),
        ),
        (
            "AfterTool",
            entry(
                Some(GEMINI_EDIT_TOOLS),
                Some("hq-space-post-edit"),
                run("post-edit"),
                GEMINI_HOOK_TIMEOUT_MS,
            ),
        ),
    ]
}

/// The managed events with our entry for each.
fn ours(agent: AgentKind, hq: &Path) -> Vec<(&'static str, Value)> {
    let bin = quote(hq);
    match agent {
        AgentKind::Claude => claude_ours(&bin),
        AgentKind::Codex => codex_ours(&bin),
        AgentKind::Gemini => gemini_ours(&bin),
    }
}

/// Whether all managed entries for `agent` are in `settings`.
pub fn is_on_for(agent: AgentKind, settings: &Value) -> bool {
    agent.events().iter().all(|ev| {
        settings
            .pointer(&format!("/hooks/{ev}"))
            .and_then(Value::as_array)
            .is_some_and(|list| list.iter().any(is_ours))
    })
}

/// Whether all Claude Code managed entries are in `settings`.
pub fn is_on(settings: &Value) -> bool {
    is_on_for(AgentKind::Claude, settings)
}

/// `settings` with `agent`'s entries in place of any of ours that were there, everything else as it was.
pub fn turned_on_for(agent: AgentKind, settings: &Value, hq: &Path) -> Result<Value> {
    let mut next = turned_off_for(agent, settings)?;
    let root = next
        .as_object_mut()
        .context("the settings file is not a JSON object")?;
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("\"hooks\" in the settings file is not an object")?;
    for (event, entry) in ours(agent, hq) {
        hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .with_context(|| format!("\"hooks.{event}\" in the settings file is not a list"))?
            .push(entry);
    }
    Ok(next)
}

/// `settings` with Claude Code's entries in place of any of ours that were there.
pub fn turned_on(settings: &Value, hq: &Path) -> Result<Value> {
    turned_on_for(AgentKind::Claude, settings, hq)
}

/// `settings` without `agent`'s managed entries. A list that ours was the only thing in goes too.
pub fn turned_off_for(agent: AgentKind, settings: &Value) -> Result<Value> {
    let mut next = settings.clone();
    let Some(root) = next.as_object_mut() else {
        bail!("the settings file is not a JSON object");
    };
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else {
        return Ok(next);
    };
    for event in agent.events() {
        let Some(list) = hooks.get_mut(*event).and_then(Value::as_array_mut) else {
            continue;
        };
        list.retain(|e| !is_ours(e));
        if list.is_empty() {
            hooks.remove(*event);
        }
    }
    if hooks.is_empty() {
        root.remove("hooks");
    }
    Ok(next)
}

/// `settings` without Claude Code's managed entries.
pub fn turned_off(settings: &Value) -> Result<Value> {
    turned_off_for(AgentKind::Claude, settings)
}

fn read(file: &Path) -> Result<Value> {
    match std::fs::read_to_string(file) {
        Ok(text) if text.trim().is_empty() => Ok(json!({})),
        Ok(text) => serde_json::from_str(&text).with_context(|| {
            format!(
                "{} is not valid JSON, so it was left alone; fix it and try again",
                file.display()
            )
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e).with_context(|| format!("could not read {}", file.display())),
    }
}

/// Where one agent's switch stands in `file`.
pub fn status_for(agent: AgentKind, file: &Path) -> AgentAwareness {
    let (on, problem) = match read(file) {
        Ok(settings) => (is_on_for(agent, &settings), None),
        Err(e) => (false, Some(format!("{e:#}"))),
    };
    AgentAwareness {
        agent,
        on,
        file: file.display().to_string(),
        problem,
    }
}

/// Where every supported agent's switch stands under `home`.
pub fn status_all(home: &Path) -> AwarenessView {
    let agents: Vec<AgentAwareness> = AgentKind::ALL
        .iter()
        .map(|&agent| status_for(agent, &settings_path_for(agent, home)))
        .collect();
    let claude = &agents[0];
    AwarenessView {
        on: claude.on,
        file: claude.file.clone(),
        problem: claude.problem.clone(),
        agents,
    }
}

/// Where Claude Code's switch stands in `file`.
pub fn status(file: &Path) -> AwarenessView {
    let claude = status_for(AgentKind::Claude, file);
    AwarenessView {
        on: claude.on,
        file: claude.file.clone(),
        problem: claude.problem.clone(),
        agents: vec![claude],
    }
}

/// Turns `agent`'s hooks on or off in `file`. The first change keeps the file as it was beside it
/// (`<name>.hq-backup`); the new file is written whole and swapped into place.
pub fn set_for(agent: AgentKind, file: &Path, on: bool, hq: &Path) -> Result<()> {
    if on && !hq.is_absolute() {
        bail!("HQ's own program was not found; set its path in Settings, then try again");
    }
    let before = read(file)?;
    let after = if on {
        turned_on_for(agent, &before, hq)?
    } else {
        turned_off_for(agent, &before)?
    };
    if after == before {
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if file.exists() {
        let backup = file.with_extension("json.hq-backup");
        if !backup.exists() {
            std::fs::copy(file, &backup).context("could not keep a copy of the settings file")?;
        }
    }
    let tmp = file.with_extension("json.hq-new");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&after)?)?;
    std::fs::rename(&tmp, file).context("could not write the settings file")
}

/// Turns Claude Code's hooks on or off in `file`.
pub fn set(file: &Path, on: bool, hq: &Path) -> Result<()> {
    set_for(AgentKind::Claude, file, on, hq)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HQ: &str = "/Applications/Agent HQ/hq";

    fn theirs() -> Value {
        json!({
            "model": "opus",
            "hooks": {
                "PreToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "audit.sh" }] }],
                "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "tag-prompt.sh" }] }],
                "Stop": [{ "hooks": [{ "type": "command", "command": "ding" }] }]
            }
        })
    }

    #[test]
    fn on_adds_ours_beside_theirs_and_off_takes_exactly_ours_out() {
        let on = turned_on(&theirs(), Path::new(HQ)).unwrap();
        assert!(is_on(&on));
        assert!(!is_on(&theirs()));
        assert_eq!(on["model"], "opus");
        assert_eq!(on["hooks"]["Stop"], theirs()["hooks"]["Stop"]);
        assert_eq!(on["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
        assert_eq!(
            on["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "audit.sh"
        );
        assert_eq!(on["hooks"]["UserPromptSubmit"].as_array().unwrap().len(), 2);
        assert_eq!(
            on["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"],
            "tag-prompt.sh"
        );
        assert!(on["hooks"]["UserPromptSubmit"][1].get("matcher").is_none());
        assert_eq!(
            on["hooks"]["UserPromptSubmit"][1]["hooks"][0]["command"],
            "'/Applications/Agent HQ/hq' space hook prompt"
        );
        let command = on["hooks"]["PostToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert_eq!(command, "'/Applications/Agent HQ/hq' space hook post-edit");
        assert_eq!(turned_off(&on).unwrap(), theirs());
    }

    #[test]
    fn existing_three_event_install_upgrades_cleanly_when_turned_on() {
        let mut legacy = turned_on(&theirs(), Path::new(HQ)).unwrap();
        legacy["hooks"]["UserPromptSubmit"]
            .as_array_mut()
            .unwrap()
            .retain(|e| !is_ours(e));
        assert!(!is_on(&legacy));

        let upgraded = turned_on(&legacy, Path::new(HQ)).unwrap();
        assert!(is_on(&upgraded));
        for event in CLAUDE_EVENTS {
            let ours_count = upgraded["hooks"][event]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| is_ours(e))
                .count();
            assert_eq!(ours_count, 1, "expected one managed hook for {event}");
        }
        assert_eq!(turned_off(&upgraded).unwrap(), theirs());
    }

    #[test]
    fn turning_on_twice_does_not_double_up_and_off_from_nothing_is_nothing() {
        let once = turned_on(&json!({}), Path::new("/usr/local/bin/hq")).unwrap();
        let twice = turned_on(&once, Path::new("/usr/local/bin/hq")).unwrap();
        assert_eq!(once, twice);
        assert_eq!(turned_off(&once).unwrap(), json!({}));
        assert_eq!(turned_off(&json!({})).unwrap(), json!({}));
    }

    #[test]
    fn a_settings_file_of_another_shape_is_refused_not_replaced() {
        assert!(turned_on(&json!([1]), Path::new("/x/hq")).is_err());
        assert!(turned_on(&json!({"hooks": 3}), Path::new("/x/hq")).is_err());
        assert!(turned_on(&json!({"hooks": {"PreToolUse": {}}}), Path::new("/x/hq")).is_err());
    }

    #[test]
    fn the_file_is_kept_once_written_whole_and_a_broken_one_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".claude").join("settings.json");
        assert_eq!(
            status(&file),
            AwarenessView {
                on: false,
                file: file.display().to_string(),
                problem: None,
                agents: vec![AgentAwareness {
                    agent: AgentKind::Claude,
                    on: false,
                    file: file.display().to_string(),
                    problem: None,
                }],
            }
        );
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, serde_json::to_vec(&theirs()).unwrap()).unwrap();
        set(&file, true, Path::new("/x/hq")).unwrap();
        assert!(status(&file).on);
        let backup = file.with_extension("json.hq-backup");
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&backup).unwrap()).unwrap(),
            theirs()
        );
        set(&file, false, Path::new("/x/hq")).unwrap();
        assert!(!status(&file).on);
        // The copy is of the file as it was before the first change, and stays so.
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&backup).unwrap()).unwrap(),
            theirs()
        );
        std::fs::write(&file, "{ not json").unwrap();
        assert!(set(&file, true, Path::new("/x/hq")).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
        assert!(status(&file).problem.is_some());
        assert!(set(&file, true, Path::new("hq")).is_err());
    }

    fn foreign_for(agent: AgentKind) -> Value {
        match agent {
            AgentKind::Claude | AgentKind::Codex => theirs(),
            AgentKind::Gemini => json!({
                "theme": "default",
                "hooks": {
                    "BeforeTool": [{ "matcher": "run_shell_command", "hooks": [{ "name": "audit", "type": "command", "command": "audit.sh", "timeout": 5000 }] }],
                    "BeforeAgent": [{ "hooks": [{ "name": "tag", "type": "command", "command": "tag.sh", "timeout": 5000 }] }],
                    "SessionEnd": [{ "hooks": [{ "name": "bye", "type": "command", "command": "bye.sh" }] }]
                }
            }),
        }
    }

    #[test]
    fn every_agent_round_trips_foreign_hooks_and_is_idempotent() {
        let hq = Path::new(HQ);
        for agent in AgentKind::ALL {
            let foreign = foreign_for(agent);
            let once = turned_on_for(agent, &foreign, hq).unwrap();
            assert!(is_on_for(agent, &once), "{agent:?} should be on");
            assert!(!is_on_for(agent, &foreign), "{agent:?} started off");

            let twice = turned_on_for(agent, &once, hq).unwrap();
            assert_eq!(once, twice, "{agent:?} install twice must not duplicate");
            for ev in agent.events() {
                let count = twice["hooks"][ev]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|e| is_ours(e))
                    .count();
                assert_eq!(count, 1, "{agent:?} expected one managed entry for {ev}");
            }

            let removed = turned_off_for(agent, &twice).unwrap();
            assert_eq!(
                removed, foreign,
                "{agent:?} remove must restore foreign config"
            );
        }
    }

    #[test]
    fn codex_and_gemini_entries_match_documented_shapes_and_file_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let hq = Path::new("/usr/local/bin/hq");

        let codex_file = dir.path().join(".codex").join("hooks.json");
        std::fs::create_dir_all(codex_file.parent().unwrap()).unwrap();
        std::fs::write(&codex_file, serde_json::to_vec(&theirs()).unwrap()).unwrap();
        set_for(AgentKind::Codex, &codex_file, true, hq).unwrap();
        assert!(status_for(AgentKind::Codex, &codex_file).on);
        let codex_json: Value =
            serde_json::from_slice(&std::fs::read(&codex_file).unwrap()).unwrap();
        let codex_pre = codex_json["hooks"]["PreToolUse"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| is_ours(e))
            .unwrap();
        assert_eq!(codex_pre["matcher"], CODEX_EDIT_TOOLS);
        assert_eq!(
            codex_pre["hooks"][0]["command"],
            "/usr/local/bin/hq space hook --agent codex pre-edit"
        );
        assert_eq!(codex_pre["hooks"][0]["timeout"], HOOK_TIMEOUT_SECS);
        set_for(AgentKind::Codex, &codex_file, false, hq).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&codex_file).unwrap()).unwrap(),
            theirs()
        );

        let gemini_file = dir.path().join(".gemini").join("settings.json");
        let gemini_foreign = foreign_for(AgentKind::Gemini);
        std::fs::create_dir_all(gemini_file.parent().unwrap()).unwrap();
        std::fs::write(&gemini_file, serde_json::to_vec(&gemini_foreign).unwrap()).unwrap();
        set_for(AgentKind::Gemini, &gemini_file, true, hq).unwrap();
        assert!(status_for(AgentKind::Gemini, &gemini_file).on);
        let gemini_json: Value =
            serde_json::from_slice(&std::fs::read(&gemini_file).unwrap()).unwrap();
        let gemini_pre = gemini_json["hooks"]["BeforeTool"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| is_ours(e))
            .unwrap();
        assert_eq!(gemini_pre["matcher"], GEMINI_EDIT_TOOLS);
        assert_eq!(
            gemini_pre["hooks"][0]["command"],
            "/usr/local/bin/hq space hook --agent gemini pre-edit"
        );
        assert_eq!(gemini_pre["hooks"][0]["timeout"], GEMINI_HOOK_TIMEOUT_MS);
        set_for(AgentKind::Gemini, &gemini_file, false, hq).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&gemini_file).unwrap()).unwrap(),
            gemini_foreign
        );
    }
}
