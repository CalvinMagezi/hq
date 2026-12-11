//! The terminal sessions against a real host in this process: a pane starts, shows what it
//! printed, takes typing, survives a closed view, and goes away when removed.
#![cfg(unix)]

use hq_desktop::terminals::layout::Layout;
use hq_desktop::terminals::session::{PaneEvent, Sessions, ShellSpec, Sink};
use hq_host::{Host, Server};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);

struct Running {
    dir: tempfile::TempDir,
    stop: hq_host::StopHandle,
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

    /// A host that remembers its shells in `<run>/session.json`, started again from `state` (a
    /// copy of what an earlier host saved), as after a restart of the host.
    fn start_remembering(state: Option<&std::path::Path>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        std::fs::create_dir_all(&run).unwrap();
        if let Some(state) = state {
            std::fs::copy(state, run.join("session.json")).unwrap();
        }
        let host = Host::new().with_state_dir(&run);
        host.restore();
        let server = Server::bind(&run, Arc::new(host)).unwrap();
        let stop = server.stop_handle();
        let thread = std::thread::spawn(move || server.serve());
        Self {
            dir,
            stop,
            thread: Some(thread),
        }
    }

    fn host_dir(&self) -> PathBuf {
        self.dir.path().join("run")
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

fn sessions(host: &Running) -> (Sessions, Receiver<(String, PaneEvent)>) {
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |pane, event| {
        let _ = tx.lock().unwrap().send((pane.to_string(), event));
    });
    (
        Sessions::new(host.host_dir(), ShellSpec::from_env(), sink),
        rx,
    )
}

/// Everything the pane has shown so far, until `needle` appears or the wait runs out.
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

/// Waits for the end of a view (its reader's last event), so nothing from it arrives later.
fn wait_closed(rx: &Receiver<(String, PaneEvent)>) {
    let end = Instant::now() + WAIT;
    while Instant::now() < end {
        if let Ok((_, PaneEvent::Closed { .. })) = rx.recv_timeout(Duration::from_millis(200)) {
            return;
        }
    }
    panic!("the old view did not end");
}

fn pane(script: &str) -> hq_desktop::terminals::layout::PaneSpec {
    let mut layout = Layout::default();
    layout
        .new_space(
            std::env::temp_dir(),
            None,
            Some(vec!["sh".into(), "-c".into(), script.into()]),
        )
        .unwrap()
}

#[test]
fn a_pane_prints_takes_typing_and_survives_a_closed_view() {
    let host = Running::start();
    let (sessions, rx) = sessions(&host);
    let pane = pane("echo ready-marker; cat");
    sessions.open(&pane, 24, 80).unwrap();
    assert!(shown_until(&rx, "ready-marker").contains("ready-marker"));

    sessions.input(&pane.id, b"typed-words\n").unwrap();
    assert!(shown_until(&rx, "typed-words").contains("typed-words"));

    // Closing the view leaves the shell alone; opening it again paints what it showed.
    sessions.detach(&pane.id);
    assert!(sessions.input(&pane.id, b"x").is_err());
    // The old view's reader may still be passing on output (the echo of what was typed). Its last
    // event is `Closed`; once that is seen nothing stale can arrive, so what the new view paints is
    // the first text after this point (and not a late echo that stops the wait before the screen).
    wait_closed(&rx);
    sessions.open(&pane, 24, 80).unwrap();
    let painted = shown_until(&rx, "typed-words");
    assert!(painted.contains("ready-marker"), "{painted}");
    assert!(painted.contains("typed-words"), "{painted}");

    sessions.resize(&pane.id, 30, 100).unwrap();
    sessions.remove(&pane.id).unwrap();
    assert!(sessions.status().agents.iter().all(|a| a.name != pane.id));
    // Removing what is already gone is not an error.
    sessions.remove(&pane.id).unwrap();
}

#[test]
fn a_shell_that_ended_is_reported_and_replaced_on_the_next_open() {
    let host = Running::start();
    let (sessions, rx) = sessions(&host);
    let pane = pane("echo first-run");
    sessions.open(&pane, 24, 80).unwrap();
    let end = Instant::now() + WAIT;
    let mut exited = false;
    while Instant::now() < end && !exited {
        if let Ok((_, PaneEvent::Exit { code })) = rx.recv_timeout(Duration::from_millis(200)) {
            assert_eq!(code, 0);
            exited = true;
        }
    }
    assert!(exited, "no exit event");
    while rx.try_recv().is_ok() {}
    sessions.open(&pane, 24, 80).unwrap();
    assert!(shown_until(&rx, "first-run").contains("first-run"));
}

#[test]
fn a_helper_is_watched_at_its_own_size_and_a_take_over_resizes_it() {
    let host = Running::start();
    // A helper somebody else started, as HQ does: the view only attaches.
    let mut client = hq_host::Client::connect(&host.host_dir()).unwrap();
    client
        .call(
            "agent.spawn",
            serde_json::json!({
                "name": "helper-1",
                "argv": ["sh", "-c", "echo helper-marker; exec cat"],
                "cwd": std::env::temp_dir(),
                "rows": 20,
                "cols": 70,
            }),
        )
        .unwrap();
    let (sessions, rx) = sessions(&host);

    sessions.watch("helper-1", None).unwrap();
    let mut shown = String::new();
    let mut size = None;
    let end = Instant::now() + WAIT;
    while Instant::now() < end && !shown.contains("helper-marker") {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok((_, PaneEvent::Screen { rows, cols, bytes })) => {
                size = Some((rows, cols));
                shown.push_str(&String::from_utf8_lossy(&bytes));
            }
            Ok((_, PaneEvent::Scrollback { bytes } | PaneEvent::Out { bytes })) => {
                shown.push_str(&String::from_utf8_lossy(&bytes));
            }
            _ => {}
        }
    }
    assert!(shown.contains("helper-marker"), "{shown}");
    // Watching did not change the helper's terminal.
    assert_eq!(size, Some((20, 70)));

