//! `hq space status` end to end: a pane asks its host for its own credentials with the pane
//! token, then calls HQ's MCP endpoint with them and prints what HQ answered.
#![cfg(unix)]

use hq_host::{Client, Host, Server};
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);

/// One canned MCP endpoint: answers a single request and hands back what it received.
fn fake_hq() -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let thread = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let started = Instant::now();
        let mut conn = loop {
            match listener.accept() {
                Ok((c, _)) => break c,
                Err(_) if started.elapsed() < Duration::from_secs(30) => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                Err(_) => return String::new(),
            }
        };
        conn.set_nonblocking(false).unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut seen = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = conn.read(&mut buf).unwrap_or(0);
            seen.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&seen).to_string();
            if let Some(at) = text.find("\r\n\r\n") {
                let length = text[..at]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length: ")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if seen.len() >= at + 4 + length || n == 0 {
                    break;
                }
            } else if n == 0 {
                break;
            }
        }
        let inner =
            json!({ "you": { "pane": "t1" }, "space": { "name": "example-app" }, "others": [] })
                .to_string();
        let body = json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [{ "type": "text", "text": inner }] } }).to_string();
        let _ = write!(
            conn,
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        String::from_utf8_lossy(&seen).to_string()
    });
    (url, thread)
}

#[test]
fn a_pane_calls_space_status_with_the_secret_its_host_holds_for_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let server = Server::bind(&dir, Arc::new(Host::new())).unwrap();
    let stop = server.stop_handle();
    let thread = std::thread::spawn(move || server.serve());
    let (url, hq_side) = fake_hq();

    let mut op = Client::connect(&dir).unwrap();
    // The pane may start before its credentials are stored, as a real one may: it retries.
    let script = format!(
        "for i in 1 2 3 4 5 6 7 8 9 10 11 12; do '{}' space --json status && break; sleep 1; done; sleep 30",
        env!("CARGO_BIN_EXE_hq")
    );
    op.call(
        "agent.spawn",
        json!({ "name": "t1", "argv": ["sh", "-c", script], "cwd": std::env::temp_dir(), "agent": "claude" }),
    )
    .unwrap();
    op.call(
        "agent.mcp_config",
        json!({ "name": "t1", "agent": "claude", "url": url, "token": "hqs_test_secret" }),
    )
    .unwrap();

    let deadline = Instant::now() + WAIT;
    let screen = loop {
        let read = op.call("agent.read", json!({ "name": "t1" })).unwrap();
        let text = read["text"].as_str().unwrap_or("").to_string();
        if text.contains("example-app") || Instant::now() > deadline {
            break text;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    stop.stop();
    let _ = thread.join();
    let request = hq_side.join().unwrap();
    assert!(screen.contains("example-app"), "{screen:?}");
    assert!(
        request
            .to_ascii_lowercase()
            .contains("authorization: bearer hqs_test_secret"),
        "{request}"
    );
    assert!(request.contains("space_status"), "{request}");
}
