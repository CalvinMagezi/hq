use anyhow::Result;
use hq_core::config::HqConfig;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use super::cursor_mcp_config::{self, EntryOptions, ServeScope, Target};

/// Which config files an `hq mcp` subcommand touches.
#[derive(Default)]
pub struct Scope {
    /// One client from `GLOBAL_CLIENTS`, or `project`; every client when unset.
    pub target: Option<String>,
    /// Skip the project-level files.
    pub global: bool,
    /// Project directory for the project-level files (default: cwd).
    pub path: Option<PathBuf>,
    /// What the written stdio entries may reach (`hq mcp-serve --scope`). Unset keeps what
    /// an existing entry has.
    pub access: Option<ServeScope>,
    /// Write a remote entry for this HQ `/mcp` URL instead (VS Code files only).
    pub url: Option<String>,
}

/// Install, check, or remove HQ MCP server configuration.
pub async fn run(config: &HqConfig, sub: &str, scope: Scope) -> Result<()> {
    match sub {
        "install" => install(config, &scope),
        "status" | "" => status(config, &scope),
        "remove" => remove(&scope),
        "doctor" => doctor(config).await,
        other => {
            println!(
                "Usage: hq mcp [status|install|remove|doctor] [path] [--target <client>] [--global]"
            );
            super::unknown_unless_help(other)
        }
    }
}

fn project_dir(scope: &Scope) -> Result<PathBuf> {
    let project = match &scope.path {
        Some(p) => p.clone(),
        None => std::env::current_dir()?,
    };
    if !project.is_dir() {
        anyhow::bail!("not a directory: {}", project.display());
    }
    Ok(project)
}

fn selected_targets(scope: &Scope) -> Result<Vec<Target>> {
    match scope.target.as_deref() {
        Some("project") => Ok(cursor_mcp_config::project_targets(&project_dir(scope)?)),
        Some(client) => cursor_mcp_config::global_targets(client),
        None => {
            let mut targets = Vec::new();
            for client in cursor_mcp_config::GLOBAL_CLIENTS {
                targets.extend(cursor_mcp_config::global_targets(client)?);
            }
            if !scope.global {
                targets.extend(cursor_mcp_config::project_targets(&project_dir(scope)?));
            }
            Ok(targets)
        }
    }
}

/// The VS Code targets are the only ones that take a remote entry.
fn remote_target_ok(target: Option<&str>) -> bool {
    matches!(target, None | Some("vscode") | Some("project"))
}

fn install(config: &HqConfig, scope: &Scope) -> Result<()> {
    let mut remote_url = None;
    if let Some(url) = &scope.url {
        remote_url = Some(cursor_mcp_config::validate_remote_url(url)?);
        if !remote_target_ok(scope.target.as_deref()) {
            anyhow::bail!(
                "--url writes VS Code's remote form, so it works with --target vscode or --target project"
            );
        }
        if scope.access.is_some() {
            anyhow::bail!(
                "--scope applies to a local server; the key you give a remote HQ sets its scope"
            );
        }
    }
    if scope.access.is_some_and(|a| a != ServeScope::Full) && scope.target.is_none() {
        anyhow::bail!(
            "--scope narrows the entries it writes, so name the client with --target (for example --target vscode) \
             instead of rewriting every client's config, including your own full-access ones"
        );
    }
    // In Lite the server only has task tools, so a plain install writes the tasks scope: the
    // entry then says what it reaches, even if someone later edits the profile.
    let default_scope =
        (config.profile.is_lite() && remote_url.is_none()).then_some(ServeScope::Tasks);
    let opts = EntryOptions {
        scope: scope.access.or(default_scope),
        remote_url,
    };
    println!("Installing HQ MCP server configuration...\n");
    let mut installed = 0;
    let mut kept = 0;
    let mut written: Vec<PathBuf> = Vec::new();
    let mut legacy: Vec<Target> = Vec::new();
    for t in selected_targets(scope)? {
        if t.legacy {
            legacy.push(t);
            continue;
        }
        if let Some(why) = cursor_mcp_config::keep_reason(&t, &opts) {
            println!("  Kept {} ({why})", t.path.display());
            kept += 1;
            continue;
        }
        let shown_scope = if opts.remote_url.is_some() {
            "remote".to_string()
        } else {
            match cursor_mcp_config::effective_scope(&t, &opts) {
                ServeScope::Full => "full access".to_string(),
                ServeScope::Tasks => "tasks only".to_string(),
            }
        };
        match cursor_mcp_config::write_target(&t, &config.vault_path, &opts) {
            Ok(Some(path)) => {
                println!("  Installed to: {} ({shown_scope})", path.display());
                if t.copilot {
                    println!(
                        "  Note: Copilot now loads HQ's tools in every session. Add agent-hq to the --disable-mcp-server list of any lean profile."
                    );
                }
                written.push(path.to_path_buf());
                installed += 1;
            }
            Ok(None) => {}
            Err(e) => eprintln!("  Warning: Could not update {}: {e}", t.path.display()),
        }
    }
    // An old location HQ no longer writes. Its entry is left alone, since that file is
    // usually JSONC with the user's own settings; say where it is so they can drop it.
    for t in legacy {
        let replaced = t
            .path
            .parent()
            .is_some_and(|dir| written.iter().any(|w| w.parent() == Some(dir)));
        if replaced && t.path.ends_with("settings.json") && cursor_mcp_config::has_entry(&t) {
            println!(
                "  Note: {} still has an older agent-hq entry (the \"mcp.servers\" setting). VS Code now reads mcp.json, so delete that entry from settings.json yourself; HQ leaves the file alone because it is usually JSONC with your own settings.",
                t.path.display()
            );
        }
    }

    if installed == 0 && kept > 0 {
        println!("\nNothing changed.");
    } else if installed == 0 {
        println!("No supported AI editor configs found.");
        if let Some(url) = &opts.remote_url {
            println!(
                "Add this to a VS Code mcp.json (a workspace's .vscode/mcp.json, or --target project):\n"
            );
            println!("{}", cursor_mcp_config::remote_snippet(url)?);
            return Ok(());
        }
        let entry = cursor_mcp_config::build_mcp_server_entry(&config.vault_path, "claude-code");
        println!("Manually add the MCP server to your editor config:\n");
        println!("{}", serde_json::to_string_pretty(&entry)?);
    } else {
        println!("\nMCP server configured for {installed} target(s).");
    }
    Ok(())
}

