//! Whether a request loses something, decided by HQ's runtime from what the call is, never from
//! the model's words (N17). An approval of a losing request reads "Allow {verb}" in red, and no
//! automatic answer may say yes to it (W15).

use serde_json::Value;

/// The verbs an approval may name, in the words the apps show.
pub const VERBS: &[&str] = &[
    "delete",
    "remove",
    "stop",
    "sign out",
    "revoke",
    "disconnect",
    "drop",
    "overwrite",
];

/// Words in a tool's name or action that mean one of [`VERBS`].
const WORD_VERBS: &[(&str, &str)] = &[
    ("delete", "delete"),
    ("trash", "delete"),
    ("purge", "delete"),
    ("remove", "remove"),
    ("uninstall", "remove"),
    ("stop", "stop"),
    ("kill", "stop"),
    ("revoke", "revoke"),
    ("disconnect", "disconnect"),
    ("drop", "drop"),
    ("overwrite", "overwrite"),
    ("logout", "sign out"),
    ("signout", "sign out"),
];

/// Tools whose `command` argument is a shell command line.
const SHELL_TOOLS: &[&str] = &["bash"];
/// The tool that types its `text` into an open terminal.
const TERMINAL_TOOL: &str = "host_terminal";
/// Tools whose `command` argument is a line of another program's words (`gws`).
const WORDS_TOOLS: &[&str] = &["google_workspace"];

/// The verb for a call to `tool` with `args`, or `None` when it loses nothing.
pub fn tool_verb(tool: &str, args: &Value) -> Option<&'static str> {
    let command = args.get("command").and_then(Value::as_str);
    if SHELL_TOOLS.contains(&tool) {
        return command.and_then(crate::command_policy::losing_verb);
    }
    // A line for a shell HQ keeps open: only its words count, not the tool's `close`.
    if tool == TERMINAL_TOOL {
        let text = args.get("text").and_then(Value::as_str);
        return text.and_then(crate::command_policy::losing_verb);
    }
    if WORDS_TOOLS.contains(&tool)
        && let Some(verb) = command.and_then(words_verb)
    {
        return Some(verb);
    }
    // A list of skill changes loses what any one of its changes loses.
    if tool == "skill_manage"
        && args["action"] == "batch"
        && let Some(changes) = args["changes"].as_array()
    {
        return changes
            .iter()
            .find_map(|c| c["action"].as_str().and_then(name_verb));
    }
    // A remote server's own tool, called through `<name>_call`.
    let inner = args.get("tool").and_then(Value::as_str);
    let action = args.get("action").and_then(Value::as_str);
    [Some(tool), action, inner]
        .into_iter()
        .flatten()
        .find_map(name_verb)
}

/// Sentences fixed per tool name. The tool's name is the runtime's own category; nothing the
/// model wrote in the arguments picks one.
const TOOL_SENTENCES: &[(&str, &str)] = &[
    (
        "vault_delete",
        "HQ will move a note to the Trash. You can restore it for 30 days.",
    ),
    (
        "task_delete",
        "HQ will delete a task. This cannot be undone.",
    ),
];

/// One plain sentence on what allowing this call will do, or `None` when HQ cannot say it truly
/// (the card then shows the request itself). It follows the tool's name, the host the runtime
/// parsed from a fetch (`site`) or, for a shell command, the verb HQ finds in the command it is
/// asked to run; never an `action` or `tool` argument the model supplied.
pub fn consequence(tool: &str, args: &Value, site: Option<&str>) -> Option<String> {
    if let Some(host) = site {
        return Some(format!("HQ will open {host} and read the page."));
    }
    if let Some((_, sentence)) = TOOL_SENTENCES.iter().find(|(name, _)| *name == tool) {
        return Some((*sentence).to_string());
    }
    if tool == "harness_session_spawn"
        && let Some(level) = args.get("sandbox").and_then(Value::as_str)
    {
        match level.trim().to_ascii_lowercase().as_str() {
            "off" => {
                return Some(
                    "HQ will start a coding helper with its sandbox off. It can read and change any file your user can, use the logins it finds, and reach any network host. HQ's own files stay walled off.".into(),
                );
            }
            "none" => {
                return Some(
                    "HQ will start a coding helper with no sandbox at all. On top of any file, login and network host, it can read HQ's own tokens, ~/.hq and the vault database.".into(),
                );
            }
            _ => {}
        }
    }
    if SHELL_TOOLS.contains(&tool) {
        let verb = args
            .get("command")
            .and_then(Value::as_str)
            .and_then(crate::command_policy::losing_verb)?;
        return Some(shell_sentence(verb));
    }
    None
}

