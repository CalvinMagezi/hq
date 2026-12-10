//! Moving the terminal host onto a new build, in one process: the old host ends and saves what it
//! had, a new one starts in the same folder, every shell comes back, and the line that resumes an
//! agent is typed into its shell. The only thing a real move adds is the operating system ending
//! and starting a process.
#![cfg(unix)]

use hq_desktop::terminals::handover::{self, Gate, Resume};
use hq_desktop::terminals::layout::{Layout, PaneSpec};
use hq_desktop::terminals::session::{PaneEvent, Sessions, ShellSpec, Sink};
use hq_host::{Host, Server};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);

/// A host serving in this process, which can be ended the way a SIGTERM ends a real one.
struct Running {
    host: Arc<Host>,
    stop: hq_host::StopHandle,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Running {
    fn start(run: &Path) -> Self {
        std::fs::create_dir_all(run).unwrap();
        let host = Host::new().with_state_dir(run);
        host.restore();
        let host = Arc::new(host);
        let server = Server::bind(run, host.clone()).unwrap();
        let stop = server.stop_handle();
        let thread = std::thread::spawn(move || server.serve());
        Self {
            host,
            stop,
            thread: Some(thread),
        }
    }

    /// What a SIGTERM does: remember the shells, end them, stop answering.
    fn end(&mut self) {
        self.host.shutdown();
        self.stop.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.end();
    }
}

fn sessions(run: &Path) -> (Sessions, Receiver<(String, PaneEvent)>) {
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |pane, event| {
        let _ = tx.lock().unwrap().send((pane.to_string(), event));
    });
    (
        Sessions::new(run.to_path_buf(), ShellSpec::from_env(), sink),
        rx,
    )
}

fn fresh_sessions(run: &Path) -> (Sessions, Receiver<(String, PaneEvent)>) {
    sessions(run)
}

