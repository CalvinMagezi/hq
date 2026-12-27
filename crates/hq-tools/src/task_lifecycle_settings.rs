//! `task_lifecycle_set`: the owner switching on how HQ closes tasks, from the chat.
//!
//! It sets six keys and nothing else: `tasks.require_lease`, `tasks.stale_pass`, `tasks.tidy.mode`,
//! `tasks.verification.mode`, `tasks.verification.enforce_tiers` and `tasks.verification.local_pass`. `config_edit` cannot
//! reach them (it sets only the keys in its own list), and sending the owner to a YAML file for a switch
//! they asked HQ for is the wrong shape for a phone.
//!
//! A change runs only when the owner approved exactly that call. The approval layer
//! (`hq-agent::governance`) asks the owner, and once they say yes it sets [`APPROVED_ARG`] to this
//! process's secret from [`attestation`]. Every other path (a sub-agent, a Drive or follow-up
//! turn, the MCP gateway, a bypass-permissions session, a model that guesses the argument) has no
//! way to learn the secret, so the tool refuses. Reading the values asks nobody.
//!
//! The file edit is line based so the owner's comments and the rest of the file stay as they
//! are, and it is checked by parsing both sides: the new file must equal the old one with only
//! the asked keys changed, or nothing is written.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::config::{HqConfig, TasksConfig};
use hq_core::types::ValidationResult;
use serde_json::{Value, json};

use hq_tool_api::registry::HqTool;

pub const TOOL: &str = "task_lifecycle_set";
pub use crate::owner_attestation::{APPROVED_ARG, attestation};
const READ_ACTION: &str = "get";
const SET_ACTION: &str = "set";

const STALE_PASS_VALUES: &[&str] = &["off", "report", "apply"];
const MODE_VALUES: &[&str] = &["off", "shadow", "enforce"];
const LEASE_VALUES: &[&str] = &["off", "warn", "enforce"];

/// Whether a call to this tool changes anything (so it needs the owner).
pub fn changes_settings(action: &str) -> bool {
    action != READ_ACTION
}

pub struct TaskLifecycleSetTool;

/// One key to set: where it lives in the file, and the value as one line of YAML.
struct Change {
    path: &'static [&'static str],
    rendered: String,
    value: serde_yaml::Value,
}

fn requested_changes(args: &Value) -> Result<Vec<Change>> {
    let mut out = Vec::new();
    if let Some(v) = args.get("require_lease") {
        let s = one_of(v, LEASE_VALUES, "require_lease")?;
        out.push(Change {
            path: &["tasks", "require_lease"],
            rendered: s.to_string(),
            value: s.into(),
        });
    }
    if let Some(v) = args.get("stale_pass") {
        let s = one_of(v, STALE_PASS_VALUES, "stale_pass")?;
        out.push(Change {
            path: &["tasks", "stale_pass"],
            rendered: s.to_string(),
            value: s.into(),
        });
    }
    if let Some(v) = args.get("tidy") {
        let s = one_of(v, STALE_PASS_VALUES, "tidy")?;
        out.push(Change {
            path: &["tasks", "tidy", "mode"],
            rendered: s.to_string(),
            value: s.into(),
        });
    }
    if let Some(v) = args.get("verification_mode") {
        let s = one_of(v, MODE_VALUES, "verification_mode")?;
        out.push(Change {
            path: &["tasks", "verification", "mode"],
            rendered: s.to_string(),
            value: s.into(),
        });
    }
    if let Some(v) = args.get("enforce_tiers") {
        let mut tiers: Vec<u8> = Vec::new();
        for t in v.as_array().into_iter().flatten() {
            match t.as_u64() {
                Some(n @ 0..=2) => tiers.push(n as u8),
                _ => bail!("enforce_tiers holds only 0, 1 and 2"),
            }
        }
        tiers.sort_unstable();
        tiers.dedup();
        if tiers.is_empty() {
            bail!("enforce_tiers needs at least one of 0, 1, 2");
        }
        out.push(Change {
            path: &["tasks", "verification", "enforce_tiers"],
            rendered: format!(
                "[{}]",
                tiers
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            value: serde_yaml::Value::Sequence(tiers.iter().map(|t| (*t as u64).into()).collect()),
        });
    }
    if let Some(v) = args.get("local_pass") {
        let Some(b) = v.as_bool() else {
            bail!("local_pass is true or false");
        };
        out.push(Change {
            path: &["tasks", "verification", "local_pass"],
            rendered: b.to_string(),
            value: b.into(),
        });
    }
    if out.is_empty() {
        bail!(
            "set needs at least one of require_lease, stale_pass, tidy, verification_mode, enforce_tiers, local_pass"
        );
    }
    Ok(out)
}

fn one_of<'a>(v: &'a Value, allowed: &[&str], name: &str) -> Result<&'a str> {
    match v.as_str() {
        Some(s) if allowed.contains(&s) => Ok(s),
        _ => bail!("{name} is one of: {}", allowed.join(", ")),
    }
}

