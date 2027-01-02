//! The opt-in switches that let coding agents (Claude Code, Codex CLI and Antigravity CLI) hear
//! about the other agents in their space. Each switch adds HQ's marked hooks to that agent's own
//! config file (`~/.claude/settings.json`, `~/.codex/hooks.json`, `~/.gemini/config/hooks.json`)
//! running `hq space hook ...`: one tells a session that starts beside other agents who they are,
//! one reports joins and leaves on the next prompt, and the others note which files an agent writes
//! and warn the next agent about to edit the same file (Antigravity has no safe pre-edit hook). Nothing runs unless the person turns a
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
const ANTIGRAVITY_EDIT_TOOLS: &str = "write_file|edit_file";
const HOOK_TIMEOUT_SECS: u32 = 5;
/// Antigravity keys hooks by name, so this one top-level key is everything HQ owns in its file.
const ANTIGRAVITY_HOOK_NAME: &str = "hq-space";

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
const ANTIGRAVITY_EVENTS: [&str; 3] = ["SessionStart", "PreInvocation", "PostToolUse"];

/// Coding agents that support HQ space-awareness hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    #[default]
    Claude,
    Codex,
    Antigravity,
}

impl AgentKind {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Antigravity];

    fn events(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &CLAUDE_EVENTS,
            Self::Codex => &CODEX_EVENTS,
            Self::Antigravity => &ANTIGRAVITY_EVENTS,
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
/// Codex, falling back to `~/.claude/settings.json`, `~/.codex/hooks.json`, and Antigravity's
/// global `~/.gemini/config/hooks.json`.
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
        AgentKind::Antigravity => home.join(".gemini").join("config").join("hooks.json"),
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

/// Claude Code and Codex share event names and hook shape; only the command and edit tools differ.
fn claude_style_ours(run: impl Fn(&str) -> String, edit_tools: &str) -> Vec<(&'static str, Value)> {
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
            entry(Some(edit_tools), None, run("pre-edit"), HOOK_TIMEOUT_SECS),
        ),
        (
            "PostToolUse",
            entry(Some(edit_tools), None, run("post-edit"), HOOK_TIMEOUT_SECS),
        ),
    ]
}

/// HQ's one named Antigravity hook. No PreToolUse: agy denies the edit when that hook answers
/// without a decision, and a decision would override the person's own permissions.
fn antigravity_ours(bin: &str) -> Value {
    let handler = |ev: &str| {
        json!({
            "type": "command",
            "command": format!("{bin} space hook --agent antigravity {ev}"),
            "timeout": HOOK_TIMEOUT_SECS,
        })
    };
    json!({
        "SessionStart": [handler("session-start")],
        "PreInvocation": [handler("prompt")],
        "PostToolUse": [{ "matcher": ANTIGRAVITY_EDIT_TOOLS, "hooks": [handler("post-edit")] }],
    })
}

fn antigravity_is_ours(hook: &Value) -> bool {
    hook.to_string().contains(MARK)
}

/// The managed events with our entry for each.
fn ours(agent: AgentKind, hq: &Path) -> Vec<(&'static str, Value)> {
    let bin = quote(hq);
    match agent {
        AgentKind::Claude => {
            claude_style_ours(|ev| format!("{bin} space hook {ev}"), CLAUDE_EDIT_TOOLS)
        }
        AgentKind::Codex => claude_style_ours(
            |ev| format!("{bin} space hook --agent codex {ev}"),
            CODEX_EDIT_TOOLS,
        ),
        AgentKind::Antigravity => Vec::new(),
    }
}

