//! Claude Code hooks that let an agent tell the host what it is doing. They
//! are passed per launch with `--settings <file>`, so nothing is written to
//! the user's own Claude configuration.

use crate::token;
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const FILE_MODE: u32 = 0o600;
const HOOKS_DIR: &str = "hooks";
/// The events that say something about state or identify the conversation.
const CLAUDE_EVENTS: [&str; 4] = ["SessionStart", "UserPromptSubmit", "Stop", "Notification"];

/// Claude Code settings that run `report_command` on each event. The command
/// gets the event as JSON on stdin and must print nothing: output of a
/// SessionStart hook is handed to the model as context.
pub fn claude_settings(report_command: &str) -> Value {
    claude_settings_with(report_command, None)
}

/// `claude_settings`, plus a `PreToolUse` hook on the shell tool that runs `policy_command`
/// before every command and file edit. Hooks run whatever the permission mode, so a deny holds under
/// `--dangerously-skip-permissions` too. Its output is the decision, so it is not silenced.
pub fn claude_settings_with(report_command: &str, policy_command: Option<&str>) -> Value {
    let silent = format!("{report_command} >/dev/null 2>&1 || true");
    let entry = json!([{ "hooks": [{ "type": "command", "command": silent }] }]);
    let mut hooks: serde_json::Map<String, Value> = CLAUDE_EVENTS
        .iter()
        .map(|event| (event.to_string(), entry.clone()))
        .collect();
    if let Some(check) = policy_command {
        hooks.insert(
            "PreToolUse".into(),
            json!([{ "matcher": "Bash|Edit|Write|MultiEdit|NotebookEdit", "hooks": [{ "type": "command", "command": check }] }]),
        );
    }
    json!({ "hooks": hooks })
}

/// Where the command policy of `name` is kept, next to its hook settings.
pub(crate) fn policy_file(dir: &Path, name: &str) -> PathBuf {
    dir.join(HOOKS_DIR).join(format!("{name}{POLICY_SUFFIX}"))
}

const POLICY_SUFFIX: &str = ".policy.json";

/// Writes the command policy of `name` (0600, in the 0700 hooks directory).
pub fn write_policy(dir: &Path, name: &str, policy: &Value) -> std::io::Result<()> {
    check_name(name)?;
    let hooks = dir.join(HOOKS_DIR);
    token::ensure_dir(&hooks)?;
    write_private(&policy_file(dir, name), policy)
}

/// The command policy file of `name`, if one was written.
pub fn policy_path(dir: &Path, name: &str) -> Option<PathBuf> {
    check_name(name).ok()?;
    let path = policy_file(dir, name);
    path.is_file().then_some(path)
}

/// Writes `<dir>/hooks/<name>.json` (0600, in a 0700 directory) and returns
/// its path, ready for `claude --settings`.
pub fn write_claude_settings(
    dir: &Path,
    name: &str,
    report_command: &str,
) -> std::io::Result<PathBuf> {
    write_claude_settings_with(dir, name, report_command, None)
}

/// `write_claude_settings` with the policy hook of `claude_settings_with`.
pub fn write_claude_settings_with(
    dir: &Path,
    name: &str,
    report_command: &str,
    policy_command: Option<&str>,
) -> std::io::Result<PathBuf> {
    check_name(name)?;
    let hooks = dir.join(HOOKS_DIR);
    token::ensure_dir(&hooks)?;
    let path = hooks.join(format!("{name}.json"));
    write_private(&path, &claude_settings_with(report_command, policy_command))?;
    Ok(path)
}

const MCP_DIR: &str = "mcp";
const MCP_SERVER_NAME: &str = crate::session_mcp::SESSION_MCP_SERVER;

/// Claude Code MCP config that connects to HQ at `url` as one launched
/// session, with the session's own token as its credential.
pub fn claude_mcp_config(url: &str, token: &str) -> Value {
    json!({ "mcpServers": { MCP_SERVER_NAME: {
        "type": "http",
        "url": url,
        "headers": { "Authorization": format!("Bearer {token}") },
    } } })
}

