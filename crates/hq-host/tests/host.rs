//! Runs real processes through the host. They use only `sh` and `cat`.
#![cfg(unix)]

use hq_host::{AgentState, Host, HostError, PaneStatus, ReadSource, SpawnSpec};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);

fn sh(name: &str, script: &str) -> SpawnSpec {
    SpawnSpec::new(
        name,
        vec!["sh".into(), "-c".into(), script.into()],
        std::env::temp_dir(),
    )
}

fn wait_until_read(host: &Host, name: &str, source: ReadSource, want: &str) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        let text = host.read(name, source, 0).unwrap();
        if text.contains(want) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "never saw {want:?}; screen was:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn output_shows_up_on_screen() {
    let host = Host::new();
    host.spawn(sh("hello", "printf 'hello world\\n'; sleep 30"))
        .unwrap();
    wait_until_read(&host, "hello", ReadSource::Visible, "hello world");
    host.kill("hello").unwrap();
}

#[test]
fn a_styled_read_carries_the_colors_the_program_printed() {
    let host = Host::new();
    host.spawn(sh(
        "colors",
        "printf '\\033[31mred words\\033[0m plain\\n'; sleep 30",
    ))
    .unwrap();
    let styled = wait_until_read(&host, "colors", ReadSource::Styled, "red words");
    assert!(styled.contains("\x1b["), "{styled:?}");
    let plain = host.read("colors", ReadSource::Visible, 0).unwrap();
    assert!(
        plain.contains("red words plain") && !plain.contains('\x1b'),
        "{plain:?}"
    );
    host.kill("colors").unwrap();
}

#[test]
fn exit_code_is_reported() {
    let host = Host::new();
    host.spawn(sh("quits", "exit 3")).unwrap();
    assert_eq!(host.wait_exit("quits", WAIT).unwrap(), 3);
    assert_eq!(
        host.info("quits").unwrap().status,
        PaneStatus::Exited { code: 3 }
    );
    assert!(matches!(
        host.send_text("quits", "x"),
        Err(HostError::Exited(_))
    ));
}

#[test]
fn typed_input_reaches_the_process() {
    let host = Host::new();
    host.spawn(SpawnSpec::new(
        "echo",
        vec!["cat".into()],
        std::env::temp_dir(),
    ))
    .unwrap();
    host.send_text("echo", "ping\r").unwrap();
    wait_until_read(&host, "echo", ReadSource::Visible, "ping");
    host.send_keys("echo", &["ctrl+d".to_string()]).unwrap();
    assert_eq!(host.wait_exit("echo", WAIT).unwrap(), 0);
}

#[test]
fn prompt_pastes_then_presses_enter() {
    let host = Host::new();
    host.spawn(sh(
        "reader",
        "read line; printf 'got:%s\\n' \"$line\"; sleep 30",
    ))
    .unwrap();
    host.prompt("reader", "do the thing").unwrap();
    wait_until_read(&host, "reader", ReadSource::Visible, "got:do the thing");
    host.kill("reader").unwrap();
}

#[test]
fn invalid_keys_send_nothing() {
    let host = Host::new();
    // Raw mode and no echo: the process sees exactly the bytes that were sent.
    host.spawn(sh(
        "k",
        "stty raw -echo; dd bs=1 count=3 2>/dev/null | od -An -tx1; sleep 30",
    ))
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let err = host
        .send_keys("k", &["enter".to_string(), "--help".to_string()])
        .unwrap_err();
    assert_eq!(err.code(), "invalid_keys");
    host.send_text("k", "abc").unwrap();
    let screen = wait_until_read(&host, "k", ReadSource::Visible, "63");
    let bytes: Vec<&str> = screen.split_whitespace().collect();
    assert_eq!(
        bytes,
        ["61", "62", "63"],
        "unexpected bytes reached the process"
    );
    host.kill("k").unwrap();
}

#[test]
fn resize_reaches_the_process_and_the_screen() {
    let host = Host::new();
    host.spawn(sh("size", "while true; do stty size; sleep 0.2; done"))
        .unwrap();
    wait_until_read(&host, "size", ReadSource::Visible, "40 120");
    host.resize("size", 30, 90).unwrap();
    wait_until_read(&host, "size", ReadSource::Visible, "30 90");
    let info = host.info("size").unwrap();
    assert_eq!((info.rows, info.cols), (30, 90));
    host.kill("size").unwrap();
}

