//! The MCP config files `hq mcp install` writes, per client and per project.

use anyhow::Result;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Resolve the canonical binary path for MCP configs.
pub fn stable_binary_path() -> PathBuf {
    let system_path = hq_core::config::HqConfig::bin_path();
    if system_path.exists() {
        return system_path;
    }
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("hq"))
}

/// How much of HQ a stdio MCP entry may reach. It becomes `hq mcp-serve --scope <x>`.
///
/// This is a flag in a file the user can edit, and anyone who can run `hq` on the machine
/// can start a full server, so it limits what an editor agent is handed, not what a
/// person at the keyboard can do. Only a remote HQ's per-scope key is enforced server-side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum ServeScope {
    /// Every tool: for the owner's own harnesses.
    #[default]
    Full,
    /// Task tools only: no vault, no sessions, no code execution.
    Tasks,
}

impl ServeScope {
    /// The tools this scope may call; `None` is unrestricted.
    pub fn allowlist(self) -> Option<&'static [&'static str]> {
        match self {
            Self::Full => None,
            Self::Tasks => Some(hq_mcp::gateway::tasks_allowlist()),
        }
    }

    fn arg(self) -> Option<&'static str> {
        match self {
            Self::Full => None,
            Self::Tasks => Some("tasks"),
        }
    }

    fn from_arg(arg: &str) -> Option<Self> {
        match arg {
            "tasks" => Some(Self::Tasks),
            "full" => Some(Self::Full),
            _ => None,
        }
    }
}

/// What `hq mcp install` writes beyond the default full-access stdio entry.
#[derive(Clone, Debug, Default)]
pub struct EntryOptions {
    /// Scope the stdio entry's `mcp-serve` runs with. `None` keeps the scope an existing
    /// entry already has (full when there is none), so re-running a plain `hq mcp install`
    /// never widens an entry someone narrowed on purpose.
    pub scope: Option<ServeScope>,
    /// Point at a remote HQ's `/mcp` instead of launching a local server. Only
    /// the VS Code configs take this form, and the key is asked for when VS Code
    /// starts the server, never written to the file.
    pub remote_url: Option<String>,
}

/// Id of the VS Code `inputs` entry that holds the remote key.
const VSCODE_KEY_INPUT: &str = "agent-hq-key";

/// Build the agent-hq MCP server entry for a given vault path.
///
/// `agent_id` is how the harness on the other end of this config says who it is.
/// Without it every message that harness sends is attributed to the generic
/// "agent", nothing can be addressed *back* to it, and its MCP session cannot be
/// handed mail mid-turn because there is no address to watch. Writing it into
/// the config is what makes a harness a participant rather than a caller.
pub fn build_mcp_server_entry(vault_path: &Path, agent_id: &str) -> Value {
    build_stdio_entry(vault_path, agent_id, ServeScope::Full, false)
}

fn build_stdio_entry(vault_path: &Path, agent_id: &str, scope: ServeScope, vscode: bool) -> Value {
    let mut args = vec!["mcp-serve".to_string()];
    if let Some(scope) = scope.arg() {
        args.push("--scope".into());
        args.push(scope.into());
    }
    let mut entry = json!({
        "command": stable_binary_path().to_string_lossy(),
        "args": args,
        "env": {
            "HQ_VAULT_PATH": vault_path.to_string_lossy(),
            "HQ_AGENT_ID": agent_id,
        }
    });
    if vscode {
        entry["type"] = json!("stdio");
    }
    entry
}

/// The VS Code form of a remote entry. The key is a `promptString` input, so
/// VS Code asks for it and keeps it out of the file.
fn build_remote_entry(url: &str) -> Value {
    json!({
        "type": "http",
        "url": url,
        "headers": { "Authorization": format!("Bearer ${{input:{VSCODE_KEY_INPUT}}}") },
    })
}

/// What to paste into a VS Code `mcp.json` for a remote HQ, when no file could be written.
pub fn remote_snippet(url: &str) -> Result<String> {
    let mut root = serde_json::Map::new();
    add_key_input(&mut root)?;
    root.insert(
        "servers".into(),
        json!({ "agent-hq": build_remote_entry(url) }),
    );
    Ok(serde_json::to_string_pretty(&Value::Object(root))?)
}

/// A remote HQ must be reached over TLS, except on this machine. Returns the URL in the
/// normalized form that gets written, so what is validated is what is stored.
pub fn validate_remote_url(raw: &str) -> Result<String> {
    // The parser silently drops tabs and newlines, which would let a validated string
    // differ from the one written.
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        anyhow::bail!("the URL must not contain whitespace or control characters");
    }
    let url = url::Url::parse(raw).map_err(|e| anyhow::anyhow!("not a valid URL: {e}"))?;
    let secure = match url.scheme() {
        "https" => true,
        "http" => false,
        _ => anyhow::bail!("the URL must start with https:// (or http:// for this machine)"),
    };
    if !url.username().is_empty() || url.password().is_some() {
        anyhow::bail!("the URL must not carry credentials; the key is asked for by VS Code");
    }
    if url.query().is_some() || url.fragment().is_some() {
        anyhow::bail!("the URL must not carry a query or fragment");
    }
    let loopback = match url.host() {
        None => anyhow::bail!("the URL has no host"),
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
    };
    if !secure && !loopback {
        anyhow::bail!("http:// is only allowed for localhost; use https:// for a remote HQ");
    }
    Ok(url.to_string())
}

/// Identity used when HQ writes a config for a harness it cannot name — a
/// project-level file several harnesses may read.
const GENERIC_AGENT_ID: &str = "coding-agent";

const BACKUP_SUFFIX: &str = ".hq-backup";

