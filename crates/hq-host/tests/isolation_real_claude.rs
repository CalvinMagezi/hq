//! The isolation flags against the real Claude Code binary.
//!
//! Opt in: `cargo test -p hq-host --test isolation_real_claude -- --ignored`. It needs the
//! `claude` CLI on PATH and no login: a made-up API key is enough, because the servers are loaded
//! (and logged) before the first request is made. It writes only to its own temporary directory.
#![cfg(unix)]

use serde_json::json;
use std::path::Path;
use std::process::Command;

/// Runs claude with a home that has one global MCP server, `session_flags` on the command line,
/// and returns the debug log (which names every MCP server the run tried to start).
fn run_and_log(session_flags: &[String], extra_env: &[(String, String)]) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join(".claude.json"),
        json!({
            "hasCompletedOnboarding": true,
            "mcpServers": { "leak-global": { "type": "stdio", "command": "/bin/echo", "args": ["hi"] } },
        })
        .to_string(),
    )
    .unwrap();
    let session = tmp.path().join("session.json");
    std::fs::write(
        &session,
        hq_host::claude_mcp_config("http://127.0.0.1:9/mcp", "hqs_test").to_string(),
    )
    .unwrap();
    let log = tmp.path().join("debug.log");
    let mut cmd = Command::new("claude");
    cmd.args(["-p", "hi", "--mcp-config"])
        .arg(&session)
        .args(session_flags)
        .arg("--debug-file")
        .arg(&log)
        .args(["--debug", "mcp"])
        .current_dir(tmp.path())
        .env("HOME", &home)
        .env("ANTHROPIC_API_KEY", "sk-ant-not-real")
        .envs(extra_env.iter().cloned());
    let _ = run_with_limit(cmd, tmp.path());
    std::fs::read_to_string(&log).unwrap_or_default()
}

fn run_with_limit(mut cmd: Command, _dir: &Path) -> std::io::Result<()> {
    let mut child = cmd
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        if child.try_wait()?.is_some() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let _ = child.kill();
    Ok(())
}

#[test]
#[ignore = "needs the claude CLI on PATH; run with --ignored"]
fn a_strict_claude_loads_hqs_session_server_and_none_of_the_owners() {
    // The control: without the flags the owner's global server is started next to HQ's, so a pass
    // below means the flags did it and not that the log was empty.
    let wide = run_and_log(&[], &[]);
    assert!(wide.contains("MCP server \"hq-session\""), "{wide}");
    assert!(
        wide.contains("MCP server \"leak-global\""),
        "the control run should have loaded the global server"
    );

    let strict = run_and_log(
        &hq_host::isolation::flags("claude"),
        &hq_host::isolation::env("claude"),
    );
    assert!(strict.contains("MCP server \"hq-session\""), "{strict}");
    assert!(
        !strict.contains("MCP server \"leak-global\""),
        "the owner's global server was started under the isolation flags"
    );
    // A made-up key has no connectors to load either way, so what can be checked is that the
    // variable was read: Claude says so when it skips the connectors tied to the account.
    assert!(
        strict.contains("[claudeai-mcp] Disabled via env var"),
        "the account connectors were not switched off by ENABLE_CLAUDEAI_MCP_SERVERS"
    );
}