#[test]
fn long_lines_wrap_on_screen_and_rejoin_when_unwrapped() {
    let host = Host::new();
    let mut spec = sh("wrap", "printf '%0200d\\n' 0; sleep 30");
    spec.cols = 80;
    host.spawn(spec).unwrap();
    wait_until_read(&host, "wrap", ReadSource::Recent, "0000");
    host.wait_quiet("wrap", Duration::from_millis(300), WAIT)
        .unwrap();
    let displayed = host.read("wrap", ReadSource::Recent, 0).unwrap();
    assert_eq!(
        displayed.lines().filter(|l| l.starts_with('0')).count(),
        3,
        "{displayed}"
    );
    let unwrapped = host.read("wrap", ReadSource::RecentUnwrapped, 0).unwrap();
    let line = unwrapped.lines().find(|l| l.starts_with('0')).unwrap();
    assert_eq!(line.len(), 200);
    host.kill("wrap").unwrap();
}

#[test]
fn scrollback_keeps_what_scrolled_off() {
    let host = Host::new();
    let mut spec = sh(
        "many",
        "i=1; while [ $i -le 120 ]; do echo row$i; i=$((i+1)); done; sleep 30",
    );
    spec.rows = 24;
    host.spawn(spec).unwrap();
    wait_until_read(&host, "many", ReadSource::Recent, "row120");
    let all = host.read("many", ReadSource::Recent, 0).unwrap();
    assert!(all.lines().any(|l| l == "row1") && all.lines().any(|l| l == "row120"));
    assert_eq!(
        host.read("many", ReadSource::Recent, 5)
            .unwrap()
            .lines()
            .count(),
        5
    );
    assert!(
        host.read("many", ReadSource::Visible, 0)
            .unwrap()
            .lines()
            .count()
            <= 24
    );
    host.kill("many").unwrap();
}

#[test]
fn the_pane_gets_a_clean_environment() {
    // Cargo sets this for the test process, so the parent really has it.
    assert!(std::env::var("CARGO_MANIFEST_DIR").is_ok());
    let host = Host::new();
    let mut spec = sh(
        "env",
        "printf 'sid=%s term=%s leaked=%s\\n' \"$HQ_SESSION_ID\" \"$TERM\" \"${CARGO_MANIFEST_DIR:-none}\"",
    );
    spec.env.push(("HQ_SESSION_ID".into(), "hs-test-1".into()));
    host.spawn(spec).unwrap();
    let screen = wait_until_read(&host, "env", ReadSource::Visible, "sid=");
    assert!(
        screen.contains("sid=hs-test-1 term=xterm-256color leaked=none"),
        "{screen}"
    );
}

#[test]
fn names_are_checked_and_unique() {
    let host = Host::new();
    assert_eq!(
        host.spawn(sh("Bad Name", "true")).unwrap_err().code(),
        "invalid_name"
    );
    host.spawn(sh("dup", "sleep 30")).unwrap();
    assert_eq!(
        host.spawn(sh("dup", "true")).unwrap_err().code(),
        "name_taken"
    );
    assert_eq!(host.info("nobody").unwrap_err().code(), "agent_not_found");
    host.remove("dup").unwrap();
    assert!(host.list().is_empty());
}

#[test]
fn a_missing_program_is_a_spawn_error() {
    let host = Host::new();
    let spec = SpawnSpec::new(
        "gone",
        vec!["/no/such/program-hq".into()],
        std::env::temp_dir(),
    );
    assert_eq!(host.spawn(spec).unwrap_err().code(), "spawn_failed");
}

#[test]
fn wait_quiet_returns_once_output_stops() {
    let host = Host::new();
    host.spawn(sh("burst", "echo a; echo b; sleep 30")).unwrap();
    host.wait_quiet("burst", Duration::from_millis(400), WAIT)
        .unwrap();
    assert!(host.info("burst").unwrap().quiet_for >= Duration::from_millis(400));
    host.kill("burst").unwrap();
}