pub(crate) fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

pub(crate) fn is_blank_or_comment(line: &str) -> bool {
    let t = line.trim();
    t.is_empty() || t.starts_with('#')
}

/// The line of `key:` at exactly `indent` within `from..to`.
pub(crate) fn locate(
    lines: &[String],
    from: usize,
    to: usize,
    indent: usize,
    key: &str,
) -> Option<usize> {
    (from..to).find(|&i| {
        let line = &lines[i];
        if is_blank_or_comment(line) || indent_of(line) != indent {
            return false;
        }
        line[indent..]
            .strip_prefix(key)
            .and_then(|rest| rest.strip_prefix(':'))
            .is_some_and(|after| after.is_empty() || after.starts_with(' '))
    })
}

/// One past the last real line of the block that starts at `i`.
pub(crate) fn block_end(lines: &[String], i: usize, indent: usize, to: usize) -> usize {
    let mut end = i + 1;
    let mut j = i + 1;
    while j < to {
        let line = &lines[j];
        if is_blank_or_comment(line) {
            j += 1;
        } else if indent_of(line) > indent {
            j += 1;
            end = j;
        } else {
            break;
        }
    }
    end
}

fn is_item(line: &str, indent: usize) -> bool {
    let rest = &line[indent..];
    rest == "-" || rest.starts_with("- ")
}

/// One past the last line of a block sequence under the key at `i`, whose items sit deeper than
/// the key or at its own indent (both are YAML), when that is all the block holds. A key with
/// nothing under it ends at its own line.
fn block_sequence_end(lines: &[String], i: usize, indent: usize, to: usize) -> Option<usize> {
    let Some(first) = (i + 1..to).find(|&j| !is_blank_or_comment(&lines[j])) else {
        return Some(i + 1);
    };
    let item_indent = indent_of(&lines[first]);
    if item_indent <= indent && !(item_indent == indent && is_item(&lines[first], indent)) {
        return Some(i + 1);
    }
    if !is_item(&lines[first], item_indent) {
        return None;
    }
    let mut end = first + 1;
    for (j, line) in lines.iter().enumerate().take(to).skip(first + 1) {
        if is_blank_or_comment(line) {
            continue;
        }
        let at = indent_of(line);
        if at == item_indent && is_item(line, at) {
            end = j + 1;
        } else if at <= indent {
            break;
        } else {
            return None;
        }
    }
    Some(end)
}

/// The text after `key:` on a line, without a trailing comment.
fn inline_value(line: &str, indent: usize, key: &str) -> String {
    let rest = &line[indent + key.len() + 1..];
    let rest = rest.split(" #").next().unwrap_or("");
    rest.trim().to_string()
}

fn apply(
    lines: &mut Vec<String>,
    from: usize,
    to: usize,
    indent: usize,
    path: &[&str],
    rendered: &str,
) -> Result<()> {
    let key = path[0];
    match locate(lines, from, to, indent, key) {
        None => {
            for (depth, k) in path.iter().enumerate() {
                let pad = " ".repeat(indent + 2 * depth);
                let line = if depth + 1 == path.len() {
                    format!("{pad}{k}: {rendered}")
                } else {
                    format!("{pad}{k}:")
                };
                lines.insert(to + depth, line);
            }
            Ok(())
        }
        Some(i) => {
            let end = block_end(lines, i, indent, to);
            let inline = inline_value(&lines[i], indent, key);
            if path.len() == 1
                && inline.is_empty()
                && rendered.starts_with('[')
                && let Some(seq_end) = block_sequence_end(lines, i, indent, to)
            {
                lines.splice(
                    i..seq_end,
                    [format!("{}{key}: {rendered}", " ".repeat(indent))],
                );
                return Ok(());
            }
            if path.len() == 1 {
                if end != i + 1 || inline.is_empty() || inline.starts_with(['|', '>', '&', '*']) {
                    bail!(
                        "`{key}` is written over several lines in the config file; edit it there"
                    );
                }
                lines[i] = format!("{}{key}: {rendered}", " ".repeat(indent));
                return Ok(());
            }
            if !inline.is_empty() {
                bail!("`{key}` is written on one line in the config file; edit it there");
            }
            let child_indent = (i + 1..end)
                .find(|&j| !is_blank_or_comment(&lines[j]))
                .map(|j| indent_of(&lines[j]))
                .unwrap_or(indent + 2);
            apply(lines, i + 1, end, child_indent, &path[1..], rendered)
        }
    }
}

