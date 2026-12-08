//! HQ reaches the desktop app's own terminals through the machine's host: `desktop.term` forwards
//! a short list of calls to the terminals' host and nothing else. This is the only test in its
//! binary: it points `HOME` and `HQ_HOST_DIR` at throwaway folders before anything reads them.
#![cfg(unix)]

use hq_host::{Client, ClientError, Host, Server};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn start(dir: &Path) -> (hq_host::StopHandle, std::thread::JoinHandle<()>) {
    let server = Server::bind(dir, Arc::new(Host::new().with_state_dir(dir))).unwrap();
    let stop = server.stop_handle();
    (stop, std::thread::spawn(move || server.serve()))
}

fn code(r: Result<Value, ClientError>) -> String {
    match r {
        Err(ClientError::Remote { code, .. }) => code,
        other => panic!("expected a remote error, got {other:?}"),
    }
}

fn term(c: &mut Client, method: &str, params: Value) -> Result<Value, ClientError> {
    c.call(
        "desktop.term",
        json!({ "method": method, "params": params }),
    )
}

#[test]
fn hq_reads_and_types_into_a_terminal_it_did_not_start_and_nothing_more() {
    let home = tempfile::tempdir().unwrap();
    let machine_dir = home.path().join("machine");
    // SAFETY: no other thread in this process reads the environment yet.
    unsafe {
        std::env::set_var("HOME", home.path());
        std::env::set_var("HQ_HOST_DIR", &machine_dir);
    }
    let terminals_dir = home.path().join(".hq/desktop/terminals");
    let (stop_t, thread_t) = start(&terminals_dir);
    let (stop_m, thread_m) = start(&machine_dir);
    let mut owner = Client::connect(&terminals_dir).unwrap();
    owner
        .call(
            "agent.spawn",
            json!({ "name": "t1", "argv": ["cat"], "cwd": std::env::temp_dir() }),
        )
        .unwrap();
    let mut hq = Client::connect(&machine_dir).unwrap();

    // Looking: the pane the owner made is listed and can be read.
    let listed = term(&mut hq, "agent.list", json!({})).unwrap();
    assert_eq!(listed["agents"][0]["name"], "t1");

    // Typing reaches the shell and leaves a stamp.
    term(
        &mut hq,
        "agent.send_text",
        json!({ "name": "t1", "text": "hello from hq\n" }),
    )
    .unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let text = term(
            &mut hq,
            "agent.read",
            json!({ "name": "t1", "source": "recent_unwrapped", "lines": 20 }),
        )
        .unwrap();
        if text["text"]
            .as_str()
            .unwrap_or_default()
            .contains("hello from hq")
        {
            break;
        }
        assert!(
            Instant::now() < until,
            "the typed text never showed: {text}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(home.path().join(".hq/desktop/driven/t1.json").exists());

    // Starting, ending and running other things are refused, and nothing was made or lost.
    for m in ["agent.spawn", "agent.kill", "agent.remove", "host.exec"] {
        assert_eq!(
            code(term(&mut hq, m, json!({ "name": "t1" }))),
            "desk_refused",
            "{m}"
        );
    }
    assert_eq!(
        owner.call("agent.list", json!({})).unwrap()["agents"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // A pane that is not there is the terminals host's own not-found, not a bridge error.
    assert_eq!(
        code(term(&mut hq, "agent.get", json!({ "name": "nope" }))),
        "agent_not_found"
    );

    // Lockdown on the machine's host stops the typing but not the looking.
    hq.call("host.lockdown", json!({ "reason": "test" }))
        .unwrap();
    assert_eq!(
        code(term(
            &mut hq,
            "agent.send_text",
            json!({ "name": "t1", "text": "no\n" })
        )),
        "locked_down"
    );
    term(&mut hq, "agent.list", json!({})).unwrap();

    stop_m.stop();
    stop_t.stop();
    let _ = thread_m.join();
    let _ = thread_t.join();
}