#[test]
fn dropping_the_host_kills_its_processes() {
    let pid = {
        let host = Host::new();
        host.spawn(sh("orphan", "sleep 300"))
            .unwrap()
            .pid
            .expect("pid")
    };
    let deadline = Instant::now() + WAIT;
    loop {
        let alive = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .unwrap()
            .success();
        if !alive {
            break;
        }
        assert!(Instant::now() < deadline, "process {pid} survived the host");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn pid_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .unwrap()
        .success()
}

fn wait_dead(pid: u32) {
    let deadline = Instant::now() + WAIT;
    while pid_alive(pid) {
        assert!(Instant::now() < deadline, "process {pid} is still running");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn zero_and_absurd_sizes_are_refused() {
    let host = Host::new();
    for (rows, cols) in [(0, 80), (24, 0), (5000, 80), (24, 5000)] {
        let mut spec = sh("sized", "sleep 30");
        spec.rows = rows;
        spec.cols = cols;
        assert_eq!(
            host.spawn(spec).unwrap_err().code(),
            "invalid_size",
            "{rows}x{cols}"
        );
    }
    let mut spec = sh("sized", "sleep 30");
    spec.scrollback_rows = usize::MAX;
    host.spawn(spec).unwrap();
    assert_eq!(
        host.resize("sized", 0, 0).unwrap_err().code(),
        "invalid_size"
    );
    host.kill("sized").unwrap();
}

#[test]
fn a_working_directory_that_is_not_a_directory_is_an_error() {
    let host = Host::new();
    for cwd in ["/no/such/dir-hq-host", "relative/dir"] {
        let spec = SpawnSpec::new("cwd", vec!["true".into()], cwd);
        assert_eq!(
            host.spawn(spec).unwrap_err().code(),
            "spawn_failed",
            "{cwd}"
        );
    }
}

#[test]
fn kill_takes_down_a_child_that_ignores_hangup_and_its_children() {
    let host = Host::new();
    let info = host
        .spawn(sh(
            "stubborn",
            "trap '' HUP; sleep 300 & echo child=$!; wait",
        ))
        .unwrap();
    let shell = info.pid.expect("pid");
    let screen = wait_until_read(&host, "stubborn", ReadSource::Visible, "child=");
    let child: u32 = screen
        .split("child=")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    host.kill("stubborn").unwrap();
    wait_dead(shell);
    wait_dead(child);
}

#[test]
fn remove_kills_and_frees_the_name_even_while_someone_waits() {
    let host = std::sync::Arc::new(Host::new());
    let info = host.spawn(sh("busy", "sleep 300")).unwrap();
    let pid = info.pid.expect("pid");
    let waiter = {
        let host = host.clone();
        std::thread::spawn(move || host.wait_exit("busy", Duration::from_secs(60)))
    };
    std::thread::sleep(Duration::from_millis(200));
    host.remove("busy").unwrap();
    wait_dead(pid);
    assert!(
        waiter.join().unwrap().is_ok(),
        "the waiter should be released by the exit"
    );
    host.spawn(sh("busy", "true")).unwrap();
}

#[test]
fn a_second_kill_after_exit_signals_nothing() {
    let host = Host::new();
    host.spawn(sh("done", "exit 0")).unwrap();
    host.wait_exit("done", WAIT).unwrap();
    host.kill("done").unwrap();
    host.kill("done").unwrap();
}

#[test]
fn output_is_complete_the_moment_exit_is_reported() {
    let host = Host::new();
    for i in 0..15 {
        let name = format!("race{i}");
        host.spawn(sh(
            &name,
            "i=0; while [ $i -lt 300 ]; do echo line$i; i=$((i+1)); done; echo END-MARKER; exit 3",
        ))
        .unwrap();
        assert_eq!(host.wait_exit(&name, WAIT).unwrap(), 3);
        let text = host.read(&name, ReadSource::Recent, 0).unwrap();
        assert!(
            text.contains("END-MARKER"),
            "iteration {i} lost the tail:\n{}",
            &text[text.len().saturating_sub(200)..]
        );
    }
}

fn agent(name: &str, kind: &str, script: &str) -> SpawnSpec {
    let mut spec = sh(name, script);
    spec.agent = Some(kind.to_string());
    spec
}

#[test]
fn state_comes_from_the_screen_and_title_of_a_known_agent() {
    let host = Host::new();
    // Claude Code shows a spinner glyph in its terminal title while it works.
    host.spawn(agent(
        "busy",
        "claude",
        "printf '\\033]0;\\342\\227\\221 thinking\\007'; sleep 30",
    ))
    .unwrap();
    let info = host
        .wait_state(
            "busy",
            &[AgentState::Working],
            Duration::from_millis(200),
            WAIT,
        )
        .unwrap();
    assert_eq!(info.state, Some(AgentState::Working));
    assert_eq!(info.rule.as_deref(), Some("osc_title_working"));
    assert_eq!(info.agent.as_deref(), Some("claude"));
    assert!(info.title.contains("thinking"));
    host.kill("busy").unwrap();
}

#[test]
fn a_calm_screen_of_a_known_agent_is_idle_and_waiting_for_another_state_times_out() {
    let host = Host::new();
    host.spawn(agent("calm", "claude", "echo hello; sleep 30"))
        .unwrap();
    let info = host
        .wait_state(
            "calm",
            &[AgentState::Idle],
            Duration::from_millis(200),
            WAIT,
        )
        .unwrap();
    assert_eq!(info.state, Some(AgentState::Idle));
    let err = host
        .wait_state(
            "calm",
            &[AgentState::Blocked],
            Duration::ZERO,
            Duration::from_millis(400),
        )
        .unwrap_err();
    assert_eq!(err.code(), "timeout");
    host.kill("calm").unwrap();
}

#[test]
fn a_blocked_dialog_is_seen_as_blocked() {
    let host = Host::new();
    let dialog = "printf '\\n  Hooks need review\\n\\n  1. Review hooks\\n\\n  Press enter to confirm or esc to go back\\n'; sleep 30";
    host.spawn(agent("dialog", "codex", dialog)).unwrap();
    let info = host
        .wait_state(
            "dialog",
            &[AgentState::Blocked],
            Duration::from_millis(200),
            WAIT,
        )
        .unwrap();
    assert_eq!(info.rule.as_deref(), Some("hooks_review_dialog"));
    host.kill("dialog").unwrap();
}

#[test]
fn text_is_refused_at_a_dialog_and_keys_are_not() {
    let host = Host::new();
    let dialog = "printf '\\n  Hooks need review\\n\\n  1. Review hooks\\n\\n  Press enter to confirm or esc to go back\\n'; sleep 30";
    host.spawn(agent("asking", "codex", dialog)).unwrap();
    host.wait_state(
        "asking",
        &[AgentState::Blocked],
        Duration::from_millis(200),
        WAIT,
    )
    .unwrap();
    let err = host.prompt("asking", "carry on").unwrap_err();
    assert_eq!(err.code(), "agent_blocked");
    host.send_keys("asking", &["esc".to_string()]).unwrap();
    host.kill("asking").unwrap();

    // An agent with no rules has no state to read, so its text goes through as before.
    host.spawn(agent("plain-text", "no-such-agent", "sleep 30"))
        .unwrap();
    host.prompt("plain-text", "hello").unwrap();
    host.kill("plain-text").unwrap();
}

#[test]
fn an_agent_kind_without_rules_has_no_state() {
    let host = Host::new();
    host.spawn(agent("plain", "no-such-agent", "sleep 30"))
        .unwrap();
    assert!(host.info("plain").unwrap().state.is_none());
    host.spawn(sh("noagent", "sleep 30")).unwrap();
    assert!(host.info("noagent").unwrap().state.is_none());
    assert_eq!(
        host.wait_state(
            "plain",
            &[AgentState::Idle],
            Duration::ZERO,
            Duration::from_millis(300)
        )
        .unwrap_err()
        .code(),
        "timeout"
    );
    host.kill("plain").unwrap();
    host.kill("noagent").unwrap();
}

#[test]
fn a_flicker_shorter_than_the_stability_window_is_not_a_change() {
    let host = Host::new();
    // Working for about 300 ms, then calm for good.
    let script =
        "printf '\\033]0;\\342\\227\\221 x\\007'; sleep 0.3; printf '\\033]0;done\\007'; sleep 30";
    host.spawn(agent("flick", "claude", script)).unwrap();
    let err = host
        .wait_state(
            "flick",
            &[AgentState::Working],
            Duration::from_secs(2),
            Duration::from_secs(3),
        )
        .unwrap_err();
    assert_eq!(
        err.code(),
        "timeout",
        "a 300 ms spinner must not count as a 2 s state"
    );
    host.kill("flick").unwrap();
}

#[test]
fn event_numbers_keep_rising_across_a_host_restart() {
    let sh = |s: &str| vec!["sh".to_string(), "-c".to_string(), s.to_string()];
    let first = Host::new();
    first
        .spawn(SpawnSpec::new("a", sh("sleep 30"), std::env::temp_dir()))
        .unwrap();
    let before = first.events().last_seq();
    drop(first);
    std::thread::sleep(std::time::Duration::from_millis(20));

    let second = Host::new();
    second
        .spawn(SpawnSpec::new("a", sh("sleep 30"), std::env::temp_dir()))
        .unwrap();
    assert!(
        second.events().last_seq() > before,
        "a restarted host's numbers must not fall below ones clients already saw"
    );
}

fn argv_sh(script: &str) -> Vec<String> {
    vec!["sh".into(), "-c".into(), script.into()]
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !ok() {
        assert!(std::time::Instant::now() < deadline, "never: {what}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
fn pasted_text_cannot_end_the_bracketed_paste_early() {
    let host = Host::new();
    // The program turns bracketed paste on, then echoes what it receives with
    // control characters made visible.
    host.spawn(SpawnSpec::new(
        "paste",
        argv_sh("printf '\\033[?2004h'; cat -v"),
        std::env::temp_dir(),
    ))
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(600));
    host.paste("paste", "a\x1b[201~b\x1b[200~c").unwrap();
    wait_until("the paste to echo", || {
        host.read("paste", ReadSource::RecentUnwrapped, 0)
            .unwrap_or_default()
            .contains("c^[[201~")
    });
    let screen = host.read("paste", ReadSource::RecentUnwrapped, 0).unwrap();
    assert_eq!(
        screen.matches("^[[201~").count(),
        1,
        "only the real end marker: {screen}"
    );
    assert_eq!(
        screen.matches("^[[200~").count(),
        1,
        "only the real start marker: {screen}"
    );
}

#[test]
fn a_huge_title_does_not_reach_the_agent_info() {
    let host = Host::new();
    host.spawn(SpawnSpec::new(
        "title",
        argv_sh("head -c 200000 /dev/zero | tr '\\0' x | (printf '\\033]0;'; cat; printf '\\007'); sleep 30"),
        std::env::temp_dir(),
    ))
    .unwrap();
    wait_until("a title", || !host.info("title").unwrap().title.is_empty());
    assert!(host.info("title").unwrap().title.len() <= 256);
}

#[test]
fn a_reported_conversation_id_must_be_a_plain_token() {
    let host = Host::new();
    let mut spec = SpawnSpec::new("rep", argv_sh("sleep 30"), std::env::temp_dir());
    spec.agent = Some("claude".into());
    host.spawn(spec).unwrap();
    for bad in [
        "--settings=/x.json",
        "a b",
        "a;b",
        "",
        &"x".repeat(129),
        "-flag",
    ] {
        host.report("rep", "SessionStart", None, Some(bad.to_string()))
            .unwrap();
        assert_eq!(host.info("rep").unwrap().agent_session_id, None, "{bad:?}");
    }
    host.report(
        "rep",
        "SessionStart",
        None,
        Some("5f34dd2c-7e78-434d.v2_x".into()),
    )
    .unwrap();
    assert_eq!(
        host.info("rep").unwrap().agent_session_id.as_deref(),
        Some("5f34dd2c-7e78-434d.v2_x")
    );
}

#[test]
fn an_oversized_command_line_is_refused() {
    let host = Host::new();
    let big = "x".repeat(70 * 1024);
    let err = host
        .spawn(SpawnSpec::new(
            "big",
            vec!["sh".into(), "-c".into(), big],
            std::env::temp_dir(),
        ))
        .unwrap_err();
    assert_eq!(err.code(), "too_large");
    let mut spec = SpawnSpec::new("bigr", argv_sh("sleep 1"), std::env::temp_dir());
    spec.resume_argv = Some(vec!["x".repeat(70 * 1024)]);
    assert_eq!(host.spawn(spec).unwrap_err().code(), "too_large");
}

#[test]
fn a_pane_that_stops_reading_times_out_instead_of_blocking_the_host() {
    let host = Host::new();
    // In raw mode with nothing reading, the pty buffer fills and a write blocks.
    host.spawn(SpawnSpec::new(
        "stuck",
        argv_sh("stty raw -echo; sleep 60"),
        std::env::temp_dir(),
    ))
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let began = std::time::Instant::now();
    let err = host
        .send_text("stuck", &"y".repeat(2 * 1024 * 1024))
        .unwrap_err();
    assert!(
        began.elapsed() < std::time::Duration::from_secs(15),
        "{:?}",
        began.elapsed()
    );
    assert!(matches!(err.code(), "timeout" | "io"), "{err}");
    // The host still answers for other agents and for the same one.
    host.spawn(SpawnSpec::new(
        "fine",
        argv_sh("sleep 5"),
        std::env::temp_dir(),
    ))
    .unwrap();
    assert!(host.info("stuck").is_ok());
}

#[test]
fn simultaneous_writes_to_a_healthy_pane_all_get_through() {
    let host = std::sync::Arc::new(Host::new());
    host.spawn(SpawnSpec::new("busy", argv_sh("cat"), std::env::temp_dir()))
        .unwrap();
    let writers: Vec<_> = (0..8)
        .map(|i| {
            let host = host.clone();
            std::thread::spawn(move || host.send_text("busy", &format!("line-{i}\n")))
        })
        .collect();
    for w in writers {
        w.join()
            .unwrap()
            .expect("a healthy pane must not refuse a concurrent write");
    }
    wait_until("all lines echoed", || {
        let screen = host
            .read("busy", ReadSource::RecentUnwrapped, 0)
            .unwrap_or_default();
        (0..8).all(|i| screen.contains(&format!("line-{i}")))
    });
}

#[test]
fn the_host_refuses_more_agents_than_its_limit() {
    let host = Host::new().with_max_agents(2);
    for name in ["one", "two"] {
        host.spawn(SpawnSpec::new(
            name,
            argv_sh("sleep 30"),
            std::env::temp_dir(),
        ))
        .unwrap();
    }
    let err = host
        .spawn(SpawnSpec::new(
            "three",
            argv_sh("sleep 30"),
            std::env::temp_dir(),
        ))
        .unwrap_err();
    assert_eq!(err.code(), "too_many_agents");
    host.remove("one").unwrap();
    host.spawn(SpawnSpec::new(
        "three",
        argv_sh("sleep 30"),
        std::env::temp_dir(),
    ))
    .unwrap();
}

#[test]
fn an_agent_that_stays_idle_past_its_limit_is_stopped_and_forgotten() {
    let host = std::sync::Arc::new(Host::new());
    host.watch_states(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
        false,
    )));
    let mut idle = sh("idle", "sleep 60");
    idle.idle_ttl = Some(Duration::from_secs(1));
    host.spawn(idle).unwrap();
    let mut chatty = sh("chatty", "while true; do echo tick; sleep 0.2; done");
    chatty.idle_ttl = Some(Duration::from_secs(1));
    host.spawn(chatty).unwrap();
    host.spawn(sh("no-limit", "sleep 60")).unwrap();
    let deadline = Instant::now() + WAIT;
    while host.info("idle").is_ok() {
        assert!(
            Instant::now() < deadline,
            "the idle agent was never stopped"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(1500));
    assert!(
        host.info("chatty").is_ok(),
        "an agent that keeps printing is not idle"
    );
    assert!(
        host.info("no-limit").is_ok(),
        "an agent without a limit is never reaped"
    );
    host.kill("chatty").unwrap();
    host.kill("no-limit").unwrap();
}

#[test]
fn a_command_past_its_time_is_ended_and_its_screen_stays_readable() {
    let host = std::sync::Arc::new(Host::new());
    host.watch_states(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
        false,
    )));
    // It keeps printing, so only the time limit can end it.
    let mut short = sh("short", "while true; do echo tick; sleep 0.2; done");
    short.max_life = Some(Duration::from_secs(1));
    host.spawn(short).unwrap();
    host.spawn(sh("no-limit", "sleep 60")).unwrap();
    let deadline = Instant::now() + WAIT;
    while !matches!(
        host.info("short").unwrap().status,
        PaneStatus::Exited { .. }
    ) {
        assert!(Instant::now() < deadline, "the command was never ended");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(matches!(
        host.info("no-limit").unwrap().status,
        PaneStatus::Running
    ));
    host.kill("no-limit").unwrap();

    let mut kept = sh("kept", "sleep 60");
    kept.max_life = Some(Duration::from_secs(60));
    kept.resume_argv = Some(vec!["sh".into()]);
    assert!(
        host.spawn(kept).is_err(),
        "a resumable agent takes no limit"
    );

    // A command with a limit can be given more time, one without is never given a limit.
    let mut lease = sh("lease", "sleep 60");
    lease.max_life = Some(Duration::from_secs(60));
    host.spawn(lease).unwrap();
    host.spawn(sh("free", "sleep 60")).unwrap();
    assert!(matches!(host.keep("free", 1), Err(HostError::NoLimit(_))));
    host.keep("lease", 1).unwrap();
    let deadline = Instant::now() + WAIT;
    while !matches!(
        host.info("lease").unwrap().status,
        PaneStatus::Exited { .. }
    ) {
        assert!(Instant::now() < deadline, "the new limit was not kept");
        std::thread::sleep(Duration::from_millis(100));
    }
    host.kill("free").unwrap();
}

#[test]
fn a_host_that_requires_a_sandbox_refuses_unsandboxed_agents() {
    let host = Host::new().with_require_sandbox(true);
    let plain = host
        .spawn(sh("a", "sleep 1"))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(plain.contains("only starts sandboxed agents"), "{plain}");
    let mut none = sh("b", "sleep 1");
    none.sandbox = Some(hq_host::SandboxSpec::none());
    assert!(matches!(host.spawn(none), Err(HostError::Sandbox(_))));
    assert!(host.list().is_empty());
}

/// A Codex-style "Hooks need review" menu in plain `sh`: arrows move the
/// cursor, Enter prints what was picked, Esc alone declines.
const MENU: &str = r#"stty raw -echo min 0 time 3
sel=1
draw() {
  printf '\033[2J\033[H\r\n  Hooks need review\r\n  1 hook is new or changed.\r\n\r\n'
  for i in 1 2 3; do
    case $i in 1) l='Review hooks';; 2) l='Trust all and continue';; 3) l='Continue without trusting';; esac
    if [ "$i" = "$sel" ]; then p='›'; else p=' '; fi
    printf '%s %s. %s\r\n' "$p" "$i" "$l"
  done
  printf '\r\n  Press enter to confirm or esc to go back\r\n'
}
key() { dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \n'; }
draw
while :; do
  k=$(key)
  case "$k" in
    1b) n=$(key)
        if [ "$n" = 5b ]; then
          a=$(key)
          case "$a" in 41) [ $sel -gt 1 ] && sel=$((sel-1));; 42) [ $sel -lt 3 ] && sel=$((sel+1));; esac
          draw
        else
          printf '\033[2J\033[HDECLINED\r\n'; sleep 30
        fi;;
    0d) printf '\033[2J\033[HPICKED %s\r\n' "$sel"; sleep 30;;
  esac