pub(crate) fn set_in_value(
    root: &mut serde_yaml::Value,
    path: &[&str],
    value: serde_yaml::Value,
) -> bool {
    if root.is_null() {
        *root = serde_yaml::Value::Mapping(Default::default());
    }
    let Some(map) = root.as_mapping_mut() else {
        return false;
    };
    let key = serde_yaml::Value::from(path[0]);
    if path.len() == 1 {
        map.insert(key, value);
        return true;
    }
    let child = map.entry(key).or_insert(serde_yaml::Value::Null);
    set_in_value(child, &path[1..], value)
}

/// `content` with the changes made, or why it cannot be done safely.
pub fn edit_config_text(
    content: &str,
    changes: &[(&[&str], String, serde_yaml::Value)],
) -> Result<String> {
    let before: serde_yaml::Value = if content.trim().is_empty() {
        serde_yaml::Value::Null
    } else {
        serde_yaml::from_str(content)
            .map_err(|e| anyhow::anyhow!("the config file does not parse as YAML: {e}"))?
    };
    let mut expected = before.clone();
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    for (path, rendered, value) in changes {
        if !set_in_value(&mut expected, path, value.clone()) {
            bail!("the config file's top level is not a mapping");
        }
        let to = lines.len();
        apply(&mut lines, 0, to, 0, path, rendered)?;
    }
    let mut text = lines.join("\n");
    text.push('\n');
    let after: serde_yaml::Value = serde_yaml::from_str(&text)
        .map_err(|e| anyhow::anyhow!("the edit would not parse, so nothing was written: {e}"))?;
    if after != expected {
        bail!("the edit would change more than the asked keys, so nothing was written");
    }
    Ok(text)
}

fn current_values(tasks: &TasksConfig) -> Value {
    let v = &tasks.verification;
    json!({
        "require_lease": serde_json::to_value(tasks.require_lease).unwrap_or(Value::Null),
        "stale_pass": serde_json::to_value(tasks.stale_pass).unwrap_or(Value::Null),
        "tidy": serde_json::to_value(tasks.tidy.mode).unwrap_or(Value::Null),
        "verification_mode": serde_json::to_value(v.mode).unwrap_or(Value::Null),
        "enforce_tiers": v.enforce_tiers,
        "local_pass": v.local_pass,
    })
}

/// The `tasks:` section of the file, with defaults for anything it leaves out.
fn read_tasks(path: &std::path::Path) -> Result<TasksConfig> {
    let text = if path.exists() {
        std::fs::read_to_string(path)?
    } else {
        String::new()
    };
    let root: serde_yaml::Value = if text.trim().is_empty() {
        serde_yaml::Value::Null
    } else {
        serde_yaml::from_str(&text)?
    };
    match root.get("tasks") {
        Some(tasks) if !tasks.is_null() => Ok(serde_yaml::from_value(tasks.clone())?),
        _ => Ok(serde_yaml::from_value(serde_yaml::Value::Mapping(
            Default::default(),
        ))?),
    }
}

