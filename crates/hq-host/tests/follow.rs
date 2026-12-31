//! `agent.follow`: a terminal drawn by a viewer that asks again and again instead of holding a
//! connection open.
#![cfg(unix)]

use base64::Engine as _;
use hq_host::{Client, Host, Server};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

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

    fn spawn(&self, name: &str, script: &str) -> Client {
        let mut c = self.client();
        c.call(
            "agent.spawn",
            json!({
                "name": name,
                "argv": ["sh", "-c", script],
                "cwd": std::env::temp_dir(),
                "rows": 10,
                "cols": 40,
            }),
        )
        .unwrap();
        c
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

fn text(v: &Value) -> String {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(v.as_str().unwrap_or_default())
        .unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// What a viewer's terminal has been given, and where it says it is.
#[derive(Default)]
struct Viewer {
    have: Value,
    seen: String,
    paints: usize,
    exit: Option<u64>,
}

impl Viewer {
    fn ask(&mut self, c: &mut Client, name: &str, wait_ms: u64) -> Value {
        let mut params = json!({ "name": name, "wait_ms": wait_ms });
        if let Some(have) = self.have.as_object() {
            for (k, v) in have {
                params[k] = v.clone();
            }
        }
        let r = c.call("agent.follow", params).unwrap();
        if r["paint"].is_object() {
            self.paints += 1;
            self.seen = text(&r["paint"]["scrollback"]) + &text(&r["paint"]["screen"]);
        }
        self.seen.push_str(&text(&r["output"]));
        self.exit = r["exit"].as_u64();
        self.have = json!({
            "stream": r["stream"], "from": r["next"], "rows": r["rows"], "cols": r["cols"],
        });
        r
    }

    fn until(&mut self, c: &mut Client, name: &str, want: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.seen.contains(want) {
            assert!(Instant::now() < deadline, "no {want:?} in {:?}", self.seen);
            self.ask(c, name, 500);
        }
    }
}

#[test]
fn a_viewer_is_painted_once_and_then_sent_only_what_is_new() {
    let host = Running::start();
    let mut c = host.spawn("a", "echo ready; read x; echo got:$x; sleep 30");
    let mut viewer = Viewer::default();
    viewer.until(&mut c, "a", "ready");
    assert_eq!(viewer.paints, 1);
    c.call("agent.send_text", json!({ "name": "a", "text": "hello\n" }))
        .unwrap();
    viewer.until(&mut c, "a", "got:hello");
    assert_eq!(viewer.paints, 1, "what was new came as output");
}

#[test]
fn a_reply_that_never_arrived_is_sent_again() {
    let host = Running::start();
    let mut c = host.spawn("a", "echo ready; read x; echo got:$x; sleep 30");
    let mut viewer = Viewer::default();
    viewer.until(&mut c, "a", "ready");
    let kept = viewer.have.clone();
    c.call("agent.send_text", json!({ "name": "a", "text": "again\n" }))
        .unwrap();
    viewer.until(&mut c, "a", "got:again");
    // The same place asked for a second time, as after a dropped connection.
    viewer.have = kept;
    let r = viewer.ask(&mut c, "a", 0);
    assert!(r["paint"].is_null());
    assert!(text(&r["output"]).contains("got:again"), "{r}");
}

#[test]
fn another_size_or_another_pane_is_painted_afresh() {
    let host = Running::start();
    let mut c = host.spawn("a", "echo ready; sleep 30");
    let mut viewer = Viewer::default();
    viewer.until(&mut c, "a", "ready");
    c.call(
        "agent.resize",
        json!({ "name": "a", "rows": 20, "cols": 60 }),
    )
    .unwrap();
    let r = viewer.ask(&mut c, "a", 0);
    assert!(r["paint"].is_object(), "{r}");
    assert_eq!(
        (r["rows"].as_u64(), r["cols"].as_u64()),
        (Some(20), Some(60))
    );
    viewer.have["stream"] = json!(1);
    assert!(viewer.ask(&mut c, "a", 0)["paint"].is_object());
}

#[test]
fn a_quiet_pane_holds_the_answer_and_an_ended_one_says_how_it_ended() {
    let host = Running::start();
    let mut c = host.spawn("a", "printf ready; sleep 0.1; echo; read x; exit 3");
    let mut viewer = Viewer::default();
    viewer.until(&mut c, "a", "ready");
    // A terminal may hand over a word and the end of its line apart, and the second one is news too.
    // So the pane is quiet only once an answer brings nothing, and that answer was held to the end.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "the pane never went quiet");
        let started = Instant::now();
        let r = viewer.ask(&mut c, "a", 400);
        if text(&r["output"]).is_empty() {
            assert!(r["paint"].is_null(), "{r}");
            assert!(started.elapsed() >= Duration::from_millis(400));
            break;
        }
    }
    c.call("agent.send_text", json!({ "name": "a", "text": "\n" }))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while viewer.exit.is_none() {
        assert!(Instant::now() < deadline);
        viewer.ask(&mut c, "a", 500);
    }
    assert_eq!(viewer.exit, Some(3));
}