/// The MCP config file for `agent`. Claude and Copilot read it themselves; the file also keeps
/// the endpoint and secret of the kinds the host delivers by flags and environment, so a restart
/// can deliver them again. Copilot's server entry also lists the tools it may use.
fn mcp_config_for(agent: &str, url: &str, token: &str) -> Value {
    let mut cfg = claude_mcp_config(url, token);
    if agent == "copilot" {
        cfg["mcpServers"][MCP_SERVER_NAME]["tools"] = json!(["*"]);
    }
    cfg
}

/// Writes `<dir>/mcp/<name>.json` (0600, in a 0700 directory) and returns its
/// path, ready for `claude --mcp-config`. The file holds the session's token.
pub fn write_claude_mcp_config(
    dir: &Path,
    name: &str,
    url: &str,
    token: &str,
) -> std::io::Result<PathBuf> {
    write_mcp_config(dir, name, "claude", url, token)
}

/// `write_claude_mcp_config` for any kind the host can connect (`session_mcp`).
pub fn write_mcp_config(
    dir: &Path,
    name: &str,
    agent: &str,
    url: &str,
    token: &str,
) -> std::io::Result<PathBuf> {
    check_name(name)?;
    let folder = dir.join(MCP_DIR);
    token::ensure_dir(&folder)?;
    let path = folder.join(format!("{name}.json"));
    write_private(&path, &mcp_config_for(agent, url, token))?;
    Ok(path)
}

/// Where the MCP config for `name` is, if one was written.
pub fn claude_mcp_config_path(dir: &Path, name: &str) -> Option<PathBuf> {
    let path = dir.join(MCP_DIR).join(format!("{name}.json"));
    path.is_file().then_some(path)
}

/// The address and secret in the MCP file of `name`, if it holds them.
fn session_endpoint(dir: &Path, name: &str) -> Option<(String, String)> {
    let path = claude_mcp_config_path(dir, name)?;
    let cfg: Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    let server = cfg.get("mcpServers")?.get(MCP_SERVER_NAME)?;
    let url = server.get("url")?.as_str()?.to_string();
    let auth = server.get("headers")?.get("Authorization")?.as_str()?;
    let token = auth.strip_prefix("Bearer ")?.to_string();
    Some((url, token))
}

/// The address and secret stored for `name`, or `None` when the name is not valid or nothing was
/// written. Reached only through a pane's own token (`agent.session_credentials`).
pub fn pane_credentials(dir: &Path, name: &str) -> Option<(String, String)> {
    check_name(name).ok()?;
    session_endpoint(dir, name)
}

/// The file that says `name` runs isolated (see [`crate::isolation`]). It lives beside the MCP
/// config and goes with it, so a restart isolates the agent again without HQ saying so.
fn isolate_file(dir: &Path, name: &str) -> PathBuf {
    dir.join(MCP_DIR).join(format!("{name}{ISOLATE_SUFFIX}"))
}

const ISOLATE_SUFFIX: &str = ".isolate";