fn status(config: &HqConfig, scope: &Scope) -> Result<()> {
    println!("MCP Server Status");
    println!("=================\n");
    for t in selected_targets(scope)? {
        println!(
            "  {}: {}",
            t.path.display(),
            cursor_mcp_config::describe(&t)
        );
    }
    println!("  Vault: {}", config.vault_path.display());
    println!("\nTo change these files: hq mcp install or hq mcp remove");
    Ok(())
}

/// Files the retired `hq link` injected a marked context block into.
const LEGACY_CONTEXT_FILES: &[&str] = &[
    "AGENTS.md",
    ".agent/AGENTS.md",
    "CLAUDE.md",
    ".claude/rules.md",
    ".github/copilot-instructions.md",
    ".opencode/instructions.md",
];
const LEGACY_MARKER_START: &str = "<!-- agent-hq:start -->";
const LEGACY_MARKER_END: &str = "<!-- agent-hq:end -->";

fn remove(scope: &Scope) -> Result<()> {
    // Without a path or target, only per-user configs: a repo's tracked project files change only on request.
    let touches_project = scope.path.is_some() || scope.target.as_deref() == Some("project");
    let scope = Scope {
        target: scope.target.clone(),
        global: scope.global || !touches_project,
        path: scope.path.clone(),
        ..Scope::default()
    };
    println!("Removing HQ MCP server from configs...\n");
    if touches_project {
        strip_legacy_context(&project_dir(&scope)?);
    }
    for t in selected_targets(&scope)? {
        match cursor_mcp_config::remove_target(&t) {
            Ok(true) => println!("  Removed from: {}", t.path.display()),
            Ok(false) => {}
            Err(e) => eprintln!("  Warning: Could not update {}: {e}", t.path.display()),
        }
    }
    println!("\nDone.");
    Ok(())
}

/// Removes the context blocks and Cursor rule the retired `hq link` wrote into a repo.
fn strip_legacy_context(project: &Path) {
    for rel in LEGACY_CONTEXT_FILES {
        let path = project.join(rel);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let (Some(start), Some(end)) =
            (text.find(LEGACY_MARKER_START), text.find(LEGACY_MARKER_END))
        else {
            continue;
        };
        if end < start {
            continue;
        }
        let before = text[..start].trim_end();
        let after = text[end + LEGACY_MARKER_END.len()..].trim_start();
        let rest = match (before.is_empty(), after.is_empty()) {
            (true, true) => String::new(),
            (true, false) => after.to_string(),
            (false, true) => format!("{before}\n"),
            (false, false) => format!("{before}\n\n{after}"),
        };
        let result = if rest.is_empty() {
            std::fs::remove_file(&path)
        } else {
            hq_core::fs_atomic::write_atomic(&path, rest.as_bytes())
        };
        match result {
            Ok(()) => println!("  Removed old HQ context from: {}", path.display()),
            Err(e) => eprintln!("  Warning: Could not update {}: {e}", path.display()),
        }
    }
    let rule = project.join(".cursor/rules/agent-hq.mdc");
    if rule.exists() && std::fs::remove_file(&rule).is_ok() {
        println!("  Removed: {}", rule.display());
    }
}

/// How long `doctor` waits for the server's first answer. A phone needs several seconds to open
/// a large vault.
const HANDSHAKE_WAIT: Duration = Duration::from_secs(30);

