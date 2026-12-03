//! Connecting terminal agents to HQ as one launched session: the flags each kind is started
//! with, the environment the secret travels in, and that both survive a restart of the host.
#![cfg(unix)]

use hq_host::{Host, ReadSource, SpawnSpec};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);
const URL: &str = "https://hq.example/mcp";
const SECRET: &str = "hqs_session_secret";

fn sh(script: &str) -> Vec<String> {
    vec!["sh".to_string(), "-c".to_string(), script.to_string()]
}

fn screen(host: &Host, name: &str) -> String {
    host.read(name, ReadSource::Visible, 0).unwrap_or_default()
}

fn wait_for(host: &Host, name: &str, want: &str) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        let text = screen(host, name);
        if text.contains(want) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "{name} never showed {want:?}; screen:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn spec(name: &str, agent: &str, script: &str) -> SpawnSpec {
    let mut spec = SpawnSpec::new(name, sh(script), std::env::temp_dir());
    spec.agent = Some(agent.to_string());
    spec.resume_argv = Some(sh(script));
    spec
}

fn host_in(dir: &std::path::Path) -> Host {
    let host = Host::new().with_state_dir(dir);
    host.set_run_dir(dir);
    host
}

#[test]
fn each_wired_kind_gets_its_own_flags_and_nothing_else_does() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let host = host_in(&dir);
    for agent in ["claude", "copilot", "codex", "opencode"] {
        host.write_mcp_config("s1", agent, URL, SECRET).unwrap();
        let flags = host.hook_flags("s1", agent);
        let file = dir.join("mcp/s1.json").to_string_lossy().into_owned();
        match agent {
            "claude" => {
                assert_eq!(&flags[..2], ["--mcp-config", file.as_str()]);
                assert!(flags.contains(&"--settings".to_string()), "hooks stay");
            }
            "copilot" => assert_eq!(flags, ["--additional-mcp-config", &format!("@{file}")]),
            "codex" => {
                assert_eq!(flags.len(), 6, "{flags:?}");
                assert_eq!(flags[0], "-c");
                assert!(flags[1].contains(URL));
            }
            _ => assert!(flags.is_empty(), "opencode takes no flags: {flags:?}"),
        }
        assert!(
            flags.iter().all(|f| !f.contains(SECRET)),
            "the secret is never on a command line: {flags:?}"
        );
    }
    // A kind with no per-run mechanism writes nothing and gets nothing.
    for agent in ["cursor", "agy", "pi"] {
        host.write_mcp_config("s2", agent, URL, SECRET).unwrap();
        assert!(!dir.join("mcp/s2.json").exists(), "{agent}");
        assert!(host.hook_flags("s2", agent).is_empty(), "{agent}");
    }
}

#[test]
fn copilots_file_lists_its_tools_and_claudes_does_not_need_to() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let host = host_in(&dir);
    host.write_mcp_config("c1", "copilot", URL, SECRET).unwrap();
    let cfg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("mcp/c1.json")).unwrap()).unwrap();
    let server = &cfg["mcpServers"]["hq-session"];
    assert_eq!(server["type"], "http");
    assert_eq!(server["tools"], serde_json::json!(["*"]));
    assert_eq!(
        server["headers"]["Authorization"],
        format!("Bearer {SECRET}")
    );
}

#[test]
fn codex_and_opencode_read_the_secret_from_their_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let host = host_in(&dir);
    host.write_mcp_config("x1", "codex", URL, SECRET).unwrap();
    host.spawn(spec(
        "x1",
        "codex",
        "echo TOKEN=$HQ_SESSION_TOKEN; sleep 60",
    ))
    .unwrap();
    wait_for(&host, "x1", &format!("TOKEN={SECRET}"));

    host.write_mcp_config("o1", "opencode", URL, SECRET)
        .unwrap();
    host.spawn(spec(
        "o1",
        "opencode",
        "echo TOKEN=$HQ_SESSION_TOKEN; echo CFG=$OPENCODE_CONFIG_CONTENT; sleep 60",
    ))
    .unwrap();
    let text = wait_for(&host, "o1", "CFG=");
    assert!(text.contains(&format!("TOKEN={SECRET}")), "{text}");
    assert!(
        text.contains("{env:HQ_SESSION_TOKEN}") || text.contains("env:HQ_SESSION_TOKEN"),
        "the inline config names the variable, not the secret: {text}"
    );
    assert!(
        !text
            .replace(&format!("TOKEN={SECRET}"), "")
            .contains(SECRET),
        "the secret appears only as the variable: {text}"
    );
}

#[test]
fn an_agent_without_a_connection_or_of_another_kind_gets_no_secret() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let host = host_in(&dir);
    // Written for codex, but this agent is a different kind: it must not see the secret.
    host.write_mcp_config("y1", "codex", URL, SECRET).unwrap();
    host.spawn(spec(
        "y1",
        "cursor",
        "echo TOKEN=[$HQ_SESSION_TOKEN]; sleep 60",
    ))
    .unwrap();
    wait_for(&host, "y1", "TOKEN=[]");
    // Nothing written at all.
    host.spawn(spec(
        "y2",
        "codex",
        "echo TOKEN=[$HQ_SESSION_TOKEN]; sleep 60",
    ))
    .unwrap();
    wait_for(&host, "y2", "TOKEN=[]");
}

#[test]
fn what_the_starter_sets_wins_over_the_connection() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let host = host_in(&dir);
    host.write_mcp_config("z1", "opencode", URL, SECRET)
        .unwrap();
    let mut s = spec(
        "z1",
        "opencode",
        "echo CFG=[$OPENCODE_CONFIG_CONTENT]; sleep 60",
    );
    s.env = vec![("OPENCODE_CONFIG_CONTENT".into(), "{\"own\":1}".into())];
    host.spawn(s).unwrap();
    wait_for(&host, "z1", "CFG=[{\"own\":1}]");
}

#[test]
fn a_restarted_host_gives_the_agent_its_secret_again_from_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let first = host_in(&dir);
    first.write_mcp_config("r1", "codex", URL, SECRET).unwrap();
    first
        .spawn(spec(
            "r1",
            "codex",
            "echo TOKEN=$HQ_SESSION_TOKEN; sleep 60",
        ))
        .unwrap();
    wait_for(&first, "r1", &format!("TOKEN={SECRET}"));
    // The state file lists no variable the starter must send again: the secret is not one.
    assert!(first.awaiting().is_empty());
    first.shutdown();

    let next = host_in(&dir);
    assert_eq!(next.restore().restored, ["r1"]);
    wait_for(&next, "r1", &format!("TOKEN={SECRET}"));
}

#[test]
fn a_removed_agents_connection_file_goes_with_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let host = host_in(&dir);
    host.write_mcp_config("g1", "copilot", URL, SECRET).unwrap();
    host.spawn(spec("g1", "copilot", "sleep 60")).unwrap();
    assert!(dir.join("mcp/g1.json").exists());
    host.remove("g1").unwrap();
    assert!(!dir.join("mcp/g1.json").exists());
}