/// Whether all managed entries for `agent` are in `settings`.
pub fn is_on_for(agent: AgentKind, settings: &Value) -> bool {
    if agent == AgentKind::Antigravity {
        return settings
            .get(ANTIGRAVITY_HOOK_NAME)
            .filter(|h| antigravity_is_ours(h))
            .is_some_and(|h| agent.events().iter().all(|ev| h.get(*ev).is_some()));
    }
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
    if agent == AgentKind::Antigravity {
        if root.contains_key(ANTIGRAVITY_HOOK_NAME) {
            bail!(
                "the hooks file already has a hook named \"{ANTIGRAVITY_HOOK_NAME}\" that HQ did not write"
            );
        }
        root.insert(ANTIGRAVITY_HOOK_NAME.into(), antigravity_ours(&quote(hq)));
        return Ok(next);
    }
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
    if agent == AgentKind::Antigravity {
        if root
            .get(ANTIGRAVITY_HOOK_NAME)
            .is_some_and(antigravity_is_ours)
        {
            root.remove(ANTIGRAVITY_HOOK_NAME);
        }
        return Ok(next);
    }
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
    // The agent may keep keys in this file, so it keeps its own mode and is never looser on the way.
    // A link into a dotfiles folder stays a link.
    let real = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
    hq_core::fs_atomic::write_atomic(&real, &serde_json::to_vec_pretty(&after)?)
        .context("could not write the settings file")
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

    #[cfg(unix)]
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

    /// The settings file can hold keys, so a switch leaves it, and the copy, as private as it was.
    #[cfg(unix)]
    #[test]
    fn a_private_settings_file_stays_private_and_a_link_stays_a_link() {
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("dotfiles.json");
        std::fs::write(&real, serde_json::to_vec(&theirs()).unwrap()).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        let file = dir.path().join("settings.json");
        std::os::unix::fs::symlink(&real, &file).unwrap();
        set(&file, true, Path::new("/x/hq")).unwrap();
        assert!(status(&file).on);
        assert!(file.symlink_metadata().unwrap().is_symlink());
        for path in [real, file.with_extension("json.hq-backup")] {
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{}", path.display());
        }
    }

    fn foreign_for(agent: AgentKind) -> Value {
        match agent {
            AgentKind::Claude | AgentKind::Codex => theirs(),
            AgentKind::Antigravity => json!({
                "state": { "PreInvocation": [{ "type": "command", "command": "state.sh", "timeout": 10 }] },
                "lint": { "PostToolUse": [{ "matcher": "run_command", "hooks": [{ "command": "lint.sh" }] }] }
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
            if agent == AgentKind::Antigravity {
                assert_eq!(twice.as_object().unwrap().len(), 3, "one named hook added");
                assert!(twice[ANTIGRAVITY_HOOK_NAME].get("PreToolUse").is_none());
            }
            for ev in agent
                .events()
                .iter()
                .filter(|_| agent != AgentKind::Antigravity)
            {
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

    #[cfg(unix)]
    #[test]
    fn codex_and_antigravity_entries_match_their_shapes_and_file_roundtrip() {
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

        let agy_file = dir.path().join(".gemini").join("config").join("hooks.json");
        let agy_foreign = foreign_for(AgentKind::Antigravity);
        std::fs::create_dir_all(agy_file.parent().unwrap()).unwrap();
        std::fs::write(&agy_file, serde_json::to_vec(&agy_foreign).unwrap()).unwrap();
        set_for(AgentKind::Antigravity, &agy_file, true, hq).unwrap();
        assert!(status_for(AgentKind::Antigravity, &agy_file).on);
        let agy_json: Value = serde_json::from_slice(&std::fs::read(&agy_file).unwrap()).unwrap();
        let ours = &agy_json[ANTIGRAVITY_HOOK_NAME];
        assert_eq!(
            ours["PreInvocation"][0]["command"],
            "/usr/local/bin/hq space hook --agent antigravity prompt"
        );
        assert_eq!(ours["PostToolUse"][0]["matcher"], ANTIGRAVITY_EDIT_TOOLS);
        assert_eq!(ours["SessionStart"][0]["timeout"], HOOK_TIMEOUT_SECS);
        set_for(AgentKind::Antigravity, &agy_file, false, hq).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&agy_file).unwrap()).unwrap(),
            agy_foreign
        );

        // A hook the person named "hq-space" themselves is never replaced or removed.
        let clash = json!({ ANTIGRAVITY_HOOK_NAME: { "Stop": [{ "command": "mine.sh" }] } });
        assert!(turned_on_for(AgentKind::Antigravity, &clash, hq).is_err());
        assert_eq!(
            turned_off_for(AgentKind::Antigravity, &clash).unwrap(),
            clash
        );
    }
}