fn read_json(path: &Path) -> Result<Value> {
    let content = std::fs::read_to_string(path)?;
    Ok(serde_json::from_str(&content)?)
}

/// Saves the file's previous contents beside it, so a change HQ makes can be undone by hand.
fn back_up(path: &Path) -> Result<()> {
    if path.exists() {
        let mut backup = path.as_os_str().to_owned();
        backup.push(BACKUP_SUFFIX);
        std::fs::copy(path, backup)?;
    }
    Ok(())
}

/// Writes `value`, backing up what was there. Rewriting identical content does nothing, so a
/// repeated install cannot replace the backup with a copy of itself.
fn write_json(path: &Path, value: &Value) -> Result<()> {
    let text = serde_json::to_string_pretty(value)?;
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    back_up(path)?;
    // The app that owns the file may read it at any moment, so it is replaced in one step. A link
    // into a dotfiles folder stays a link.
    let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    hq_core::fs_atomic::write_atomic(&real, text.as_bytes())?;
    Ok(())
}

/// Every per-user client `hq mcp install --target` accepts, besides `project`.
pub const GLOBAL_CLIENTS: [&str; 7] = [
    "claude-desktop",
    "claude-code",
    "vscode",
    "cursor",
    "antigravity",
    "copilot",
    "opencode",
];

/// One MCP config file HQ writes its `agent-hq` entry into.
pub struct Target {
    pub path: PathBuf,
    /// Object holding the servers; `None` when the file is the entry itself.
    key: Option<&'static str>,
    agent_id: &'static str,
    /// Editor configs are only touched when the editor is installed.
    needs_parent: bool,
    /// A VS Code `mcp.json`: entries carry a `type`, and a remote form is accepted.
    vscode: bool,
    /// Copilot CLI's `mcp-config.json`: entries carry a `type` and a `tools` list.
    pub copilot: bool,
    /// An old location HQ no longer writes. `install` migrates its entry away,
    /// and `status` and `remove` still look there.
    pub legacy: bool,
}

fn target(path: PathBuf, key: &'static str, agent_id: &'static str) -> Target {
    Target {
        path,
        key: Some(key),
        agent_id,
        needs_parent: false,
        vscode: false,
        copilot: false,
        legacy: false,
    }
}

/// The per-user config files for one client.
pub fn global_targets(client: &str) -> Result<Vec<Target>> {
    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("no home directory"))?;
    let targets = match client {
        "claude-desktop" => hq_core::paths::claude_desktop_config_path()
            .map(|path| Target {
                needs_parent: true,
                ..target(path, "mcpServers", "claude-code")
            })
            .into_iter()
            .collect(),
        "claude-code" => vec![
            target(home.join(".claude.json"), "mcpServers", "claude-code"),
            // Claude Code reads MCP servers from `.claude.json`, not here.
            Target {
                legacy: true,
                ..target(
                    home.join(".claude/settings.json"),
                    "mcpServers",
                    "claude-code",
                )
            },
        ],
        "vscode" => {
            // `dirs::config_dir` is %APPDATA% on Windows, ~/Library/Application Support
            // on macOS and ~/.config elsewhere, which is where VS Code keeps its user data.
            let user = dirs::config_dir()
                .ok_or_else(|| anyhow::anyhow!("no config directory"))?
                .join("Code/User");
            vec![
                Target {
                    needs_parent: true,
                    vscode: true,
                    ..target(user.join("mcp.json"), "servers", "claude-code")
                },
                Target {
                    needs_parent: true,
                    legacy: true,
                    ..target(user.join("settings.json"), "mcp.servers", "claude-code")
                },
            ]
        }
        "cursor" => vec![target(
            home.join(".cursor/mcp.json"),
            "mcpServers",
            "cursor",
        )],
        "antigravity" => vec![Target {
            path: home.join(".gemini/antigravity-cli/mcp/agent-hq.json"),
            key: None,
            agent_id: "antigravity",
            needs_parent: false,
            vscode: false,
            copilot: false,
            legacy: false,
        }],
        "copilot" => vec![
            Target {
                needs_parent: true,
                copilot: true,
                ..target(
                    home.join(".copilot/mcp-config.json"),
                    "mcpServers",
                    "github-copilot",
                )
            },
            // An older HQ wrote here, and Copilot CLI never read it.
            Target {
                legacy: true,
                ..target(
                    home.join(".copilot/mcp.json"),
                    "mcpServers",
                    "github-copilot",
                )
            },
        ],
        "opencode" => vec![target(
            home.join(".config/opencode/opencode.json"),
            "mcp",
            "opencode",
        )],
        other => anyhow::bail!(
            "unknown MCP client '{other}', expected one of: {}, project",
            GLOBAL_CLIENTS.join(", ")
        ),
    };
    Ok(targets)
}

/// The project-level config files in `project_dir`, each carrying the identity
/// of the harness that reads it so two harnesses in one repo never share a
/// mailbox. `.vscode/mcp.json` is read by several tools, so it stays generic.
/// VS Code's own key there is `servers`; an older HQ wrote `mcpServers`, which it ignores.
pub fn project_targets(project_dir: &Path) -> Vec<Target> {
    vec![
        target(project_dir.join(".mcp.json"), "mcpServers", "claude-code"),
        target(project_dir.join(".cursor/mcp.json"), "mcpServers", "cursor"),
        target(
            project_dir.join(".opencode/mcp.json"),
            "mcpServers",
            "opencode",
        ),
        Target {
            vscode: true,
            ..target(
                project_dir.join(".vscode/mcp.json"),
                "servers",
                GENERIC_AGENT_ID,
            )
        },
        target(project_dir.join("opencode.json"), "mcp", "opencode"),
    ]
}