done"#;

fn blocked_menu(host: &Host, name: &str) -> (hq_host::PaneInfo, u64) {
    host.spawn(agent(name, "codex", MENU)).unwrap();
    let mut info = host
        .wait_state(
            name,
            &[AgentState::Blocked],
            Duration::from_millis(200),
            WAIT,
        )
        .unwrap();
    // The dialog is numbered once the host has read it.
    wait_until("the dialog is read", || {
        info = host.info(name).unwrap();
        info.pending_seq.is_some()
    });
    let seq = info.pending_seq.unwrap();
    (info, seq)
}

#[test]
fn a_dialog_is_read_numbered_and_answered_by_option() {
    let host = Host::new();
    let (info, seq) = blocked_menu(&host, "menu");
    let dialog = info.pending.clone().expect("the dialog is read");
    assert_eq!(dialog.options.len(), 3);
    assert_eq!(dialog.selected().map(|o| o.id), Some(1));
    assert!(dialog.options[1].remember, "trust all widens permissions");
    let announced = host.events().poll(0, Duration::ZERO);
    assert!(
        announced
            .events
            .iter()
            .any(|e| e.name == "menu" && e.pending_seq == Some(seq)),
        "the event that showed the dialog carries its number"
    );

    let stale = host.answer("menu", seq + 1, Some(2)).unwrap_err();
    assert_eq!(stale.code(), "stale_dialog");
    assert_eq!(
        host.answer("menu", seq, Some(9)).unwrap_err().code(),
        "invalid_option"
    );

    let answered = host.answer("menu", seq, Some(2)).unwrap();
    assert!(answered.registered, "{answered:?}");
    assert_ne!(answered.info.state, Some(AgentState::Blocked));
    wait_until_read(&host, "menu", ReadSource::Visible, "PICKED 2");
    assert_eq!(
        host.answer("menu", seq, Some(1)).unwrap_err().code(),
        "no_dialog"
    );
    host.kill("menu").unwrap();
}