fn shell_sentence(verb: &str) -> String {
    match verb {
        "stop" => "HQ will run a command that stops a program on this computer.".into(),
        "sign out" => "HQ will run a command that signs an account out.".into(),
        "disconnect" => "HQ will run a command that disconnects something.".into(),
        "revoke" => "HQ will run a command that takes access away. This cannot be undone.".into(),
        verb => format!("HQ will run a command that will {verb} data. This cannot be undone."),
    }
}

/// The verb for a helper's dialog: a command dialog is judged as the command line it shows.
pub fn dialog_verb(kind: &str, command: Option<&str>) -> Option<&'static str> {
    match kind {
        "command" => command.and_then(crate::command_policy::losing_verb),
        _ => None,
    }
}

/// A command dialog HQ cannot read whole (hidden code, inline scripts, a quote it cannot close):
/// no automatic answer may say yes to it.
pub fn dialog_unreadable(kind: &str, command: Option<&str>) -> bool {
    kind == "command"
        && command.is_some_and(|c| {
            crate::command_policy::losing(c) == crate::command_policy::Losing::Unreadable
        })
}

/// `task_delete`, `remove_file`, `deleteEvent`: any part of the name that is a losing word.
fn name_verb(name: &str) -> Option<&'static str> {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .flat_map(split_camel)
        .find_map(|part| word(&part))
}

/// Words up to the first flag: `gmail users messages trash --params ...`.
fn words_verb(line: &str) -> Option<&'static str> {
    line.split_whitespace()
        .take_while(|w| !w.starts_with('-'))
        .find_map(name_verb)
}

fn split_camel(part: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    for c in part.chars() {
        if c.is_ascii_uppercase() && !out.last().is_some_and(String::is_empty) {
            out.push(String::new());
        }
        if let Some(last) = out.last_mut() {
            last.push(c.to_ascii_lowercase());
        }
    }
    out
}