fn shown_until(rx: &Receiver<(String, PaneEvent)>, needle: &str) -> String {
    let mut text = String::new();
    let end = Instant::now() + WAIT;
    while Instant::now() < end && !text.contains(needle) {
        if let Ok((
            _,
            PaneEvent::Scrollback { bytes }
            | PaneEvent::Screen { bytes, .. }
            | PaneEvent::Out { bytes },
        )) = rx.recv_timeout(Duration::from_millis(200))
        {
            text.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    text
}

fn panes(n: usize) -> Vec<PaneSpec> {
    let mut layout = Layout::default();
    (0..n)
        .map(|i| {
            layout
                .new_space(
                    std::env::temp_dir(),
                    Some(format!("s{i}")),
                    Some(vec![
                        "sh".into(),
                        "-c".into(),
                        format!("echo here-{i}; exec cat"),
                    ]),
                )
                .unwrap()
        })
        .collect()
}

#[test]
fn every_shell_comes_back_on_the_new_host_and_the_agent_line_is_typed_into_its_pane() {
    let tmp = tempfile::tempdir().unwrap();
    let run = tmp.path().join("run");
    let desktop = tmp.path().join("desktop");
    std::fs::create_dir_all(&desktop).unwrap();

    let mut old = Running::start(&run);
    let (sessions, rx) = sessions(&run);
    let panes = panes(3);
    for p in &panes {
        sessions.open(p, 24, 80).unwrap();
    }
    assert!(shown_until(&rx, "here-2").contains("here-2"));

    // Pane 1 had an agent in it; the other two were plain shells.
    let plan = vec![Resume {
        pane: panes[1].id.clone(),
        kind: "claude".into(),
        cwd: std::env::temp_dir(),
        line: "claude-would-continue-here".into(),
    }];
    let mut new = None;
    let moved = handover::run_plan(
        &sessions,
        &desktop,
        3,
        &plan,
        || {
            old.end();
            Ok(())
        },
        || {
            new = Some(Running::start(&run));
            Ok(())
        },
    )
    .unwrap();

    assert_eq!(moved.ended, 3);
    assert_eq!(moved.restored, 3, "{moved:?}");
    assert_eq!(moved.resumed, vec![panes[1].id.clone()]);
    assert!(moved.failed.is_empty(), "{moved:?}");
    assert!(
        !handover::plan_path(&desktop).exists(),
        "a finished move leaves no plan behind"
    );
    assert_eq!(
        moved.summary(),
        vec![
            "terminal host moved to the new build, 3 terminals back".to_string(),
            "1 agent resumed where it left off".to_string()
        ]
    );

    // A view opened now attaches to the new host's shell for that pane, and the line is in it.
    let (after, rx2) = fresh_sessions(&run);
    after.open(&panes[1], 24, 80).unwrap();
    let text = shown_until(&rx2, "claude-would-continue-here");
    assert!(text.contains("claude-would-continue-here"), "{text}");
    drop(new);
}

#[test]
fn a_move_that_cannot_end_the_old_host_changes_nothing_and_leaves_no_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let run = tmp.path().join("run");
    let desktop = tmp.path().join("desktop");
    std::fs::create_dir_all(&desktop).unwrap();
    let host = Running::start(&run);
    let (sessions, _rx) = sessions(&run);
    let p = &panes(1)[0];
    sessions.open(p, 24, 80).unwrap();

    let err = handover::run_plan(
        &sessions,
        &desktop,
        1,
        &[],
        || Err("the terminal host did not end in time; nothing was lost".into()),
        || panic!("the new host must not start while the old one runs"),
    )
    .unwrap_err();
    assert!(err.contains("nothing was lost"));
    assert!(!handover::plan_path(&desktop).exists());
    // The shell is still there and still takes typing.
    sessions.input(&p.id, b"still-here\n").unwrap();
    drop(host);
}

#[test]
fn a_new_host_that_does_not_start_leaves_the_plan_for_the_next_launch_to_finish() {
    let tmp = tempfile::tempdir().unwrap();
    let run = tmp.path().join("run");
    let desktop = tmp.path().join("desktop");
    std::fs::create_dir_all(&desktop).unwrap();
    let mut old = Running::start(&run);
    let (sessions, _rx) = sessions(&run);
    let panes = panes(1);
    sessions.open(&panes[0], 24, 80).unwrap();
    let plan = vec![Resume {
        pane: panes[0].id.clone(),
        kind: "codex".into(),
        cwd: PathBuf::from("/tmp"),
        line: "codex resume --last".into(),
    }];

    let err = handover::run_plan(
        &sessions,
        &desktop,
        1,
        &plan,
        || {
            old.end();
            Ok(())
        },
        || Err("could not start the terminal host".into()),
    )
    .unwrap_err();
    assert!(err.contains("could not start"));
    assert_eq!(handover::load_plan(&desktop).unwrap(), plan);

    // The next launch: the host starts, and finishing the move brings the shell and the line back.
    let new = Running::start(&run);
    let moved = handover::finish(&sessions, &desktop, 0).unwrap();
    assert_eq!(moved.restored, 1);
    assert_eq!(moved.resumed, vec![panes[0].id.clone()]);
    assert!(handover::load_plan(&desktop).is_none());
    drop(new);
}

#[test]
fn panes_that_open_during_a_move_wait_for_it_instead_of_failing() {
    let gate: Arc<Gate> = Arc::default();
    let held = gate.begin();
    let waiter = {
        let gate = gate.clone();
        std::thread::spawn(move || {
            let t = Instant::now();
            gate.wait();
            t.elapsed()
        })
    };
    std::thread::sleep(Duration::from_millis(300));
    drop(held);
    assert!(waiter.join().unwrap() >= Duration::from_millis(250));
    // With no move running, nothing waits.
    let t = Instant::now();
    gate.wait();
    assert!(t.elapsed() < Duration::from_millis(100));
}

/// The same move with real processes: `hq host serve` is started by the app's own starter, ended
/// with SIGTERM (what an update does), started again, and the shells and the typed line come back.
/// Needs a built `hq`: `HQ_BIN=target/debug/hq cargo nextest run -p hq-desktop --run-ignored only
/// -E 'test(real_hq_host)'`.
#[test]
#[ignore = "needs a built hq binary: set HQ_BIN"]
fn real_hq_host_ended_with_sigterm_and_started_again_brings_every_shell_back() {
    use hq_desktop::terminals::own_host;
    let Some(bin) = std::env::var_os("HQ_BIN").map(PathBuf::from) else {
        panic!("set HQ_BIN to a built hq");
    };
    let bin = std::fs::canonicalize(bin).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let desktop = tmp.path().join("desktop");
    std::fs::create_dir_all(&desktop).unwrap();
    own_host::ensure(&bin, &desktop).unwrap();
    let dir = own_host::host_dir(&desktop);

    let (sessions, rx) = sessions(&dir);
    let panes = panes(2);
    for p in &panes {
        sessions.open(p, 24, 80).unwrap();
    }
    assert!(shown_until(&rx, "here-1").contains("here-1"));
    let old = sessions.host_pid().unwrap();

    let plan = vec![Resume {
        pane: panes[0].id.clone(),
        kind: "claude".into(),
        cwd: std::env::temp_dir(),
        line: "claude-would-continue-here".into(),
    }];
    let moved = handover::run_plan(
        &sessions,
        &desktop,
        2,
        &plan,
        || handover::end_host(&sessions),
        || {
            own_host::ensure(&bin, &desktop)
                .map(|_| ())
                .map_err(|e| e.to_string())
        },
    )
    .unwrap();
    assert_eq!(moved.restored, 2, "{moved:?}");
    assert_eq!(moved.resumed, vec![panes[0].id.clone()]);
    let new = sessions.host_pid().unwrap();
    assert_ne!(old, new, "a new host process answers");

    let (after, rx2) = fresh_sessions(&dir);
    after.open(&panes[0], 24, 80).unwrap();
    assert!(shown_until(&rx2, "claude-would-continue-here").contains("claude-would-continue-here"));
    // Leave nothing running.
    let _ = handover::end_host(&after);
}

/// What is looked at in a real pane: a program that calls itself `claude` (a `sleep`) started in a
/// different folder from the one the pane began in, with its permission flag, and a plain shell.
#[test]
fn a_running_agent_is_found_with_its_real_folder_and_the_line_that_continues_it() {
    let tmp = tempfile::tempdir().unwrap();
    let run = tmp.path().join("run");
    let work = tmp.path().join("it's here");
    std::fs::create_dir_all(&work).unwrap();
    let _host = Running::start(&run);
    let (sessions, rx) = sessions(&run);
    let mut layout = Layout::default();
    let started_in = std::env::temp_dir();
    let agent = layout
        .new_space(
            started_in.clone(),
            Some("a".into()),
            Some(vec![
                "bash".into(),
                "-c".into(),
                format!(
                    "cd '{}' && echo ready-a && exec -a 'claude --dangerously-skip-permissions' sleep 30",
                    work.to_str().unwrap().replace('\'', "'\\''")
                ),
            ]),
        )
        .unwrap();
    let plain = layout
        .new_space(
            started_in.clone(),
            Some("b".into()),
            Some(vec![
                "sh".into(),
                "-c".into(),
                "echo ready-b; exec cat".into(),
            ]),
        )
        .unwrap();
    sessions.open(&agent, 24, 80).unwrap();
    sessions.open(&plain, 24, 80).unwrap();
    assert!(shown_until(&rx, "ready-b").contains("ready-b"));
    std::thread::sleep(Duration::from_millis(500));

    let folders = [
        (agent.id.clone(), started_in.clone()),
        (plain.id.clone(), started_in),
    ]
    .into_iter()
    .collect();
    let (open, plan) = handover::snapshot(&sessions, &folders);
    assert_eq!(open, 2);
    assert_eq!(plan.len(), 1, "only the pane with an agent: {plan:?}");
    assert_eq!(plan[0].pane, agent.id);
    assert_eq!(plan[0].kind, "claude");
    let real = std::fs::canonicalize(&work).unwrap();
    assert_eq!(plan[0].cwd, real);
    assert_eq!(
        plan[0].line,
        format!(
            "cd '{}' && claude --dangerously-skip-permissions --continue",
            real.to_str().unwrap().replace('\'', "'\\''")
        )
    );
}
