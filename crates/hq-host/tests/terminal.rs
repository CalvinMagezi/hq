//! HQ's own terminals (`host.terminal_open`), through real sockets and a real shell.
#![cfg(unix)]

use hq_host::{Client, ClientError, Host, Server};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);

struct Running {
    dir: tempfile::TempDir,
    stop: hq_host::StopHandle,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Running {
    /// A host that starts only sandboxed agents, as the owner's computers do.
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let host = Host::new().with_require_sandbox(true).with_state_dir(&run);
        let server = Server::bind(&run, Arc::new(host)).unwrap();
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

    fn open(&self, c: &mut Client, name: &str) -> Value {
        c.call(
            "host.terminal_open",
            json!({ "name": name, "cwd": self.dir.path() }),
        )
        .unwrap()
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

fn error_code(result: Result<Value, ClientError>) -> String {
    match result {
        Err(ClientError::Remote { code, .. }) => code,
        other => panic!("expected a remote error, got {other:?}"),
    }
}

/// The new text since `cursor`, once it holds `want`.
fn read_until(c: &mut Client, name: &str, want: &str) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        let read = c.call("agent.read_since", json!({ "name": name })).unwrap();
        let text = ["lines", "screen"]
            .iter()
            .flat_map(|k| read[*k].as_array().unwrap().clone())
            .filter_map(|l| l.as_str().map(str::to_string))
            .collect::<Vec<_>>()
            .join("\n");
        if text.contains(want) {
            return text;
        }
        assert!(Instant::now() < deadline, "never saw {want:?} in:\n{text}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn type_line(c: &mut Client, name: &str, line: &str) {
    c.call(
        "agent.send_text",
        json!({ "name": name, "text": format!("{line}\r") }),
    )
    .unwrap();
}

#[test]
fn a_terminal_keeps_what_was_typed_into_it_before() {
    let host = Running::start();
    let mut c = host.client();
    let opened = host.open(&mut c, "hqterm-one");
    assert_eq!(opened["name"], "hqterm-one");
    assert!(opened["shell"].as_str().unwrap().starts_with('/'));

    type_line(&mut c, "hqterm-one", "KEPT=forty; cd /");
    type_line(&mut c, "hqterm-one", "echo \"$KEPT-two in $(pwd).\"");
    read_until(&mut c, "hqterm-one", "forty-two in /.");

    // A program that waits for an answer gets one: `host.exec` has no way to give it.
    type_line(
        &mut c,
        "hqterm-one",
        "printf 'sure%s\\n' '?'; read -r reply; echo \"got:$reply\"",
    );
    read_until(&mut c, "hqterm-one", "sure?");
    type_line(&mut c, "hqterm-one", "yes please");
    read_until(&mut c, "hqterm-one", "got:yes please");
}

#[test]
fn it_is_listed_as_hqs_terminal_and_not_as_a_sandboxed_agent() {
    let host = Running::start();
    let mut c = host.client();
    host.open(&mut c, "hqterm-one");
    let list = c.call("agent.list", json!({})).unwrap();
    let pane = &list["agents"][0];
    assert_eq!(pane["name"], "hqterm-one");
    assert_eq!(pane["sandbox"], "none");
    assert_eq!(pane["meta"]["purpose"], "terminal");
}

#[test]
fn only_a_terminal_may_use_the_name_and_a_terminal_only_that_name() {
    let host = Running::start();
    let mut c = host.client();
    // An agent under the name would be taken for the owner's shell, sandboxed or not.
    let spawn = json!({ "name": "hqterm-x", "argv": ["sh"], "cwd": host.dir.path() });
    assert_eq!(error_code(c.call("agent.spawn", spawn)), "invalid_name");
    let open = json!({ "name": "helper-x" });
    assert_eq!(
        error_code(c.call("host.terminal_open", open)),
        "invalid_name"
    );
    // The host still refuses an unsandboxed agent.
    let spawn = json!({ "name": "plain", "argv": ["sh"], "cwd": host.dir.path() });
    assert!(c.call("agent.spawn", spawn).is_err());
    // And a caller cannot name the program, or ask for the exemption.
    for extra in ["argv", "owner_shell"] {
        let open = json!({ "name": "hqterm-x", extra: ["sh"] });
        assert!(
            c.call("host.terminal_open", open).is_err(),
            "{extra} was taken"
        );
    }
}

#[test]
fn a_shell_that_ended_makes_room_and_a_full_host_says_so() {
    let host = Running::start();
    let mut c = host.client();
    host.open(&mut c, "hqterm-one");
    type_line(&mut c, "hqterm-one", "exit");
    c.call(
        "agent.wait",
        json!({ "name": "hqterm-one", "until": "exit", "timeout_ms": 20_000 }),
    )
    .unwrap();
    // The same name opens again.
    host.open(&mut c, "hqterm-one");
    for n in 1..hq_host::terminal::MAX_OPEN {
        host.open(&mut c, &format!("hqterm-{n}"));
    }
    let more = json!({ "name": "hqterm-more" });
    assert_eq!(
        error_code(c.call("host.terminal_open", more)),
        "too_many_agents"
    );
}

#[test]
fn a_lockdown_ends_terminals_and_opens_no_new_one() {
    let host = Running::start();
    let mut c = host.client();
    host.open(&mut c, "hqterm-one");
    c.call("host.lockdown", json!({ "reason": "test" }))
        .unwrap();
    c.call(
        "agent.wait",
        json!({ "name": "hqterm-one", "until": "exit", "timeout_ms": 20_000 }),
    )
    .unwrap();
    let open = json!({ "name": "hqterm-two" });
    assert_eq!(
        error_code(c.call("host.terminal_open", open)),
        "locked_down"
    );
}