#[test]
fn a_dialog_is_declined_with_its_own_keys() {
    let host = Host::new();
    let (_, seq) = blocked_menu(&host, "decline");
    let answered = host.answer("decline", seq, None).unwrap();
    assert!(answered.registered);
    wait_until_read(&host, "decline", ReadSource::Visible, "DECLINED");
    host.kill("decline").unwrap();
}

#[test]
fn a_rule_file_can_answer_by_digit() {
    let mut detector = hq_host::Detector::builtin();
    detector
        .add(
            r#"
id = "digits"
min_engine_version = 4
[[rules]]
id = "ask"
state = "blocked"
priority = 10
contains = ["pick one"]
[rules.dialog]
kind = "question"
top = 'Question'
footer = 'pick one'
option = '^\s*(?P<num>\d)\)\s+(?P<label>\S.*)$'
answer = "digit"
"#,
        )
        .unwrap();
    let host = Host::with_detector(detector);
    let script = r#"stty raw -echo
printf 'Question\r\n 1) red\r\n 2) blue\r\npick one\r\n'
k=$(dd bs=1 count=1 2>/dev/null)
printf '\033[2J\033[HGOT %s\r\n' "$k"; sleep 30"#;
    host.spawn(agent("digits", "digits", script)).unwrap();
    let mut seq = None;
    wait_until("the dialog is numbered", || {
        seq = host.info("digits").unwrap().pending_seq;
        seq.is_some()
    });
    let answered = host.answer("digits", seq.unwrap(), Some(2)).unwrap();
    assert!(answered.registered);
    wait_until_read(&host, "digits", ReadSource::Visible, "GOT 2");
    host.kill("digits").unwrap();
}