/// Marks `name` as isolated or not.
pub fn set_isolated(dir: &Path, name: &str, on: bool) -> std::io::Result<()> {
    check_name(name)?;
    let path = isolate_file(dir, name);
    if !on {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    token::ensure_dir(&dir.join(MCP_DIR))?;
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(FILE_MODE)
        .open(path)
        .map(|_| ())
}

/// Whether `name` was marked isolated.
pub fn is_isolated(dir: &Path, name: &str) -> bool {
    check_name(name).is_ok() && isolate_file(dir, name).is_file()
}

/// The launch flags that connect `agent` to HQ as session `name`, when a connection was written
/// for it: the same flags go on a first start and on every restart. An isolated agent's flags
/// that keep out the owner's own servers come first, and apply whether or not a connection was
/// written: an isolated agent with no HQ connection must have no servers at all.
pub fn session_mcp_flags(dir: &Path, name: &str, agent: &str) -> Vec<String> {
    use crate::session_mcp::{SessionMcp, codex_flags, session_mcp};
    let mut flags = if is_isolated(dir, name) {
        crate::isolation::flags(agent)
    } else {
        Vec::new()
    };
    let Some(how) = session_mcp(agent) else {
        return flags;
    };
    let Some(path) = claude_mcp_config_path(dir, name) else {
        return flags;
    };
    let path = path.to_string_lossy().into_owned();
    match how {
        SessionMcp::ClaudeFile => flags.extend(["--mcp-config".to_string(), path]),
        SessionMcp::CopilotFile => {
            flags.extend(["--additional-mcp-config".to_string(), format!("@{path}")])
        }
        SessionMcp::CodexFlags => {
            if let Some((url, _)) = session_endpoint(dir, name) {
                flags.extend(codex_flags(&url));
            }
        }
        SessionMcp::OpenCodeEnv => {}
    }
    flags
}

/// The variables that connect `agent` to HQ as session `name`, for the kinds that read their
/// secret from the environment. Read from the file at every start, so a restarted agent has the
/// secret again without HQ sending it.
pub fn session_mcp_env(dir: &Path, name: &str, agent: &str) -> Vec<(String, String)> {
    use crate::session_mcp::{
        OPENCODE_CONFIG_ENV, SESSION_TOKEN_ENV, SessionMcp, opencode_config, session_mcp,
    };
    let mut env = if is_isolated(dir, name) {
        crate::isolation::env(agent)
    } else {
        Vec::new()
    };
    let Some(how @ (SessionMcp::CodexFlags | SessionMcp::OpenCodeEnv)) = session_mcp(agent) else {
        return env;
    };
    let Some((url, token)) = session_endpoint(dir, name) else {
        return env;
    };
    env.push((SESSION_TOKEN_ENV.to_string(), token));
    if how == SessionMcp::OpenCodeEnv {
        env.push((OPENCODE_CONFIG_ENV.to_string(), opencode_config(&url)));
    }
    env
}

/// File names come from agent names, so they must be plain agent names.
fn check_name(name: &str) -> std::io::Result<()> {
    if crate::host::valid_name(name) {
        Ok(())
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{name:?} is not an agent name"),
        ))
    }
}

/// Deletes the hook settings and MCP config of `name`.
pub fn remove_agent_files(dir: &Path, name: &str) {
    if check_name(name).is_err() {
        return;
    }
    for folder in [HOOKS_DIR, MCP_DIR] {
        let _ = fs::remove_file(dir.join(folder).join(format!("{name}.json")));
    }
    let _ = fs::remove_file(policy_file(dir, name));
    let _ = fs::remove_file(isolate_file(dir, name));
}

/// Deletes every hook and MCP config file whose agent is not in `keep`.
pub fn sweep_agent_files(dir: &Path, keep: &[String]) {
    for folder in [HOOKS_DIR, MCP_DIR] {
        let Ok(entries) = fs::read_dir(dir.join(folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let ours = path
                .extension()
                .is_some_and(|e| e == "json" || e == "tmp" || e == "isolate");
            let agent = stem.trim_end_matches(".json").trim_end_matches(".policy");
            if ours && !keep.iter().any(|k| k == agent) {
                let _ = fs::remove_file(&path);
            }
        }
    }
}

fn write_private(path: &Path, value: &Value) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    let _ = fs::remove_file(&tmp);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(FILE_MODE)
        .open(&tmp)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, path)
}