/// OpenCode accepts either key, so keep whichever one a file already uses.
fn servers_key(root: &Value, key: &'static str) -> &'static str {
    if key == "mcp" && root.get("mcp").is_none() && root.get("mcpServers").is_some() {
        "mcpServers"
    } else {
        key
    }
}

/// What an agent-hq entry already in a config says about its reach.
#[derive(Debug, PartialEq, Eq)]
enum Existing {
    /// A local server with this scope (full when it has no `--scope`).
    Local(ServeScope),
    /// A remote HQ: its reach is set by the key, not by anything in this file.
    Remote,
    /// It carries a `--scope` this build cannot read. Treated as narrowed, never as full.
    Unrecognized,
}

fn classify(entry: &Value) -> Existing {
    if entry.get("url").is_some() {
        return Existing::Remote;
    }
    // OpenCode's own form has no `args`: `command` is the whole argument list.
    let list = entry
        .get("args")
        .or_else(|| entry.get("command"))
        .and_then(Value::as_array);
    let Some(args) = list else {
        return Existing::Local(ServeScope::Full);
    };
    let args: Vec<&str> = args.iter().filter_map(Value::as_str).collect();
    // `mcp-serve --remote <name>` relays to another HQ, so its reach is that HQ's key too.
    if args
        .iter()
        .any(|a| *a == "--remote" || a.starts_with("--remote="))
    {
        return Existing::Remote;
    }
    for (i, arg) in args.iter().enumerate() {
        let value = if *arg == "--scope" {
            args.get(i + 1).copied()
        } else if let Some(v) = arg.strip_prefix("--scope=") {
            Some(v)
        } else {
            continue;
        };
        return match value.and_then(ServeScope::from_arg) {
            Some(scope) => Existing::Local(scope),
            None => Existing::Unrecognized,
        };
    }
    Existing::Local(ServeScope::Full)
}

/// The agent-hq entry in `root`, wherever `key` puts it.
fn entry_in<'a>(root: &'a Value, key: &'static str) -> Option<&'a Value> {
    root.get(servers_key(root, key))?.get("agent-hq")
}

/// The entry already at `t`, if any. A file that does not parse is an error unless the caller
/// is replacing the entry on purpose (an explicit scope or URL), so a plain install can never
/// overwrite a narrowed entry it failed to read.
fn existing_entry(t: &Target, replacing_on_purpose: bool) -> Result<Option<Value>> {
    if !t.path.exists() {
        return Ok(None);
    }
    let root = match read_json(&t.path) {
        Ok(root) => root,
        Err(_) if replacing_on_purpose && t.key.is_none() => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(match t.key {
        Some(key) => entry_in(&root, key).cloned(),
        None => Some(root),
    })
}

/// Why a plain install leaves `t` alone, if it does: an entry someone pointed at a remote HQ,
/// or narrowed with a scope this build cannot read, is not replaced by a local full-access
/// one. Passing `--scope` or `--url` replaces it on purpose.
pub fn keep_reason(t: &Target, opts: &EntryOptions) -> Option<&'static str> {
    if opts.scope.is_some() || opts.remote_url.is_some() {
        return None;
    }
    match existing_entry(t, false)
        .ok()
        .flatten()
        .as_ref()
        .map(classify)
    {
        Some(Existing::Remote) => Some("a remote entry (use --url to change it)"),
        Some(Existing::Unrecognized) => {
            Some("an entry with a --scope this version does not recognize")
        }
        _ => None,
    }
}

/// The scope a stdio entry written to `t` gets: the one asked for, else the one an entry
/// already there has, else full.
pub fn effective_scope(t: &Target, opts: &EntryOptions) -> ServeScope {
    if let Some(scope) = opts.scope {
        return scope;
    }
    match existing_entry(t, false)
        .ok()
        .flatten()
        .as_ref()
        .map(classify)
    {
        Some(Existing::Local(scope)) => scope,
        _ => ServeScope::Full,
    }
}

/// One line for `hq mcp status`: whether `t` has an entry and how far it reaches.
pub fn describe(t: &Target) -> String {
    let Ok(text) = std::fs::read_to_string(&t.path) else {
        return "not found".into();
    };
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        return if text.contains("agent-hq") {
            "installed (file is not plain JSON, so its scope is not shown)".into()
        } else {
            "present, agent-hq not configured".into()
        };
    };
    let entry = match t.key {
        Some(key) => entry_in(&root, key),
        None => Some(&root),
    };
    match entry.map(classify) {
        None => "present, agent-hq not configured".into(),
        Some(Existing::Local(ServeScope::Full)) => "installed (full access)".into(),
        Some(Existing::Local(ServeScope::Tasks)) => "installed (tasks only)".into(),
        Some(Existing::Remote) => "installed (remote HQ)".into(),
        Some(Existing::Unrecognized) => {
            "installed (unrecognized scope, treated as narrowed)".into()
        }
    }
}