#[test]
fn reading_since_a_cursor_returns_only_what_scrolled_off_after_it() {
    let host = Host::new();
    let mut spec = sh(
        "scroll",
        "for i in $(seq 1 30); do echo line$i; done; read x; for i in $(seq 31 45); do echo line$i; done; sleep 30",
    );
    spec.rows = 10;
    host.spawn(spec).unwrap();
    wait_until_read(&host, "scroll", ReadSource::Visible, "line30");
    let first = host.read_since("scroll", None, 100).unwrap();
    assert!(first.lines.is_empty(), "a new cursor starts at the end");
    assert!(first.screen.iter().any(|l| l == "line30"), "{first:?}");

    host.send_text("scroll", "\n").unwrap();
    wait_until_read(&host, "scroll", ReadSource::Visible, "line45");
    let next = host.read_since("scroll", Some(&first.next), 100).unwrap();
    assert!(!next.reset);
    let new: Vec<&str> = next.lines.iter().map(String::as_str).collect();
    assert!(
        new.first().is_some_and(|l| l.starts_with("line2")),
        "{new:?}"
    );
    assert!(new.contains(&"line35"), "{new:?}");
    assert!(
        !new.contains(&"line5"),
        "only rows after the cursor: {new:?}"
    );

    let again = host.read_since("scroll", Some(&next.next), 100).unwrap();
    assert!(again.lines.is_empty(), "nothing new: {again:?}");
    let capped = host.read_since("scroll", Some(&first.next), 3).unwrap();
    assert_eq!(capped.lines.len(), 3);
    assert!(capped.skipped > 0);

    let lost = host.read_since("scroll", Some("99999.00ff"), 5).unwrap();
    assert!(lost.reset && lost.lines.len() == 5, "{lost:?}");
    host.kill("scroll").unwrap();
}

/// bubblewrap's `--die-with-parent` is tied by Linux to the parent *thread*. A helper or a
/// background command started from a request's thread was killed when that request ended, and was
/// reported as failed while what it had started ran on.
#[cfg(target_os = "linux")]
#[test]
fn a_process_tied_to_its_parent_outlives_the_thread_that_started_it() {
    let host = std::sync::Arc::new(Host::new());
    let request = host.clone();
    std::thread::spawn(move || {
        let tied = ["setpriv", "--pdeathsig", "KILL", "sleep", "30"];
        request
            .spawn(SpawnSpec::new(
                "tied",
                tied.map(String::from).to_vec(),
                std::env::temp_dir(),
            ))
            .unwrap();
        // Long enough for `setpriv` to have asked for the signal before this thread ends.
        std::thread::sleep(Duration::from_millis(300));
    })
    .join()
    .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(host.info("tied").unwrap().status, PaneStatus::Running);
    host.kill("tied").unwrap();
}