    // A watch never starts anything: a name the host does not know is an error.
    assert!(sessions.watch("not-there", None).is_err());

    // Taking over attaches again with a size of the person's own.
    sessions.watch("helper-1", Some((30, 100))).unwrap();
    let end = Instant::now() + WAIT;
    let mut taken = None;
    while Instant::now() < end && taken.is_none() {
        if let Ok((_, PaneEvent::Screen { rows, cols, .. })) =
            rx.recv_timeout(Duration::from_millis(200))
        {
            taken = Some((rows, cols));
        }
    }
    assert_eq!(taken, Some((30, 100)));
    sessions.input("helper-1", b"typed-after\n").unwrap();
    assert!(shown_until(&rx, "typed-after").contains("typed-after"));
    sessions.detach("helper-1");
}

#[test]
fn typing_into_a_pane_that_is_not_open_is_refused() {
    let host = Running::start();
    let (sessions, _rx) = sessions(&host);
    assert!(sessions.input("nope", b"x").is_err());
    assert!(sessions.resize("nope", 24, 80).is_err());
    sessions.remove("nope").unwrap();
}

#[test]
fn a_shell_the_host_remembers_after_its_restart_is_started_again_on_open() {
    let first = Running::start_remembering(None);
    let (sessions1, rx1) = sessions(&first);
    let pane = pane("echo before-restart; exec cat");
    sessions1.open(&pane, 24, 80).unwrap();
    assert!(shown_until(&rx1, "before-restart").contains("before-restart"));
    let keep = tempfile::tempdir().unwrap();
    let saved = keep.path().join("saved.json");
    std::fs::copy(first.host_dir().join("session.json"), &saved).unwrap();
    drop(sessions1);
    drop(first);

    // The new host knows the shell by name but is waiting for its starter to bring it back, so a
    // plain start would be told the name is taken and an attach would not find it.
    let second = Running::start_remembering(Some(&saved));
    let (sessions2, rx2) = sessions(&second);
    sessions2.open(&pane, 24, 80).unwrap();
    sessions2.input(&pane.id, b"after-restart\n").unwrap();
    assert!(shown_until(&rx2, "after-restart").contains("after-restart"));
}