/// Starts `hq mcp-serve` the way an app does and waits for its answer to `initialize`. Returns the
/// version it says it is, or why there was none.
fn handshake(binary: &Path, vault: &Path, wait: Duration) -> std::result::Result<String, String> {
    use std::process::{Command, Stdio};
    const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"doctor","version":"1.0"}}}"#;
    let log = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    let stderr = log.reopen().map_err(|e| e.to_string())?;
    let mut server = Command::new(binary)
        .arg("mcp-serve")
        .env("HQ_VAULT_PATH", vault)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()
        .map_err(|e| format!("it did not start: {e}"))?;
    // Kept open until the answer is in: the server ends when its input does.
    let mut stdin = server.stdin.take();
    if let Some(pipe) = stdin.as_mut() {
        let _ = writeln!(pipe, "{INITIALIZE}");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(out) = server.stdout.take() {
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(out).lines().map_while(|l| l.ok()) {
                let Ok(answer) = serde_json::from_str::<serde_json::Value>(&line) else {
                    continue;
                };
                if answer["id"] == 1 {
                    let _ = tx.send(answer);
                    break;
                }
            }
        });
    }
    let answer = rx.recv_timeout(wait);
    let _ = server.kill();
    let _ = server.wait();
    drop(stdin);
    match answer {
        Ok(a) if a.get("result").is_some() => Ok(a["result"]["serverInfo"]["version"]
            .as_str()
            .unwrap_or("unknown version")
            .to_string()),
        Ok(a) => Err(format!("it refused: {}", a["error"]["message"])),
        Err(RecvTimeoutError::Timeout) => {
            Err(format!("no answer within {} seconds", wait.as_secs()))
        }
        Err(RecvTimeoutError::Disconnected) => {
            let said = std::fs::read_to_string(log.path()).unwrap_or_default();
            let last = said.lines().rev().find(|l| !l.trim().is_empty());
            Err(format!(
                "it ended without answering{}",
                last.map(|l| format!(": {}", l.trim())).unwrap_or_default()
            ))
        }
    }
}

/// Checks that HQ's tools can reach the apps on this machine: the program, the vault, each app's
/// entry and a real first exchange with the server.
async fn doctor(config: &HqConfig) -> Result<()> {
    println!("HQ MCP Doctor");
    println!("=============\n");
    let mut problems: Vec<String> = Vec::new();

    let installed = HqConfig::bin_path();
    let binary = if installed.exists() {
        println!("  Program: {}", installed.display());
        installed
    } else {
        problems.push(format!(
            "HQ is not installed at {}, where the apps look for it. From a copy of the source run ./scripts/install-hq.sh, or set HQ_BIN_PATH.",
            installed.display()
        ));
        std::env::current_exe().unwrap_or(installed)
    };
    if config.vault_path.exists() {
        println!("  Vault: {}", config.vault_path.display());
    } else {
        problems.push(format!(
            "The vault folder {} is not there. Check vault_path in the config, or run `hq install`.",
            config.vault_path.display()
        ));
    }

    let mut entries = 0;
    for t in selected_targets(&Scope::default())? {
        if t.legacy {
            continue;
        }
        match cursor_mcp_config::check_target(&t) {
            None => {}
            Some(Ok(what)) => {
                println!("  {}: {what}", t.path.display());
                entries += 1;
            }
            Some(Err(why)) => {
                problems.push(format!("{}: {why}", t.path.display()));
                entries += 1;
            }
        }
    }
    if entries == 0 {
        println!("  No app here is set up to use HQ. `hq mcp install` sets up the ones it finds.");
    }

    // Without a vault the server would make one, so there is nothing to try yet.
    if config.vault_path.exists() {
        let started = Instant::now();
        match handshake(&binary, &config.vault_path, HANDSHAKE_WAIT) {
            Ok(version) => println!(
                "  Server: answers in {:.1} s (version {version})",
                started.elapsed().as_secs_f32()
            ),
            Err(why) => problems.push(format!("The server did not answer: {why}")),
        }
    }

    if problems.is_empty() {
        println!(
            "\nEverything works. An app that was already open needs a restart to see a change."
        );
        return Ok(());
    }
    println!();
    for problem in &problems {
        println!("  ✗ {problem}");
    }
    match problems.len() {
        1 => anyhow::bail!("1 thing to fix"),
        n => anyhow::bail!("{n} things to fix"),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn server(dir: &Path, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("hq");
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn the_doctor_tells_a_server_that_answers_from_one_that_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let wait = Duration::from_secs(10);
        // Answers the first line it is given, and only that: the framing has to be a line.
        let good = server(
            dir.path(),
            r#"read -r line; case "$line" in *'"initialize"'*) echo '{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"agent-hq","version":"9.9"}}}';; esac; read -r more"#,
        );
        assert_eq!(handshake(&good, dir.path(), wait).unwrap(), "9.9");
        let broken = server(
            dir.path(),
            "echo 'agent-hq: the database is locked' >&2; exit 1",
        );
        let why = handshake(&broken, dir.path(), wait).unwrap_err();
        assert!(why.contains("the database is locked"), "{why}");
        let silent = server(dir.path(), "exec sleep 60");
        let why = handshake(&silent, dir.path(), Duration::from_millis(200)).unwrap_err();
        assert!(why.contains("no answer"), "{why}");
    }
}