#[async_trait]
impl HqTool for TaskLifecycleSetTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "Turn task housekeeping on or off, or read it: whether agents must claim a task before \
         working on it (require_lease), HQ closing tasks on its own with the daily stale pass, and \
         completion verification (mode, tiers, the local pass for merged green code). Sets only \
         those keys. A change waits for the owner's approval in chat; reading does not."
    }

    fn search_hint(&self) -> Option<&str> {
        Some("turn on task housekeeping: daily stale task pass, auto-complete finished tasks")
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["action"],
            "properties": {
                "action": {"type": "string", "enum": ["get", "set"]},
                "require_lease": {"type": "string", "enum": LEASE_VALUES,
                    "description": "tasks.require_lease: warn or refuse an agent that works a task unclaimed (after a restart)"},
                "stale_pass": {"type": "string", "enum": STALE_PASS_VALUES,
                    "description": "tasks.stale_pass: report only notes idle in-progress tasks, apply releases them"},
                "tidy": {"type": "string", "enum": STALE_PASS_VALUES,
                    "description": "tasks.tidy.mode: apply shelves quiet to-dos, releases stuck blocks and sends finished parents to review"},
                "verification_mode": {"type": "string", "enum": MODE_VALUES,
                    "description": "tasks.verification.mode"},
                "enforce_tiers": {"type": "array", "items": {"type": "integer", "enum": [0, 1, 2]},
                    "description": "tasks.verification.enforce_tiers: the risk tiers whose completion is gated"},
                "local_pass": {"type": "boolean",
                    "description": "tasks.verification.local_pass: finish merged, green-check code tasks with no model"}
            }
        })
    }

    fn category(&self) -> &str {
        "config"
    }

    /// Runs before the owner is asked, so a call that could only fail costs them no tap.
    async fn validate(&self, args: &Value) -> ValidationResult {
        let check = match args.get("action").and_then(Value::as_str) {
            Some(READ_ACTION) => Ok(()),
            Some(SET_ACTION) => requested_changes(args).map(|_| ()),
            _ => Err(anyhow::anyhow!(
                "action is one of: {READ_ACTION}, {SET_ACTION}"
            )),
        };
        match check {
            Ok(()) => ValidationResult::ok(),
            Err(e) => ValidationResult::block(e.to_string(), 0),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        run(&HqConfig::config_file_path(), &args)
    }
}

