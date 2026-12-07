//! What a starter says about an agent (who started it, for what) is kept, listed and checked.
#![cfg(unix)]

use hq_host::{Client, Host, Server};
use serde_json::json;
use std::sync::Arc;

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

fn spawn(c: &mut Client, name: &str, meta: serde_json::Value) -> Result<serde_json::Value, String> {
    c.call(
        "agent.spawn",
        json!({ "name": name, "argv": ["sleep", "30"], "cwd": "/tmp", "meta": meta }),
    )
    .map_err(|e| e.to_string())
}

#[test]
fn what_the_starter_said_is_listed_with_the_agent() {
    let host = Running::start();
    let mut c = host.client();
    let started = spawn(
        &mut c,
        "helper-a",
        json!({ "spawned_by_kind": "chat", "spawned_by": "Main chat" }),
    )
    .unwrap();
    assert_eq!(started["meta"]["spawned_by"], "Main chat");
    spawn(&mut c, "plain", json!({})).unwrap();

    let list = c.call("agent.list", json!({})).unwrap();
    let agents = list["agents"].as_array().unwrap();
    let a = agents.iter().find(|a| a["name"] == "helper-a").unwrap();
    assert_eq!(a["meta"]["spawned_by_kind"], "chat");
    let plain = agents.iter().find(|a| a["name"] == "plain").unwrap();
    assert_eq!(plain["meta"], json!({}));
}

#[test]
fn a_value_is_one_line_and_odd_entries_are_refused() {
    let host = Running::start();
    let mut c = host.client();
    let started = spawn(&mut c, "one", json!({ "note": "a\nb\u{7}c" })).unwrap();
    assert_eq!(started["meta"]["note"], "abc");

    let too_many: serde_json::Map<String, serde_json::Value> = (0..9)
        .map(|i| (format!("k{}", "a".repeat(i)), json!("v")))
        .collect();
    assert!(spawn(&mut c, "two", json!(too_many)).is_err());
    assert!(spawn(&mut c, "three", json!({ "Bad Key": "v" })).is_err());
    assert!(spawn(&mut c, "four", json!({ "note": "x".repeat(161) })).is_err());
}