/// Merge the agent-hq entry into `t`, keeping every other server. Returns
/// `None` when the client is not installed, when `t` is a location HQ no longer
/// writes, or when a remote form was asked for and `t` cannot take it. An
/// unparseable file is an error, never overwritten.
pub fn write_target<'a>(
    t: &'a Target,
    vault_path: &Path,
    opts: &EntryOptions,
) -> Result<Option<&'a Path>> {
    if t.legacy || (t.needs_parent && !t.path.parent().is_some_and(Path::exists)) {
        return Ok(None);
    }
    if keep_reason(t, opts).is_some() {
        return Ok(None);
    }
    // Refuse to replace a file we cannot read, unless the caller is replacing on purpose.
    existing_entry(t, opts.scope.is_some() || opts.remote_url.is_some())?;
    let server = match &opts.remote_url {
        Some(_) if !t.vscode => return Ok(None),
        Some(url) => build_remote_entry(url),
        None => {
            let mut entry =
                build_stdio_entry(vault_path, t.agent_id, effective_scope(t, opts), t.vscode);
            if t.copilot {
                entry["type"] = json!("local");
                entry["tools"] = json!(["*"]);
            }
            entry
        }
    };
    let Some(key) = t.key else {
        write_json(&t.path, &server)?;
        return Ok(Some(&t.path));
    };
    let mut root = if t.path.exists() {
        read_json(&t.path)?
    } else {
        json!({})
    };
    let key = servers_key(&root, key);
    let obj = root
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("config is not an object"))?;
    if t.vscode {
        // An older HQ wrote this under `mcpServers`, which VS Code ignores.
        if let Some(old) = obj.get_mut("mcpServers").and_then(Value::as_object_mut) {
            old.remove("agent-hq");
        }
        if opts.remote_url.is_some() {
            add_key_input(obj)?;
        }
    }
    obj.entry(key)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("{key} is not an object"))?
        .insert("agent-hq".to_string(), server);
    write_json(&t.path, &root)?;
    Ok(Some(&t.path))
}

/// Whether `t` (a legacy location) still holds an agent-hq entry, in either spelling of
/// VS Code's setting: the flat key `"mcp.servers"` or the nested `"mcp": { "servers": ... }`.
pub fn has_entry(t: &Target) -> bool {
    let Some(key) = t.key else {
        return t.path.exists();
    };
    read_json(&t.path).ok().is_some_and(|root| {
        entry_in(&root, key).is_some()
            || (key == "mcp.servers"
                && root
                    .get("mcp")
                    .and_then(|m| m.get("servers"))
                    .and_then(|s| s.get("agent-hq"))
                    .is_some())
    })
}

/// Make sure the root `inputs` array has the prompt for the remote key.
fn add_key_input(root: &mut serde_json::Map<String, Value>) -> Result<()> {
    let inputs = root
        .entry("inputs")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| anyhow::anyhow!("inputs is not an array"))?;
    if !inputs.iter().any(|i| i["id"] == VSCODE_KEY_INPUT) {
        inputs.push(json!({
            "id": VSCODE_KEY_INPUT,
            "type": "promptString",
            "description": "Agent HQ MCP key",
            "password": true,
        }));
    }
    Ok(())
}

/// Remove the agent-hq entry from `t`. Returns whether anything was removed.
pub fn remove_target(t: &Target) -> Result<bool> {
    if !t.path.exists() {
        return Ok(false);
    }
    let Some(key) = t.key else {
        back_up(&t.path)?;
        std::fs::remove_file(&t.path)?;
        return Ok(true);
    };
    let mut root = read_json(&t.path)?;
    let key = servers_key(&root, key);
    let removed = root
        .get_mut(key)
        .and_then(|s| s.as_object_mut())
        .is_some_and(|s| s.remove("agent-hq").is_some());
    if removed {
        write_json(&t.path, &root)?;
    }
    Ok(removed)
}