/// The tool against one config file.
fn run(path: &std::path::Path, args: &Value) -> Result<Value> {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing action"))?;
    match action {
        READ_ACTION => {
            let tasks = read_tasks(path)?;
            Ok(json!({"current": current_values(&tasks)}))
        }
        SET_ACTION => {
            if args.get(APPROVED_ARG).and_then(Value::as_str) != Some(attestation()) {
                bail!(
                    "this change is made only after the owner approves it in chat; \
                     nothing was changed"
                );
            }
            let changes = requested_changes(args)?;
            let content = if path.exists() {
                std::fs::read_to_string(path)?
            } else {
                String::new()
            };
            let edits: Vec<_> = changes
                .iter()
                .map(|c| (c.path, c.rendered.clone(), c.value.clone()))
                .collect();
            let text = edit_config_text(&content, &edits)?;
            if let Some(parent) = path.parent() {
                hq_core::fs_private::create_private_dir_all(parent)?;
            }
            hq_core::fs_private::write_private(path, &text)?;
            let tasks = read_tasks(path)?;
            Ok(json!({
                "success": true,
                "current": current_values(&tasks),
                "note": "The daemon reloads the config file by itself."
            }))
        }
        other => bail!("unknown action: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(content: &str, args: Value) -> Result<String> {
        let changes = requested_changes(&args)?;
        let edits: Vec<_> = changes
            .iter()
            .map(|c| (c.path, c.rendered.clone(), c.value.clone()))
            .collect();
        edit_config_text(content, &edits)
    }

    fn all_four() -> Value {
        json!({"stale_pass": "apply", "verification_mode": "enforce",
               "enforce_tiers": [1], "local_pass": true})
    }

    #[tokio::test]
    async fn a_change_that_could_only_fail_is_refused_before_the_owner_is_asked() {
        for bad in [
            json!({"action": "set"}),
            json!({"action": "set", "stale_pass": "on"}),
            json!({"action": "set", "enforce_tiers": [7]}),
            json!({"action": "change"}),
        ] {
            let said = TaskLifecycleSetTool.validate(&bad).await;
            assert_ne!(said, ValidationResult::Ok, "{bad}");
        }
        for good in [
            json!({"action": "get"}),
            json!({"action": "set", "tidy": "report"}),
        ] {
            let said = TaskLifecycleSetTool.validate(&good).await;
            assert_eq!(said, ValidationResult::Ok, "{good}");
        }
    }

    #[test]
    fn an_empty_file_gets_the_keys_in_one_tasks_block() {
        let out = edit("", all_four()).unwrap();
        assert_eq!(
            out,
            "tasks:\n  stale_pass: apply\n  verification:\n    mode: enforce\n    enforce_tiers: [1]\n    local_pass: true\n"
        );
        let tasks: TasksConfig = serde_yaml::from_value(
            serde_yaml::from_str::<serde_yaml::Value>(&out).unwrap()["tasks"].clone(),
        )
        .unwrap();
        assert!(tasks.verification.local_pass);
    }

    #[test]
    fn existing_keys_and_comments_around_them_are_kept() {
        let before = "# my config\ntheme: dark\ntasks:\n  # how stale is stale\n  stale_after_hours: 48\n  stale_pass: report # for now\n  verification:\n    mode: shadow\n    veto_hours: 6\nweb_token: abc\n";
        let out = edit(before, all_four()).unwrap();
        assert!(out.starts_with("# my config\ntheme: dark\ntasks:\n  # how stale is stale\n  stale_after_hours: 48\n  stale_pass: apply\n"));
        assert!(out.contains("    mode: enforce\n    veto_hours: 6\n"));
        assert!(out.contains("    enforce_tiers: [1]\n"));
        assert!(out.ends_with("web_token: abc\n"));
        let tasks: TasksConfig = serde_yaml::from_value(
            serde_yaml::from_str::<serde_yaml::Value>(&out).unwrap()["tasks"].clone(),
        )
        .unwrap();
        assert_eq!(tasks.stale_after_hours, 48);
        assert_eq!(tasks.verification.veto_hours, 6);
    }

    #[test]
    fn only_the_asked_keys_change_and_other_sections_are_untouched() {
        let before = "verification_note: x\ntasks:\n  verification:\n    audit_rate: 0.5\nbackends:\n  primary: local\n";
        let out = edit(before, json!({"local_pass": true})).unwrap();
        assert!(
            out.contains(
                "    audit_rate: 0.5\n    local_pass: true\nbackends:\n  primary: local\n"
            )
        );
    }

    #[test]
    fn a_shape_it_cannot_edit_safely_is_refused_and_nothing_changes() {
        for before in [
            "tasks: {stale_pass: report}\n",
            "tasks:\n  stale_pass:\n    - x\n",
            "tasks:\n  verification: {mode: off}\n",
            "tasks: 5\n",
            "- a\n- b\n",
            "a: [unclosed\n",
        ] {
            assert!(edit(before, all_four()).is_err(), "{before:?}");
        }
    }

    #[test]
    fn the_claim_rule_is_one_of_the_keys() {
        let out = edit("", json!({"require_lease": "enforce"})).unwrap();
        assert_eq!(out, "tasks:\n  require_lease: enforce\n");
        let tasks: TasksConfig = serde_yaml::from_value(
            serde_yaml::from_str::<serde_yaml::Value>(&out).unwrap()["tasks"].clone(),
        )
        .unwrap();
        assert_eq!(tasks.require_lease, hq_core::config::LeaseMode::Enforce);
        assert!(requested_changes(&json!({"require_lease": "always"})).is_err());
    }

    #[test]
    fn values_outside_the_closed_sets_are_refused() {
        for bad in [
            json!({"stale_pass": "delete"}),
            json!({"verification_mode": "yolo"}),
            json!({"enforce_tiers": [3]}),
            json!({"enforce_tiers": []}),
            json!({"local_pass": "yes"}),
            json!({}),
            json!({"theme": "dark"}),
        ] {
            assert!(requested_changes(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_set_without_the_runtimes_secret_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.yaml");
        std::fs::write(&file, "theme: dark\n").unwrap();
        for approved in [None, Some(json!(true)), Some(json!("guess"))] {
            let mut args = json!({"action": "set", "stale_pass": "apply"});
            if let Some(a) = approved {
                args[APPROVED_ARG] = a;
            }
            let err = run(&file, &args).unwrap_err();
            assert!(err.to_string().contains("owner approves"), "{err}");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "theme: dark\n");
    }

    #[test]
    fn an_approved_set_writes_only_those_keys_and_get_reads_them_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.yaml");
        std::fs::write(&file, "theme: dark\n").unwrap();
        let mut args = json!({"action": "set"});
        for (k, v) in all_four().as_object().unwrap() {
            args[k] = v.clone();
        }
        args[APPROVED_ARG] = json!(attestation());
        let out = run(&file, &args).unwrap();
        assert_eq!(out["current"]["stale_pass"], "apply");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("theme: dark\ntasks:\n"));
        let got = run(&file, &json!({"action": "get"})).unwrap();
        assert_eq!(got["current"]["local_pass"], true);
        assert_eq!(got["current"]["enforce_tiers"], json!([1]));
    }

    #[test]
    fn get_on_a_missing_file_reports_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let got = run(&dir.path().join("none.yaml"), &json!({"action": "get"})).unwrap();
        assert_eq!(got["current"]["local_pass"], false);
        assert_eq!(got["current"]["stale_pass"], "report");
    }
}
