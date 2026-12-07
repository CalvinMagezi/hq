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
        if let Ok((_, event)) = rx.recv_timeout(Duration::from_millis(200)) {
            match event {
                PaneEvent::Scrollback { bytes }
                | PaneEvent::Screen { bytes, .. }
                | PaneEvent::Out { bytes } => text.push_str(&String::from_utf8_lossy(&bytes)),
                _ => {}
            }
        }
    }
    text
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
    while rx.try_recv().is_ok() {}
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
fn typing_into_a_pane_that_is_not_open_is_refused() {
    let host = Running::start();
    let (sessions, _rx) = sessions(&host);
    assert!(sessions.input("nope", b"x").is_err());
    assert!(sessions.resize("nope", 24, 80).is_err());
    sessions.remove("nope").unwrap();
}