fn word(part: &str) -> Option<&'static str> {
    WORD_VERBS
        .iter()
        .find(|(w, _)| *w == part)
        .map(|(_, verb)| *verb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hq_tools_lose_by_their_name_or_action() {
        assert_eq!(
            tool_verb("task_delete", &json!({"id": "t1"})),
            Some("delete")
        );
        assert_eq!(
            tool_verb("skill_manage", &json!({"action": "remove_file"})),
            Some("remove")
        );
        assert_eq!(
            tool_verb("slash_command_manage", &json!({"action": "delete"})),
            Some("delete")
        );
        assert_eq!(
            tool_verb("skill_manage", &json!({"action": "create"})),
            None
        );
        let batch = |action: &str| json!({"action": "batch", "changes": [{"action": action}]});
        assert_eq!(tool_verb("skill_manage", &batch("delete")), Some("delete"));
        assert_eq!(tool_verb("skill_manage", &batch("write_file")), None);
        assert_eq!(tool_verb("write_file", &json!({"path": "a"})), None);
        assert_eq!(
            tool_verb("git_commit", &json!({"message": "delete old files"})),
            None
        );
    }

    #[test]
    fn a_line_for_a_terminal_loses_by_what_it_runs() {
        let line = |text: &str| json!({"action": "type", "text": text});
        assert_eq!(tool_verb("host_terminal", &line("rm -r x")), Some("delete"));
        assert_eq!(tool_verb("host_terminal", &line("adb devices")), None);
        assert_eq!(
            tool_verb("host_terminal", &json!({"action": "close"})),
            None
        );
    }

    #[test]
    fn a_remote_tool_loses_by_its_own_name() {
        assert_eq!(
            tool_verb("diagrams_call", &json!({"tool": "deleteDiagram"})),
            Some("delete")
        );
        assert_eq!(
            tool_verb("diagrams_call", &json!({"tool": "list_diagrams"})),
            None
        );
    }

    #[test]
    fn bash_loses_by_the_command_it_runs() {
        let bash = |c: &str| tool_verb("bash", &json!({ "command": c }));
        assert_eq!(bash("rm -rf build"), Some("delete"));
        assert_eq!(bash("sudo rm x"), Some("delete"));
        assert_eq!(bash("FOO=1 timeout 5 rm x"), Some("delete"));
        assert_eq!(bash("git -C repo clean -fdx"), Some("delete"));
        assert_eq!(bash("git push -f origin main"), Some("overwrite"));
        assert_eq!(bash("cargo test && git reset --hard"), Some("overwrite"));
        assert_eq!(bash("sh -c 'kill 42'"), Some("stop"));
        assert_eq!(bash("git push origin main"), None);
        assert_eq!(bash("echo rm"), None);
        assert_eq!(bash("grep -r kill src"), None);
        // Shell words, runners with option values, absolute paths, refspecs.
        assert_eq!(bash("for f in a b; do rm -rf $f; done"), Some("delete"));
        assert_eq!(
            bash("if true; then git reset --hard; fi"),
            Some("overwrite")
        );
        assert_eq!(bash("nice -n 10 rm x"), Some("delete"));
        assert_eq!(bash("sudo -u bob rm x"), Some("delete"));
        assert_eq!(bash("timeout -s KILL 5 rm x"), Some("delete"));
        assert_eq!(bash("ls | xargs rm"), Some("delete"));
        assert_eq!(bash("find . -name '*.o' -delete"), Some("delete"));
        assert_eq!(bash("find . -exec rm {} ;"), Some("delete"));
        assert_eq!(bash("/bin/rm x"), Some("delete"));
        assert_eq!(bash("git push origin +main"), Some("overwrite"));
        assert_eq!(bash("git push origin :old"), Some("delete"));
        assert_eq!(bash("git checkout ."), Some("overwrite"));
        assert_eq!(bash("ls -la"), None);
        // The model's words around a call never make it losing.
        assert_eq!(
            tool_verb(
                "bash",
                &json!({"command": "ls", "why": "delete everything"})
            ),
            None
        );
    }

    #[test]
    fn google_workspace_loses_by_its_method() {
        let gws = |c: &str| tool_verb("google_workspace", &json!({ "command": c }));
        assert_eq!(
            gws("gmail users messages trash --params {}"),
            Some("delete")
        );
        assert_eq!(gws("calendar events delete --params {}"), Some("delete"));
        assert_eq!(gws("drive files list --params {\"q\": \"delete\"}"), None);
    }

    #[test]
    fn a_command_dialog_is_judged_as_its_command() {
        assert_eq!(dialog_verb("command", Some("rm -r target")), Some("delete"));
        assert_eq!(dialog_verb("command", Some("cargo build")), None);
        assert_eq!(dialog_verb("edit", Some("src/main.rs")), None);
        assert_eq!(dialog_verb("question", None), None);
    }

    #[test]
    fn a_command_hq_cannot_read_whole_is_not_called_safe() {
        for hidden in [
            "echo \"$(rm -rf x)\"",
            "echo `rm x`",
            "eval 'rm -rf x'",
            "python3 -c 'import shutil; shutil.rmtree(\"x\")'",
            "echo $'\\''; rm -rf x",
            "sh -c \"sh -c 'sh -c ls'\"",
        ] {
            assert!(dialog_unreadable("command", Some(hidden)), "{hidden}");
        }
        assert!(dialog_unreadable("command", Some(&"a".repeat(20_000))));
        assert!(!dialog_unreadable("command", Some("cargo test")));
        assert!(!dialog_unreadable("edit", Some("echo `x`")));
    }

    #[test]
    fn every_verb_is_one_the_apps_show() {
        for (_, verb) in WORD_VERBS {
            assert!(VERBS.contains(verb), "{verb}");
        }
        for cmd in [
            "rm a",
            "git rm a",
            "kill 1",
            "dropdb x",
            "gh auth logout",
            "git push -f",
        ] {
            let verb = crate::command_policy::losing_verb(cmd).unwrap();
            assert!(VERBS.contains(&verb), "{cmd}: {verb}");
        }
    }

    #[test]
    fn the_consequence_follows_the_tool_never_the_models_arguments() {
        let fetch = json!({"url": "https://example.com/a"});
        assert_eq!(
            consequence("web_fetch", &fetch, Some("example.com")).as_deref(),
            Some("HQ will open example.com and read the page.")
        );
        assert_eq!(
            consequence("vault_delete", &json!({"path": "Notebooks/a.md"}), None).as_deref(),
            Some("HQ will move a note to the Trash. You can restore it for 30 days.")
        );
        assert_eq!(
            consequence("task_delete", &json!({"id": "t1"}), None).as_deref(),
            Some("HQ will delete a task. This cannot be undone.")
        );
        let shell = consequence("bash", &json!({"command": "rm -rf build"}), None).unwrap();
        assert!(
            shell.contains("delete") && shell.contains("cannot be undone"),
            "{shell}"
        );
        // A model-chosen action or inner tool name says nothing the runtime can vouch for.
        for (tool, args) in [
            ("skill_manage", json!({"action": "delete"})),
            ("write_file", json!({"path": "a", "action": "delete"})),
            ("remote_call", json!({"tool": "drop_table"})),
            ("bash", json!({"command": "ls"})),
        ] {
            assert_eq!(consequence(tool, &args, None), None, "{tool}");
        }
        assert!(!shell.contains("something"));
    }
}