/// Whether the agent-hq entry in `t` can work: what it is set up as, or what is wrong with it.
/// `None` when `t` has no such entry.
pub fn check_target(t: &Target) -> Option<std::result::Result<String, String>> {
    let text = std::fs::read_to_string(&t.path).ok()?;
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        return text
            .contains("agent-hq")
            .then(|| Err("the file is not plain JSON, so it was not checked".into()));
    };
    let entry = match t.key {
        Some(key) => entry_in(&root, key)?,
        None => &root,
    };
    if entry.get("url").is_some() {
        return Some(Ok(describe(t)));
    }
    // OpenCode's `command` is a list that starts with the program.
    let command = entry.get("command").and_then(|c| match c {
        Value::Array(list) => list.first()?.as_str(),
        other => other.as_str(),
    });
    Some(match command {
        None => Err("the agent-hq entry names no program. Run `hq mcp install`.".into()),
        Some(cmd) if !Path::new(cmd).exists() => Err(format!(
            "it starts {cmd}, which is not there. Run `hq mcp install`."
        )),
        Some(cmd) if cmd.contains("target/release") || cmd.contains("/bin/hq-rs") => Err(format!(
            "it starts {cmd}, which the next build replaces. Run `hq mcp install`."
        )),
        Some(_) => Ok(describe(t)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Identity is what lets a harness be addressed at all. Without it in the
    /// config, its messages come from "agent", nothing can reply to it, and its
    /// MCP session has no inbox to watch.
    #[test]
    fn every_config_carries_the_harness_identity() {
        let entry = build_mcp_server_entry(Path::new("/vault"), "claude-code");
        assert_eq!(entry["env"]["HQ_AGENT_ID"], "claude-code");
        assert_eq!(entry["env"]["HQ_VAULT_PATH"], "/vault");
    }

    /// Two harnesses sharing an id would read each other's mail.
    #[test]
    fn harnesses_do_not_share_an_identity() {
        let cursor = build_mcp_server_entry(Path::new("/vault"), "cursor");
        let claude = build_mcp_server_entry(Path::new("/vault"), "claude-code");
        assert_ne!(cursor["env"]["HQ_AGENT_ID"], claude["env"]["HQ_AGENT_ID"]);
    }

    /// The bug this fix closes: every project-level file used to get the same
    /// generic identity, so two project-scoped harnesses in one repo collided
    /// on a single mailbox and could not be told apart.
    #[test]
    fn project_configs_do_not_share_an_identity() {
        let dir = tempfile::tempdir().unwrap();
        let mut ids = std::collections::HashMap::new();
        for t in project_targets(dir.path()) {
            write_target(&t, Path::new("/vault"), &EntryOptions::default()).unwrap();
            let content = read_json(&t.path).unwrap();
            let agent_id = content["mcpServers"]["agent-hq"]["env"]["HQ_AGENT_ID"]
                .as_str()
                .or_else(|| content["servers"]["agent-hq"]["env"]["HQ_AGENT_ID"].as_str())
                .or_else(|| content["mcp"]["agent-hq"]["env"]["HQ_AGENT_ID"].as_str())
                .unwrap_or_else(|| panic!("no agent-hq identity written to {}", t.path.display()))
                .to_string();
            ids.insert(t.path, agent_id);
        }

        let cursor_id = &ids[&dir.path().join(".cursor/mcp.json")];
        let opencode_id = &ids[&dir.path().join(".opencode/mcp.json")];
        let claude_id = &ids[&dir.path().join(".mcp.json")];

        assert_eq!(cursor_id, "cursor");
        assert_eq!(opencode_id, "opencode");
        assert_eq!(claude_id, "claude-code");
    }

    /// Merging must not drop the identity or replace unrelated servers, and
    /// removing takes out only the agent-hq entry.
    #[test]
    fn merging_preserves_other_servers_and_the_identity() {
        let dir = tempfile::tempdir().unwrap();
        let t = target(dir.path().join("mcp.json"), "mcpServers", "opencode");
        write_json(
            &t.path,
            &json!({ "mcpServers": { "other": { "command": "x" } } }),
        )
        .unwrap();

        write_target(&t, Path::new("/vault"), &EntryOptions::default()).unwrap();
        let merged = read_json(&t.path).unwrap();
        assert_eq!(merged["mcpServers"]["other"]["command"], "x");
        assert_eq!(
            merged["mcpServers"]["agent-hq"]["env"]["HQ_AGENT_ID"],
            "opencode"
        );

        assert!(remove_target(&t).unwrap());
        let removed = read_json(&t.path).unwrap();
        assert_eq!(removed["mcpServers"]["other"]["command"], "x");
        assert!(removed["mcpServers"].get("agent-hq").is_none());
    }

    /// A config HQ cannot parse (JSONC, a typo) belongs to the user.
    #[test]
    fn an_unparseable_config_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let t = target(
            dir.path().join("settings.json"),
            "mcp.servers",
            "claude-code",
        );
        std::fs::write(&t.path, "{ // comment\n}").unwrap();
        assert!(write_target(&t, Path::new("/vault"), &EntryOptions::default()).is_err());
        assert_eq!(std::fs::read_to_string(&t.path).unwrap(), "{ // comment\n}");
    }
    fn vscode_target(path: PathBuf) -> Target {
        Target {
            vscode: true,
            ..target(path, "servers", GENERIC_AGENT_ID)
        }
    }

    #[test]
    fn a_scoped_stdio_entry_launches_mcp_serve_with_that_scope() {
        let full = build_stdio_entry(Path::new("/vault"), "x", ServeScope::Full, false);
        assert_eq!(
            full["args"],
            json!(["mcp-serve"]),
            "full access adds no flag"
        );
        let tasks = build_stdio_entry(Path::new("/vault"), "x", ServeScope::Tasks, false);
        assert_eq!(tasks["args"], json!(["mcp-serve", "--scope", "tasks"]));
        assert!(tasks.get("type").is_none());
        let vs = build_stdio_entry(Path::new("/vault"), "x", ServeScope::Tasks, true);
        assert_eq!(vs["type"], "stdio");
    }

    #[test]
    fn serve_scopes_map_to_the_gateway_allowlists() {
        assert!(ServeScope::Full.allowlist().is_none());
        assert_eq!(
            ServeScope::Tasks.allowlist(),
            Some(hq_mcp::gateway::tasks_allowlist())
        );
    }

    /// VS Code's workspace file keys its servers under `servers`; `mcpServers` is ignored.
    #[test]
    fn the_project_vscode_file_uses_the_servers_key_and_drops_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let t = project_targets(dir.path())
            .into_iter()
            .find(|t| t.path.ends_with(".vscode/mcp.json"))
            .unwrap();
        write_json(
            &t.path,
            &json!({ "mcpServers": { "agent-hq": { "command": "old" }, "keep": { "command": "k" } } }),
        )
        .unwrap();
        write_target(&t, Path::new("/vault"), &EntryOptions::default()).unwrap();
        let root = read_json(&t.path).unwrap();
        assert_eq!(root["servers"]["agent-hq"]["type"], "stdio");
        assert!(
            root["mcpServers"].get("agent-hq").is_none(),
            "the ignored old entry is removed"
        );
        assert_eq!(
            root["mcpServers"]["keep"]["command"], "k",
            "other servers are untouched"
        );
    }

    #[test]
    fn a_remote_entry_asks_vscode_for_the_key_and_never_writes_it() {
        let dir = tempfile::tempdir().unwrap();
        let t = vscode_target(dir.path().join("mcp.json"));
        write_json(
            &t.path,
            &json!({ "inputs": [{ "id": "other", "type": "promptString" }], "servers": { "x": { "command": "y" } } }),
        )
        .unwrap();
        let opts = EntryOptions {
            remote_url: Some("https://hq.example.com/mcp".into()),
            ..EntryOptions::default()
        };
        write_target(&t, Path::new("/vault"), &opts).unwrap();
        write_target(&t, Path::new("/vault"), &opts).unwrap();
        let root = read_json(&t.path).unwrap();
        let entry = &root["servers"]["agent-hq"];
        assert_eq!(entry["type"], "http");
        assert_eq!(entry["url"], "https://hq.example.com/mcp");
        assert_eq!(
            entry["headers"]["Authorization"],
            "Bearer ${input:agent-hq-key}"
        );
        assert_eq!(root["servers"]["x"]["command"], "y");
        let inputs = root["inputs"].as_array().unwrap();
        assert_eq!(
            inputs.len(),
            2,
            "the existing input stays and ours is added once"
        );
        let ours = inputs.iter().find(|i| i["id"] == "agent-hq-key").unwrap();
        assert_eq!(ours["password"], true);
        let text = std::fs::read_to_string(&t.path).unwrap();
        assert_eq!(
            text.matches("Bearer ").count(),
            1,
            "one header, and only the placeholder"
        );
        assert!(text.contains("Bearer ${input:agent-hq-key}"));
    }

    #[test]
    fn a_remote_entry_is_only_written_to_vscode_files() {
        let dir = tempfile::tempdir().unwrap();
        let t = target(dir.path().join("mcp.json"), "mcpServers", "cursor");
        let opts = EntryOptions {
            remote_url: Some("https://hq.example.com/mcp".into()),
            ..EntryOptions::default()
        };
        assert!(
            write_target(&t, Path::new("/vault"), &opts)
                .unwrap()
                .is_none()
        );
        assert!(!t.path.exists());
    }

    #[test]
    fn a_legacy_target_is_never_written_but_can_be_cleaned() {
        let dir = tempfile::tempdir().unwrap();
        let t = Target {
            legacy: true,
            ..target(
                dir.path().join("settings.json"),
                "mcp.servers",
                "claude-code",
            )
        };
        write_json(
            &t.path,
            &json!({ "editor.fontSize": 14, "mcp.servers": { "agent-hq": { "command": "old" } } }),
        )
        .unwrap();
        assert!(
            write_target(&t, Path::new("/vault"), &EntryOptions::default())
                .unwrap()
                .is_none()
        );
        assert!(remove_target(&t).unwrap());
        let root = read_json(&t.path).unwrap();
        assert_eq!(root["editor.fontSize"], 14);
        assert!(root["mcp.servers"].get("agent-hq").is_none());
    }

    #[test]
    fn re_running_a_plain_install_keeps_a_narrowed_entry_and_a_flag_changes_it() {
        let dir = tempfile::tempdir().unwrap();
        let t = vscode_target(dir.path().join("mcp.json"));
        let scoped = EntryOptions {
            scope: Some(ServeScope::Tasks),
            ..EntryOptions::default()
        };
        write_target(&t, Path::new("/vault"), &scoped).unwrap();
        let args = |t: &Target| read_json(&t.path).unwrap()["servers"]["agent-hq"]["args"].clone();
        assert_eq!(args(&t), json!(["mcp-serve", "--scope", "tasks"]));

        write_target(&t, Path::new("/vault"), &EntryOptions::default()).unwrap();
        assert_eq!(
            args(&t),
            json!(["mcp-serve", "--scope", "tasks"]),
            "a plain re-install must not widen the entry"
        );

        let full = EntryOptions {
            scope: Some(ServeScope::Full),
            ..EntryOptions::default()
        };
        write_target(&t, Path::new("/vault"), &full).unwrap();
        assert_eq!(
            args(&t),
            json!(["mcp-serve"]),
            "asking for full is explicit"
        );
    }

    #[test]
    fn a_fresh_entry_without_a_flag_is_full() {
        let dir = tempfile::tempdir().unwrap();
        let t = vscode_target(dir.path().join("mcp.json"));
        write_target(&t, Path::new("/vault"), &EntryOptions::default()).unwrap();
        assert_eq!(
            read_json(&t.path).unwrap()["servers"]["agent-hq"]["args"],
            json!(["mcp-serve"])
        );
    }

    #[test]
    fn the_remote_snippet_is_a_complete_vscode_file() {
        let snippet: Value =
            serde_json::from_str(&remote_snippet("https://hq.example.com/mcp").unwrap()).unwrap();
        assert_eq!(
            snippet["servers"]["agent-hq"]["url"],
            "https://hq.example.com/mcp"
        );
        assert_eq!(snippet["inputs"][0]["id"], "agent-hq-key");
    }

    #[test]
    fn remote_urls_need_tls_except_on_this_machine_and_carry_no_secrets() {
        for ok in [
            "https://hq.example.com/mcp",
            "https://hq.example.com:8443/mcp",
            "HTTPS://HQ.EXAMPLE.COM/mcp",
            "http://localhost:5678/mcp",
            "http://LOCALHOST:5678/mcp",
            "http://127.0.0.1:5679/mcp",
            "http://127.0.0.2:5679/mcp",
            "http://[::1]:5678/mcp",
            "http://[0:0:0:0:0:0:0:1]:5678/mcp",
        ] {
            assert!(validate_remote_url(ok).is_ok(), "{ok}");
        }
        for bad in [
            "http://hq.example.com/mcp",
            "http://localhost.evil.example/mcp",
            "http://[::1].evil.example/mcp",
            "http://[::1]garbage/mcp",
            "https://user:pw@hq.example.com/mcp",
            "https://hq.example.com@evil.example/mcp",
            "https://hq.example.com/mcp?key=abc",
            "https://hq.example.com/mcp#frag",
            "https://",
            "https://:443/mcp",
            "ftp://hq.example.com/mcp",
            "hq.example.com/mcp",
            "https://hq.example.com/mcp ",
            "https://hq .example.com/mcp",
            "https://hq.example.com/mcp\n",
            "https://hq.exa\tmple.com/mcp",
            "http://8.8.8.8/mcp",
            "http://[2001:db8::1]/mcp",
        ] {
            assert!(validate_remote_url(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_validated_url_is_the_one_that_is_stored() {
        assert_eq!(
            validate_remote_url("HTTPS://HQ.Example.com/mcp").unwrap(),
            "https://hq.example.com/mcp"
        );
        assert_eq!(
            validate_remote_url("https://hq.example.com").unwrap(),
            "https://hq.example.com/"
        );
    }

    #[test]
    fn the_checker_says_what_is_wrong_with_an_entry_and_skips_files_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let t = target(dir.path().join("mcp.json"), "servers", "cursor");
        assert!(check_target(&t).is_none(), "no file");
        let check = |entry: Value| {
            write_json(&t.path, &json!({ "servers": { "agent-hq": entry } })).unwrap();
            check_target(&t).unwrap()
        };
        assert!(check(json!({ "type": "http", "url": "https://hq.example.com/mcp" })).is_ok());
        let bin = std::env::current_exe().unwrap();
        let bin = bin.to_string_lossy();
        assert!(check(json!({ "command": bin })).is_ok());
        assert!(check(json!({ "command": [bin, "mcp-serve"] })).is_ok());
        assert!(
            check(json!({ "command": "/nowhere/hq" }))
                .unwrap_err()
                .contains("/nowhere/hq")
        );
        assert!(check(json!({})).is_err());
        write_json(&t.path, &json!({ "servers": { "other": {} } })).unwrap();
        assert!(check_target(&t).is_none(), "no agent-hq entry");
        std::fs::write(&t.path, "// mine\n{ \"agent-hq\": 1 }").unwrap();
        assert!(check_target(&t).unwrap().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_config_stays_a_link_and_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("dotfiles.json");
        std::fs::write(&real, "{}").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = dir.path().join("mcp.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_json(&link, &json!({ "a": 1 })).unwrap();
        assert!(link.is_symlink());
        assert_eq!(read_json(&real).unwrap()["a"], 1);
        let mode = std::fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
    }

    fn entry_args(t: &Target) -> Value {
        read_json(&t.path).unwrap()["servers"]["agent-hq"]["args"].clone()
    }

    #[test]
    fn a_plain_install_keeps_a_remote_entry_and_an_explicit_choice_replaces_it() {
        let dir = tempfile::tempdir().unwrap();
        let t = vscode_target(dir.path().join("mcp.json"));
        let remote = EntryOptions {
            remote_url: Some("https://hq.example.com/mcp".into()),
            ..EntryOptions::default()
        };
        write_target(&t, Path::new("/vault"), &remote).unwrap();

        let plain = EntryOptions::default();
        assert!(keep_reason(&t, &plain).is_some());
        assert!(
            write_target(&t, Path::new("/vault"), &plain)
                .unwrap()
                .is_none()
        );
        let kept = read_json(&t.path).unwrap();
        assert_eq!(
            kept["servers"]["agent-hq"]["url"],
            "https://hq.example.com/mcp"
        );
        assert!(
            kept["servers"]["agent-hq"].get("command").is_none(),
            "no local full-access server appeared"
        );

        let full = EntryOptions {
            scope: Some(ServeScope::Full),
            ..EntryOptions::default()
        };
        assert!(
            write_target(&t, Path::new("/vault"), &full)
                .unwrap()
                .is_some()
        );
        assert!(
            read_json(&t.path).unwrap()["servers"]["agent-hq"]
                .get("command")
                .is_some()
        );
    }

    #[test]
    fn a_plain_install_keeps_an_entry_that_relays_to_another_hq() {
        let dir = tempfile::tempdir().unwrap();
        for args in [
            json!(["mcp-serve", "--remote", "server"]),
            json!(["mcp-serve", "--remote=server"]),
        ] {
            let t = target(dir.path().join("relay.json"), "mcpServers", "cursor");
            let relay =
                json!({ "mcpServers": { "agent-hq": { "command": "hq", "args": args.clone() } } });
            write_json(&t.path, &relay).unwrap();

            let plain = EntryOptions::default();
            assert!(keep_reason(&t, &plain).is_some(), "{args}");
            assert!(
                write_target(&t, Path::new("/vault"), &plain)
                    .unwrap()
                    .is_none()
            );
            assert_eq!(read_json(&t.path).unwrap(), relay);
            assert_eq!(describe(&t), "installed (remote HQ)");
        }
    }

    #[test]
    fn opencodes_own_form_of_a_relay_is_kept_too() {
        let dir = tempfile::tempdir().unwrap();
        let t = target(dir.path().join("opencode.json"), "mcp", "opencode");
        let relay = json!({ "mcp": { "agent-hq": {
            "type": "local",
            "command": ["hq", "mcp-serve", "--remote", "server"],
            "enabled": true,
        } } });
        write_json(&t.path, &relay).unwrap();
        assert!(keep_reason(&t, &EntryOptions::default()).is_some());
        assert_eq!(describe(&t), "installed (remote HQ)");
    }

    #[test]
    fn a_change_keeps_a_backup_and_repeating_it_does_not_replace_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let t = target(dir.path().join("mcp.json"), "mcpServers", "cursor");
        let backup = dir.path().join("mcp.json.hq-backup");
        let original = json!({ "mcpServers": { "other": { "command": "x" } } });
        write_json(&t.path, &original).unwrap();
        assert!(!backup.exists(), "a new file has nothing to back up");

        write_target(&t, Path::new("/vault"), &EntryOptions::default()).unwrap();
        assert_eq!(read_json(&backup).unwrap(), original);

        write_target(&t, Path::new("/vault"), &EntryOptions::default()).unwrap();
        assert_eq!(
            read_json(&backup).unwrap(),
            original,
            "the second install changed nothing"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_backup_is_as_private_as_the_file_it_copies() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mcp.json");
        std::fs::write(&path, "{}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        back_up(&path).unwrap();
        let mode = std::fs::metadata(dir.path().join("mcp.json.hq-backup"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn copilot_gets_its_entry_in_the_file_it_reads_and_in_its_form() {
        let dir = tempfile::tempdir().unwrap();
        let t = Target {
            copilot: true,
            ..target(
                dir.path().join("mcp-config.json"),
                "mcpServers",
                "github-copilot",
            )
        };
        write_target(&t, Path::new("/vault"), &EntryOptions::default()).unwrap();
        let entry = &read_json(&t.path).unwrap()["mcpServers"]["agent-hq"];
        assert_eq!(entry["type"], "local");
        assert_eq!(entry["tools"], json!(["*"]));

        let targets = global_targets("copilot").unwrap();
        let live: Vec<&Target> = targets.iter().filter(|t| !t.legacy).collect();
        assert_eq!(live.len(), 1);
        assert!(live[0].path.ends_with(".copilot/mcp-config.json"));
    }

    #[test]
    fn claude_code_is_written_only_where_it_reads_servers() {
        let targets = global_targets("claude-code").unwrap();
        let live: Vec<&Target> = targets.iter().filter(|t| !t.legacy).collect();
        assert_eq!(live.len(), 1);
        assert!(live[0].path.ends_with(".claude.json"));
    }

    #[test]
    fn every_spelling_of_scope_counts_as_narrowed_and_unknown_ones_are_never_widened() {
        let cases = [
            (
                json!(["mcp-serve", "--scope", "tasks"]),
                Existing::Local(ServeScope::Tasks),
            ),
            (
                json!(["mcp-serve", "--scope=tasks"]),
                Existing::Local(ServeScope::Tasks),
            ),
            (
                json!(["mcp-serve", "--scope", "full"]),
                Existing::Local(ServeScope::Full),
            ),
            (json!(["mcp-serve"]), Existing::Local(ServeScope::Full)),
            (
                json!(["mcp-serve", "--scope", "vault-only"]),
                Existing::Unrecognized,
            ),
            (
                json!(["mcp-serve", "--scope=Tasks"]),
                Existing::Unrecognized,
            ),
            (json!(["mcp-serve", "--scope"]), Existing::Unrecognized),
        ];
        for (args, expected) in cases {
            assert_eq!(
                classify(&json!({ "command": "hq", "args": args.clone() })),
                expected,
                "{args}"
            );
        }

        let dir = tempfile::tempdir().unwrap();
        let t = vscode_target(dir.path().join("mcp.json"));
        write_json(
            &t.path,
            &json!({ "servers": { "agent-hq": { "command": "hq", "args": ["mcp-serve", "--scope=restricted-future"] } } }),
        )
        .unwrap();
        assert!(
            write_target(&t, Path::new("/vault"), &EntryOptions::default())
                .unwrap()
                .is_none()
        );
        assert_eq!(
            entry_args(&t),
            json!(["mcp-serve", "--scope=restricted-future"])
        );
    }

    #[test]
    fn an_unreadable_antigravity_style_file_is_not_overwritten_by_a_plain_install() {
        let dir = tempfile::tempdir().unwrap();
        let t = Target {
            key: None,
            ..target(dir.path().join("agent-hq.json"), "unused", "antigravity")
        };
        std::fs::write(&t.path, "{ \"command\": // hand edited\n }").unwrap();
        assert!(write_target(&t, Path::new("/vault"), &EntryOptions::default()).is_err());
        assert!(
            std::fs::read_to_string(&t.path)
                .unwrap()
                .contains("hand edited")
        );

        // Asking for a scope on purpose replaces it.
        let on_purpose = EntryOptions {
            scope: Some(ServeScope::Tasks),
            ..EntryOptions::default()
        };
        assert!(
            write_target(&t, Path::new("/vault"), &on_purpose)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            read_json(&t.path).unwrap()["args"],
            json!(["mcp-serve", "--scope", "tasks"])
        );
    }

    #[test]
    fn status_says_how_far_an_entry_reaches() {
        let dir = tempfile::tempdir().unwrap();
        let t = vscode_target(dir.path().join("mcp.json"));
        assert_eq!(describe(&t), "not found");
        write_target(&t, Path::new("/vault"), &EntryOptions::default()).unwrap();
        assert_eq!(describe(&t), "installed (full access)");
        let tasks = EntryOptions {
            scope: Some(ServeScope::Tasks),
            ..EntryOptions::default()
        };
        write_target(&t, Path::new("/vault"), &tasks).unwrap();
        assert_eq!(describe(&t), "installed (tasks only)");
        let remote = EntryOptions {
            remote_url: Some("https://hq.example.com/mcp".into()),
            ..EntryOptions::default()
        };
        write_target(&t, Path::new("/vault"), &remote).unwrap();
        assert_eq!(describe(&t), "installed (remote HQ)");
    }

    #[test]
    fn the_legacy_check_finds_both_spellings_of_the_old_setting() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = |name: &str, body: Value| {
            let t = Target {
                legacy: true,
                ..target(dir.path().join(name), "mcp.servers", "claude-code")
            };
            write_json(&t.path, &body).unwrap();
            t
        };
        assert!(has_entry(&legacy(
            "flat.json",
            json!({ "mcp.servers": { "agent-hq": {} } })
        )));
        assert!(has_entry(&legacy(
            "nested.json",
            json!({ "mcp": { "servers": { "agent-hq": {} } } })
        )));
        assert!(!has_entry(&legacy(
            "none.json",
            json!({ "editor.fontSize": 14 })
        )));
    }
}
