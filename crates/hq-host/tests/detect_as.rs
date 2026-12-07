//! A shell that someone started an agent in is read with that agent's rules once told so.
#![cfg(unix)]

use hq_host::{Client, Host, Server};
use serde_json::json;
use std::sync::Arc;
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

    fn client(&self) -> Client {
        Client::connect(&self.dir.path().join("run")).unwrap()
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

fn state_of(c: &mut Client, name: &str) -> Option<String> {
    let info = c.call("agent.get", json!({ "name": name })).unwrap();
    info.get("state").and_then(|s| s.as_str()).map(String::from)
}

#[test]
fn a_shell_reads_as_an_agent_only_after_it_is_told_to() {
    let host = Running::start();
    let mut c = host.client();
    c.call(
        "agent.spawn",
        json!({
            "name": "t1",
            "argv": ["sh", "-c", "printf '\\342\\217\\265\\342\\217\\265 bypass permissions \\302\\267 esc to interrupt\\n'; sleep 30"],
            "cwd": std::env::temp_dir(),
            "rows": 24,
            "cols": 80,
        }),
    )
    .unwrap();
    // No kind was given, so the screen is not read.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(state_of(&mut c, "t1"), None);

    c.call(
        "agent.set_detect",
        json!({ "name": "t1", "agent": "claude" }),
    )
    .unwrap();
    let end = Instant::now() + WAIT;
    while state_of(&mut c, "t1").as_deref() != Some("working") {
        assert!(Instant::now() < end, "never read as working");
        std::thread::sleep(Duration::from_millis(100));
    }

    c.call("agent.set_detect", json!({ "name": "t1", "agent": null }))
        .unwrap();
    assert_eq!(state_of(&mut c, "t1"), None);
}

#[test]
fn a_kind_without_rules_and_a_missing_pane_are_refused() {
    let host = Running::start();
    let mut c = host.client();
    c.call(
        "agent.spawn",
        json!({
            "name": "t1",
            "argv": ["sh", "-c", "sleep 30"],
            "cwd": std::env::temp_dir(),
        }),
    )
    .unwrap();
    let err = c
        .call(
            "agent.set_detect",
            json!({ "name": "t1", "agent": "nonesuch" }),
        )
        .unwrap_err();
    assert!(err.to_string().contains("no state rules"), "{err}");
    let err = c
        .call(
            "agent.set_detect",
            json!({ "name": "nope", "agent": "claude" }),
        )
        .unwrap_err();
    assert_eq!(err.code(), Some("agent_not_found"));
}