/// The `agent.report` params for the JSON a Claude Code hook receives on
/// stdin, or None when it is not a hook payload.
pub fn report_params(hook_input: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(hook_input).ok()?;
    let text = |key: &str| v.get(key).and_then(Value::as_str);
    let mut out = json!({
        "event": text("hook_event_name")?,
        "session_id": text("session_id"),
        "notification_type": text("notification_type"),
    });
    if let Some(tool) = text("tool_name") {
        out["tool_name"] = json!(tool);
    }
    if let Some(cmd) = v.pointer("/tool_input/command").and_then(Value::as_str) {
        out["command"] = json!(cmd);
    }
    if let Some(path) = v
        .pointer("/tool_input/file_path")
        .or_else(|| v.pointer("/tool_input/notebook_path"))
        .and_then(Value::as_str)
    {
        out["path"] = json!(path);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_policy_adds_a_shell_hook_that_is_not_silenced() {
        let plain = claude_settings("/bin/hq host report");
        assert!(plain["hooks"].get("PreToolUse").is_none());
        let s = claude_settings_with("/bin/hq host report", Some("/bin/hq host policy-check /p"));
        let pre = &s["hooks"]["PreToolUse"][0];
        assert_eq!(pre["matcher"], "Bash|Edit|Write|MultiEdit|NotebookEdit");
        assert_eq!(pre["hooks"][0]["command"], "/bin/hq host policy-check /p");
    }

    #[test]
    fn a_policy_file_lives_and_goes_with_its_agent() {
        let dir = tempfile::tempdir().unwrap();
        assert!(policy_path(dir.path(), "a1").is_none());
        write_policy(dir.path(), "a1", &json!({ "name": "builder" })).unwrap();
        write_policy(dir.path(), "a2", &json!({ "name": "builder" })).unwrap();
        let path = policy_path(dir.path(), "a1").unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, FILE_MODE);
        sweep_agent_files(dir.path(), &["a1".to_string()]);
        assert!(
            policy_path(dir.path(), "a1").is_some(),
            "a live agent keeps its policy"
        );
        assert!(
            policy_path(dir.path(), "a2").is_none(),
            "a gone agent's is swept"
        );
        remove_agent_files(dir.path(), "a1");
        assert!(policy_path(dir.path(), "a1").is_none());
        assert!(write_policy(dir.path(), "../x", &json!({})).is_err());
    }

    #[test]
    fn every_event_runs_the_command_silently() {
        let s = claude_settings("/bin/hq host report");
        for event in CLAUDE_EVENTS {
            let cmd = &s["hooks"][event][0]["hooks"][0]["command"];
            assert_eq!(
                cmd, "/bin/hq host report >/dev/null 2>&1 || true",
                "{event}"
            );
        }
    }

    #[test]
    fn the_settings_file_is_private() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        let path = write_claude_settings(&dir, "a", "hq host report").unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let back: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        assert!(back["hooks"]["Stop"].is_array());
    }

    #[test]
    fn the_mcp_config_carries_the_session_token_in_a_private_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        let path = write_claude_mcp_config(&dir, "a", "https://hq.example/mcp", "hqs_abc").unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let cfg: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let server = &cfg["mcpServers"]["hq-session"];
        assert_eq!(server["url"], "https://hq.example/mcp");
        assert_eq!(server["headers"]["Authorization"], "Bearer hqs_abc");
        assert_eq!(claude_mcp_config_path(&dir, "a"), Some(path));
        assert_eq!(claude_mcp_config_path(&dir, "other"), None);
    }

    #[test]
    fn an_isolated_claude_loads_only_its_session_server_and_the_flag_survives_a_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        write_mcp_config(dir, "a", "claude", "https://hq.example/mcp", "hqs_abc").unwrap();
        let plain = session_mcp_flags(dir, "a", "claude");
        assert_eq!(plain[0], "--mcp-config");
        assert!(session_mcp_env(dir, "a", "claude").is_empty());

        set_isolated(dir, "a", true).unwrap();
        let flags = session_mcp_flags(dir, "a", "claude");
        assert_eq!(&flags[..2], ["--strict-mcp-config", "--no-chrome"]);
        assert_eq!(flags[2], "--mcp-config");
        assert_eq!(
            session_mcp_env(dir, "a", "claude"),
            [(
                "ENABLE_CLAUDEAI_MCP_SERVERS".to_string(),
                "false".to_string()
            )]
        );
        // Asked again with nothing said (a restart), it is still isolated.
        assert_eq!(session_mcp_flags(dir, "a", "claude"), flags);

        set_isolated(dir, "a", false).unwrap();
        assert_eq!(session_mcp_flags(dir, "a", "claude"), plain);
    }

    #[test]
    fn an_isolated_agent_with_no_hq_connection_still_loads_no_other_server() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        set_isolated(dir, "a", true).unwrap();
        assert_eq!(
            session_mcp_flags(dir, "a", "claude"),
            ["--strict-mcp-config", "--no-chrome"]
        );
        assert_eq!(
            session_mcp_flags(dir, "a", "codex"),
            ["-c", "mcp_servers={}"]
        );
        // A kind with no switch gets nothing, isolated or not.
        assert!(session_mcp_flags(dir, "a", "agy").is_empty());
    }

    #[test]
    fn codex_empties_its_servers_before_the_session_server() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        write_mcp_config(dir, "c", "codex", "https://hq.example/mcp", "hqs_abc").unwrap();
        set_isolated(dir, "c", true).unwrap();
        let flags = session_mcp_flags(dir, "c", "codex");
        assert_eq!(&flags[..2], ["-c", "mcp_servers={}"]);
        assert!(flags[3].starts_with("mcp_servers.hq-session.url="));
        assert!(flags.iter().all(|f| !f.contains("hqs_abc")));
    }

    #[test]
    fn the_isolation_mark_is_private_and_goes_with_its_agent() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        for name in ["gone", "keep", "stray"] {
            set_isolated(dir, name, true).unwrap();
        }
        let mode = fs::metadata(dir.join("mcp/keep.isolate"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, FILE_MODE);
        remove_agent_files(dir, "gone");
        assert!(!is_isolated(dir, "gone"));
        sweep_agent_files(dir, &["keep".to_string()]);
        assert!(is_isolated(dir, "keep") && !is_isolated(dir, "stray"));
        assert!(set_isolated(dir, "../x", true).is_err());
        assert!(!is_isolated(dir, "../x"));
        // Clearing a mark that was never set is not an error.
        set_isolated(dir, "never", false).unwrap();
    }

    #[test]
    fn a_hook_payload_becomes_report_params() {
        let input = r#"{"hook_event_name":"Notification","session_id":"s1","notification_type":"permission_prompt","message":"x"}"#;
        let p = report_params(input).unwrap();
        assert_eq!(p["event"], "Notification");
        assert_eq!(p["session_id"], "s1");
        assert_eq!(p["notification_type"], "permission_prompt");
        assert!(report_params("not json").is_none());
        assert!(report_params(r#"{"session_id":"s"}"#).is_none());
    }

    #[test]
    fn file_names_must_be_agent_names() {
        let tmp = tempfile::tempdir().unwrap();
        for bad in ["../x", "a/b", "", "A", "a.b", "-a"] {
            assert!(
                write_claude_settings(tmp.path(), bad, "c").is_err(),
                "{bad}"
            );
            assert!(
                write_claude_mcp_config(tmp.path(), bad, "u", "t").is_err(),
                "{bad}"
            );
        }
        assert!(!tmp.path().join("x.json").exists());
    }

    #[test]
    fn an_agents_files_are_removed_and_strays_are_swept() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        for name in ["gone", "keep", "stray"] {
            write_claude_settings(dir, name, "c").unwrap();
            write_claude_mcp_config(dir, name, "u", "t").unwrap();
        }
        remove_agent_files(dir, "gone");
        assert!(!dir.join("hooks/gone.json").exists() && !dir.join("mcp/gone.json").exists());

        sweep_agent_files(dir, &["keep".to_string()]);
        assert!(dir.join("hooks/keep.json").exists() && dir.join("mcp/keep.json").exists());
        assert!(!dir.join("hooks/stray.json").exists() && !dir.join("mcp/stray.json").exists());
    }

    #[test]
    fn report_params_extracts_structured_pre_tool_use_command_and_path() {
        let bash = r#"{"hook_event_name":"PreToolUse","session_id":"s1","tool_name":"Bash","tool_input":{"command":"git status && cargo test -p hq-core"}}"#;
        let p = report_params(bash).unwrap();
        assert_eq!(p["event"], "PreToolUse");
        assert_eq!(p["tool_name"], "Bash");
        assert_eq!(p["command"], "git status && cargo test -p hq-core");

        let edit = r#"{"hook_event_name":"PreToolUse","session_id":"s1","tool_name":"Edit","tool_input":{"file_path":"/work/src/lib.rs"}}"#;
        let p = report_params(edit).unwrap();
        assert_eq!(p["tool_name"], "Edit");
        assert_eq!(p["path"], "/work/src/lib.rs");
    }
}
