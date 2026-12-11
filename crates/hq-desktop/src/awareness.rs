//! The switch that lets Claude Code hear about the other agents in its space. It adds four hooks
//! to Claude Code's own settings file (`~/.claude/settings.json`) that run `hq space hook ...`:
//! one tells a session that starts beside other agents who they are, one reports joins and leaves
//! on the next prompt, and the other two note which files an agent writes and warn the next agent
//! about to edit the same file. Nothing here runs unless the person turns the switch on; turning it
//! off takes exactly these entries out again. Other settings, and other hooks, are never touched,
//! and a file that does not parse is left alone.

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// What identifies a hook entry as ours when it is read back.
const MARK: &str = " space hook ";
const EDIT_TOOLS: &str = "Edit|Write|MultiEdit|NotebookEdit";
const HOOK_TIMEOUT_SECS: u32 = 5;
const EVENTS: [&str; 4] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AwarenessView {
    pub on: bool,
    /// The settings file the switch edits.
    pub file: String,
    /// Why the switch cannot be used (the file does not parse, there is no `hq` path), if so.
    pub problem: Option<String>,
}

/// Claude Code's settings file: under `CLAUDE_CONFIG_DIR` when set, else `~/.claude`.
pub fn settings_path(home: &Path) -> PathBuf {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("settings.json"),
        _ => home.join(".claude").join("settings.json"),
    }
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

fn entry(matcher: Option<&str>, command: String, timeout: u32) -> Value {
    let mut e = json!({ "hooks": [{ "type": "command", "command": command, "timeout": timeout }] });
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

/// The managed events with our entry for each.
fn ours(hq: &Path) -> [(&'static str, Value); 4] {
    let run = |event: &str| format!("{} space hook {event}", quote(hq));
    [
        (
            "SessionStart",
            entry(
                Some("startup|resume"),
                run("session-start"),
                HOOK_TIMEOUT_SECS,
            ),
        ),
        (
            "UserPromptSubmit",
            entry(None, run("prompt"), HOOK_TIMEOUT_SECS),
        ),
        (
            "PreToolUse",
            entry(Some(EDIT_TOOLS), run("pre-edit"), HOOK_TIMEOUT_SECS),
        ),
        (
            "PostToolUse",
            entry(Some(EDIT_TOOLS), run("post-edit"), HOOK_TIMEOUT_SECS),
        ),
    ]
}

/// Whether all managed entries are in `settings`.
pub fn is_on(settings: &Value) -> bool {
    EVENTS.iter().all(|ev| {
        settings
            .pointer(&format!("/hooks/{ev}"))
            .and_then(Value::as_array)
            .is_some_and(|list| list.iter().any(is_ours))
    })
}

/// `settings` with our entries in place of any of ours that were there, everything else as it was.
pub fn turned_on(settings: &Value, hq: &Path) -> Result<Value> {
    let mut next = turned_off(settings)?;
    let root = next
        .as_object_mut()
        .context("the settings file is not a JSON object")?;
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("\"hooks\" in the settings file is not an object")?;
    for (event, entry) in ours(hq) {
        hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .with_context(|| format!("\"hooks.{event}\" in the settings file is not a list"))?
            .push(entry);
    }
    Ok(next)
}

/// `settings` without our entries. A list that ours was the only thing in goes too.
pub fn turned_off(settings: &Value) -> Result<Value> {
    let mut next = settings.clone();
    let Some(root) = next.as_object_mut() else {
        bail!("the settings file is not a JSON object");
    };
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else {
        return Ok(next);
    };
    for event in EVENTS {
        let Some(list) = hooks.get_mut(event).and_then(Value::as_array_mut) else {
            continue;
        };
        list.retain(|e| !is_ours(e));
        if list.is_empty() {
            hooks.remove(event);
        }
    }
    if hooks.is_empty() {
        root.remove("hooks");
    }
    Ok(next)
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

/// Where the switch stands.
pub fn status(file: &Path) -> AwarenessView {
    let (on, problem) = match read(file) {
        Ok(settings) => (is_on(&settings), None),
        Err(e) => (false, Some(format!("{e:#}"))),
    };
    AwarenessView {
        on,
        file: file.display().to_string(),
        problem,
    }
}

/// Turns the hooks on or off in `file`. The first change keeps the file as it was beside it
/// (`settings.json.hq-backup`); the new file is written whole and swapped into place.
pub fn set(file: &Path, on: bool, hq: &Path) -> Result<()> {
    if on && !hq.is_absolute() {
        bail!("HQ's own program was not found; set its path in Settings, then try again");
    }
    let before = read(file)?;
    let after = if on {
        turned_on(&before, hq)?
    } else {
        turned_off(&before)?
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
        for event in EVENTS {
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
                problem: None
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
}
