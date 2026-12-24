//! `NativeBackend` against a real in-process host and real processes.
#![cfg(unix)]

use hq_host::{Host, Server, StopHandle};
use hq_tools::agent_host::{
    AgentHostError, AgentStatus, HostBackend, LaunchRequest, NativeBackend, PromptOutcome,
    QuotaAsk, QuotaProfile,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);

struct Running {
    dir: tempfile::TempDir,
    stop: StopHandle,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Running {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::bind(&dir.path().join("run"), Arc::new(Host::new())).unwrap();
        let stop = server.stop_handle();
        let thread = std::thread::spawn(move || server.serve());
        Self {
            dir,
            stop,
            thread: Some(thread),
        }
    }

    fn backend(&self) -> NativeBackend {
        NativeBackend::new(self.dir.path().join("run"))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// `cat` run as an agent of `kind`: it echoes what it is sent.
fn cat(name: &str, kind: &str) -> LaunchRequest {
    LaunchRequest {
        name: name.into(),
        kind: kind.into(),
        cwd: std::env::temp_dir().to_string_lossy().into(),
        label: "t".into(),
        env: vec![("HQ_TEST".into(), "1".into())],
        args: vec![],
        // A function ignores the extra flags (such as --settings) a launch adds.
        command: Some("f() { echo started; cat; }; f".into()),
        resume_args: None,
        mcp: None,
        start_timeout: WAIT,
        policy: None,
        acp_argv: None,
        acp_model: None,
        strict: false,
        unsandboxed: None,
        grants: Default::default(),
        meta: vec![],
    }
}

fn read_until(b: &NativeBackend, name: &str, needle: &str) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        let text = b.read(name, 50).unwrap();
        if text.contains(needle) || Instant::now() > deadline {
            return text;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn quota_runs_a_profile_reader_on_the_host() {
    let host = Running::start();
    let printed =
        r#"{"account":"team","windows":[{"label":"month","kind":"dollars","used_percent":12.5}]}"#;
    let ask = QuotaAsk {
        lane: Some("gateway".into()),
        disabled: Vec::new(),
        custom: vec![QuotaProfile {
            lane: "gateway".into(),
            command: vec!["/bin/sh".into(), "-c".into(), format!("echo '{printed}'")],
            timeout_secs: 5,
        }],
        claude_profiles: Vec::new(),
        codex_profiles: Vec::new(),
    };
    let quotas = host.backend().quota(&ask).unwrap();
    assert_eq!(quotas.len(), 1);
    assert_eq!(quotas[0].lane, "gateway");
    assert_eq!(quotas[0].windows[0].used_percent, Some(12.5));
}

#[test]
fn an_unreachable_host_is_reported_as_unreachable() {
    let b = NativeBackend::new("/nonexistent/hq-host-run");
    assert!(matches!(
        b.version(),
        Err(AgentHostError::Unreachable { .. })
    ));
}

#[test]
fn launch_send_read_and_close_round_trip() {
    let host = Running::start();
    let b = host.backend();
    assert!(!b.version().unwrap().is_empty());

    let launched = b.launch(&cat("hs-one", "kimi")).unwrap();
    assert!(
        launched.ready,
        "a kind without rules has no state to wait for"
    );
    assert_eq!(launched.pane_id, "hs-one");
    assert_eq!(b.agents().unwrap().len(), 1);
    assert!(b.shell_pid("hs-one").is_some());

    b.send_text("hs-one", "hello-native").unwrap();
    let text = read_until(&b, "hs-one", "hello-native");
    assert!(text.contains("hello-native"), "screen was: {text}");
    assert_eq!(b.read_sourced("hs-one", 50).unwrap().1, "recent-unwrapped");

    b.close_workspace("hs-one").unwrap();
    assert!(b.agent("hs-one").unwrap().is_none());
    b.close_workspace("hs-one").unwrap();
}

#[test]
fn a_taken_name_is_an_api_error() {
    let host = Running::start();
    let b = host.backend();
    b.launch(&cat("hs-dup", "kimi")).unwrap();
    match b.launch(&cat("hs-dup", "kimi")) {
        Err(AgentHostError::Api { code, .. }) => assert_eq!(code, "name_taken"),
        other => panic!("expected name_taken, got {other:?}"),
    }
}

#[test]
fn invalid_keys_are_refused_before_they_reach_the_host() {
    let host = Running::start();
    let b = host.backend();
    b.launch(&cat("hs-keys", "kimi")).unwrap();
    let err = b.send_keys("hs-keys", &["--help".to_string()]).unwrap_err();
    assert!(matches!(err, AgentHostError::Api { ref code, .. } if code == "invalid_keys"));
    b.send_keys("hs-keys", &["ctrl+c".to_string()]).unwrap();
}

#[test]
fn a_known_agent_settles_and_a_silent_submit_retries_enter() {
    let host = Running::start();
    let b = host.backend();
    let launched = b.launch(&cat("hs-claude", "claude")).unwrap();
    assert!(
        launched.ready,
        "a known agent with no matching rule is idle"
    );

    match b.prompt("hs-claude", "ping", Some(WAIT)).unwrap() {
        PromptOutcome::Settled(info) => assert_eq!(info.status, AgentStatus::Idle),
        other => panic!("expected Settled, got {other:?}"),
    }
    // `cat` never shows working or blocked, so submit sees no reaction.
    assert!(matches!(
        b.submit("hs-claude", "again").unwrap(),
        PromptOutcome::Resubmitted
    ));
}

#[test]
fn an_agent_that_answers_without_a_working_state_gets_no_second_enter() {
    let host = Running::start();
    let b = host.backend();
    let mut req = cat("hs-answers", "claude");
    // Answers a second after each line, like an agent HQ has no state rules for.
    req.command = Some(
        r#"f() { echo started; while IFS= read -r l; do sleep 1; echo "got:$l"; done; }; f"#.into(),
    );
    b.launch(&req).unwrap();
    read_until(&b, "hs-answers", "started");

    let outcome = b.submit("hs-answers", "hello").unwrap();
    assert!(
        matches!(outcome, PromptOutcome::Stalled(_)),
        "expected Stalled, got {outcome:?}"
    );
    std::thread::sleep(Duration::from_secs(2));
    let screen = b.read("hs-answers", 50).unwrap();
    assert_eq!(
        screen.matches("got:").count(),
        1,
        "a second Enter would have sent an empty line: {screen}"
    );
}

#[test]
fn a_message_to_an_agent_that_starts_at_once_is_not_waited_on_for_quiet() {
    let host = Running::start();
    let b = host.backend();
    let mut req = cat("hs-busy", "claude");
    // Works with a spinner that never holds still, as the real one does.
    req.command = Some(
        r#"f() { echo started; read -r l; while :; do printf '\033[2J\033[H\342\234\273 Thinking\342\200\246 (1s \302\267 esc to interrupt)\n'; sleep 0.1; done; }; f"#.into(),
    );
    b.launch(&req).unwrap();
    let began = Instant::now();
    let outcome = b.submit("hs-busy", "hello").unwrap();
    assert!(matches!(outcome, PromptOutcome::Submitted), "{outcome:?}");
    // Two seconds for a quiet screen that never comes, plus the steady-state wait, was 2.7 s.
    assert!(
        began.elapsed() < Duration::from_millis(2_400),
        "{:?}",
        began.elapsed()
    );
}

#[test]
fn waiting_for_a_state_that_never_comes_times_out() {
    let host = Running::start();
    let b = host.backend();
    b.launch(&cat("hs-wait", "claude")).unwrap();
    let err = b
        .wait(
            "hs-wait",
            &[AgentStatus::Blocked],
            Duration::from_millis(900),
        )
        .unwrap_err();
    assert!(matches!(err, AgentHostError::Api { ref code, .. } if code == "timeout"));
}

#[test]
fn a_claude_launch_gets_private_hook_settings_and_other_kinds_do_not() {
    use std::os::unix::fs::PermissionsExt;
    let host = Running::start();
    let b = host.backend();
    b.launch(&cat("hs-hooked", "claude")).unwrap();
    b.launch(&cat("hs-plain", "kimi")).unwrap();

    let hooks = host.dir.path().join("run/hooks");
    let file = hooks.join("hs-hooked.json");
    let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("host report") && text.contains("UserPromptSubmit"),
        "{text}"
    );
    assert!(!hooks.join("hs-plain.json").exists());
}

#[test]
fn launch_is_not_ready_before_the_agent_has_drawn_its_screen() {
    let host = Running::start();
    let b = host.backend();
    let mut req = cat("hs-slow", "claude");
    // Draws nothing for a while, as a CLI does while it starts up.
    req.command = Some("f() { sleep 2; echo drawn-screen; cat; }; f".into());
    let began = Instant::now();
    let launched = b.launch(&req).unwrap();
    let text = b.read("hs-slow", 20).unwrap();
    assert!(launched.ready);
    assert!(
        began.elapsed() >= Duration::from_millis(1900) && text.contains("drawn-screen"),
        "returned after {:?} with screen {text:?}",
        began.elapsed()
    );
}

#[test]
fn an_agent_that_settles_after_a_startup_spinner_is_ready() {
    // Codex shows a working spinner while it loads, then sits at its prompt: idle with a
    // finished turn (done), which is ready for the first prompt, not a dialog.
    let host = Running::start();
    let b = host.backend();
    let mut req = cat("hs-codex", "codex");
    req.command = Some(
        "f() { printf '\\033]0;\u{280b} loading\\007'; echo loading; sleep 2; printf '\\033]0;codex\\007'; echo ready; cat; }; f"
            .into(),
    );
    let launched = b.launch(&req).unwrap();
    assert!(launched.ready, "{:?}", launched.agent);
}

#[test]
fn a_kind_without_rules_is_also_not_ready_before_its_screen_is_drawn() {
    let host = Running::start();
    let b = host.backend();
    let mut req = cat("hs-slow-plain", "kimi");
    req.command = Some("f() { sleep 2; echo drawn-screen; cat; }; f".into());
    let began = Instant::now();
    let launched = b.launch(&req).unwrap();
    assert!(launched.ready);
    assert!(
        began.elapsed() >= Duration::from_millis(1900),
        "returned after {:?}, before the screen was drawn",
        began.elapsed()
    );
}

#[test]
fn a_finished_turn_reads_as_done_with_a_rising_counter_and_an_event() {
    use hq_host::Client;
    let host = Running::start();
    let b = host.backend();
    b.launch(&cat("hs-turn", "claude")).unwrap();
    let mut op = Client::connect(&host.dir.path().join("run")).unwrap();
    let report = |op: &mut Client, event: &str| {
        op.call(
            "agent.report",
            serde_json::json!({ "name": "hs-turn", "event": event }),
        )
        .unwrap();
    };

    let cursor = b.poll_events(None, Duration::ZERO).unwrap().last_seq;
    report(&mut op, "UserPromptSubmit");
    let working = b.agent("hs-turn").unwrap().unwrap();
    assert_eq!(working.status, AgentStatus::Working);

    report(&mut op, "Stop");
    let done = b.agent("hs-turn").unwrap().unwrap();
    assert_eq!(done.status, AgentStatus::Done);
    assert!(
        done.state_change_seq > working.state_change_seq,
        "the supervisor alerts once per counter value"
    );

    let heard = b.poll_events(Some(cursor), Duration::from_secs(2)).unwrap();
    assert!(
        heard.events.iter().any(|e| e.name == "hs-turn"
            && e.kind == "state"
            && e.state.as_deref() == Some("idle")),
        "{heard:?}"
    );
    assert!(!heard.lost);
}

#[test]
fn a_wrapper_command_receives_the_hook_flag_not_just_the_shell() {
    let host = Running::start();
    let b = host.backend();
    let mut req = cat("hs-wrap", "claude");
    req.command = Some("f() { echo \"flags: $*\"; cat; }; f".into());
    b.launch(&req).unwrap();
    let text = read_until(&b, "hs-wrap", "flags:");
    assert!(
        text.contains("--settings") && text.contains("hs-wrap.json"),
        "the wrapper's own arguments were: {text}"
    );
}

#[test]
fn a_launch_with_hq_access_gets_a_private_mcp_config_and_flag() {
    use hq_tools::agent_host::McpAccess;
    use std::os::unix::fs::PermissionsExt;
    let host = Running::start();
    let b = host.backend();
    let mut req = cat("hs-mcp", "claude");
    req.command = Some("f() { echo \"flags: $*\"; cat; }; f".into());
    req.mcp = Some(McpAccess {
        url: "https://hq.example/mcp".into(),
        token: "hqs_secret123".into(),
    });
    assert!(
        !format!("{req:?}").contains("hqs_secret123"),
        "the token must not reach logs"
    );
    b.launch(&req).unwrap();

    let text = read_until(&b, "hs-mcp", "flags:");
    assert!(
        text.contains("--mcp-config") && text.contains("--settings"),
        "{text}"
    );
    assert!(
        !text.contains("hqs_secret123"),
        "the token is in the file, not the command line"
    );
    let file = host.dir.path().join("run/mcp/hs-mcp.json");
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let cfg = std::fs::read_to_string(&file).unwrap();
    assert!(
        cfg.contains("Bearer hqs_secret123") && cfg.contains("https://hq.example/mcp"),
        "{cfg}"
    );

    // Another kind never gets one.
    let mut other = cat("hs-nomcp", "kimi");
    other.mcp = req.mcp.clone();
    b.launch(&other).unwrap();
    assert!(!host.dir.path().join("run/mcp/hs-nomcp.json").exists());
}

#[test]
fn a_strict_launch_is_marked_isolated_before_it_starts_and_an_open_one_is_not() {
    let strict = serde_json::json!({ "mode": "process", "profile": "strict", "allow": [] });
    let open = serde_json::json!({ "mode": "process", "profile": "open", "allow": [] });
    for (plan, name, marked) in [(strict, "hs-strict", true), (open, "hs-open", false)] {
        let host = Running::start();
        let b = host.backend().with_sandbox(plan);
        // The sandbox program may be missing here, so the start itself may fail; the host is
        // asked for the flags first either way, and that is what is being looked at.
        let _ = b.launch(&cat(name, "claude"));
        let mark = host.dir.path().join(format!("run/mcp/{name}.isolate"));
        assert_eq!(mark.exists(), marked, "{name}");
    }
}

/// A launch of `kind` with HQ access, run through a wrapper that prints its own flags and the
/// variables the session connection travels in.
fn launched_with_access(host: &Running, name: &str, kind: &str) -> String {
    use hq_tools::agent_host::McpAccess;
    let b = host.backend();
    let mut req = cat(name, kind);
    req.command = Some(
        "f() { echo \"flags: $*\"; echo \"token=[$HQ_SESSION_TOKEN]\"; echo \"cfg=[$OPENCODE_CONFIG_CONTENT]\"; cat; }; f"
            .into(),
    );
    req.mcp = Some(McpAccess {
        url: "https://hq.example/mcp".into(),
        token: "hqs_secret123".into(),
    });
    b.launch(&req).unwrap();
    read_until(&b, name, "cfg=[")
}

#[test]
fn copilot_gets_its_connection_as_a_private_file_it_is_pointed_at() {
    let host = Running::start();
    let text = launched_with_access(&host, "hs-cop", "copilot");
    let file = host.dir.path().join("run/mcp/hs-cop.json");
    assert!(
        text.contains("--additional-mcp-config") && text.contains(&format!("@{}", file.display())),
        "{text}"
    );
    assert!(
        !text.contains("--settings"),
        "only Claude Code has hooks: {text}"
    );
    assert!(
        !text.contains("hqs_secret123"),
        "the secret is in the file only: {text}"
    );
    let cfg = std::fs::read_to_string(&file).unwrap();
    assert!(
        cfg.contains("Bearer hqs_secret123") && cfg.contains("\"tools\""),
        "{cfg}"
    );
}

#[test]
fn codex_gets_flags_naming_a_variable_and_the_secret_in_that_variable() {
    let host = Running::start();
    let text = launched_with_access(&host, "hs-cdx", "codex");
    assert!(
        text.contains("mcp_servers.hq-session.url=\"https://hq.example/mcp\"")
            && text.contains("mcp_servers.hq-session.bearer_token_env_var=\"HQ_SESSION_TOKEN\""),
        "{text}"
    );
    assert!(text.contains("token=[hqs_secret123]"), "{text}");
    let flags_line = text.lines().find(|l| l.starts_with("flags:")).unwrap();
    assert!(
        !flags_line.contains("hqs_secret123"),
        "the secret is never on the command line: {flags_line}"
    );
}

#[test]
fn opencode_gets_an_inline_config_and_the_secret_in_the_environment() {
    let host = Running::start();
    let text = launched_with_access(&host, "hs-opc", "opencode");
    assert!(text.contains("token=[hqs_secret123]"), "{text}");
    assert!(
        text.contains("\"type\":\"remote\"") && text.contains("{env:HQ_SESSION_TOKEN}"),
        "{text}"
    );
    let flags_line = text.lines().find(|l| l.starts_with("flags:")).unwrap();
    assert_eq!(
        flags_line.trim(),
        "flags:",
        "opencode takes no flags: {flags_line}"
    );
}

#[test]
fn the_kinds_with_no_per_run_mechanism_are_given_nothing() {
    let host = Running::start();
    for (name, kind) in [("hs-cur", "cursor"), ("hs-agy", "agy"), ("hs-pi", "pi")] {
        let text = launched_with_access(&host, name, kind);
        assert!(
            text.contains("token=[]") && text.contains("cfg=[]"),
            "{kind}: {text}"
        );
        assert!(
            !host
                .dir
                .path()
                .join(format!("run/mcp/{name}.json"))
                .exists(),
            "{kind}"
        );
    }
}
