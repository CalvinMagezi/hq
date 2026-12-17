use super::*;
use crate::chrome_bridge::{read_json_frame, write_json_frame};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::thread;

fn short_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("hqb")
        .tempdir_in("/tmp")
        .unwrap()
}

fn server(dir: &Path) -> ProbeServer {
    ProbeServer::bind(dir.join("b.sock")).unwrap()
}

/// A stand-in for the extension: says hello, then answers each `cmd` by calling `reply`.
fn fake_extension(
    sock: &Path,
    profile: &str,
    reply: fn(&Value) -> Value,
) -> thread::JoinHandle<Vec<Value>> {
    let mut stream = UnixStream::connect(sock).unwrap();
    write_json_frame(
        &mut stream,
        &json!({"type":"hello","profile_id":profile,"profile_label":"Work","tabs":[{"id":1}]}),
    )
    .unwrap();
    assert_eq!(
        read_json_frame(&mut stream).unwrap().unwrap()["type"],
        "hello_ack"
    );
    thread::spawn(move || {
        let mut seen = Vec::new();
        while let Ok(Some(msg)) = read_json_frame(&mut stream) {
            if msg["type"] != "cmd" {
                continue;
            }
            let mut out = reply(&msg);
            out["type"] = json!("cmd_result");
            out["id"] = msg["id"].clone();
            seen.push(msg);
            if write_json_frame(&mut stream, &out).is_err() {
                break;
            }
        }
        seen
    })
}

fn wait_for_profiles(s: &ProbeServer, n: usize) {
    for _ in 0..100 {
        if s.profiles().len() == n {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("profiles never reached {n}");
}

#[test]
fn no_connected_profile_is_a_clear_chrome_not_running() {
    let dir = short_dir();
    let s = server(dir.path());
    for m in ["browser.profiles", "browser.tabs", "browser.look"] {
        let (code, msg) = answer(&s, m, &json!({"url":"https://example.com"})).unwrap_err();
        assert_eq!(code, "chrome_not_running", "{m}");
        assert!(msg.contains("extension"), "{msg}");
    }
}

#[test]
fn a_command_reaches_the_extension_and_its_result_comes_back() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(
        s.socket_path(),
        "p1",
        |m| json!({"ok": true, "result": {"echo_op": m["op"], "scope": m["scope"], "query": m["query"]}}),
    );
    wait_for_profiles(&s, 1);
    let got = answer(
        &s,
        "browser.look",
        &json!({"scope":"dialog","query":"Save","max_chars":5,"type":"evil","id":"x"}),
    )
    .unwrap();
    assert_eq!(got["echo_op"], "look");
    assert_eq!(got["scope"], "dialog");
    let listed = answer(&s, "browser.profiles", &json!({})).unwrap();
    assert_eq!(listed["profiles"][0]["profile"], "p1");
    drop(s);
    let seen = ext.join().unwrap();
    assert_eq!(seen[0]["max_chars"], MIN_CHARS, "max_chars is clamped");
    assert_ne!(seen[0]["type"], "evil");
}

#[test]
fn an_extension_error_keeps_its_code() {
    let dir = short_dir();
    let s = server(dir.path());
    let _ext = fake_extension(
        s.socket_path(),
        "p1",
        |_| json!({"ok": false, "error": {"code": "paused", "message": "paused by the owner"}}),
    );
    wait_for_profiles(&s, 1);
    let (code, msg) = answer(&s, "browser.tabs", &json!({})).unwrap_err();
    assert_eq!(
        (code.as_str(), msg.as_str()),
        ("paused", "paused by the owner")
    );
}

#[test]
fn several_profiles_need_a_name() {
    let dir = short_dir();
    let s = server(dir.path());
    let _a = fake_extension(
        s.socket_path(),
        "pa",
        |_| json!({"ok": true, "result": {"who": "a"}}),
    );
    let _b = fake_extension(
        s.socket_path(),
        "pb",
        |_| json!({"ok": true, "result": {"who": "b"}}),
    );
    wait_for_profiles(&s, 2);
    let (code, msg) = answer(&s, "browser.tabs", &json!({})).unwrap_err();
    assert_eq!(code, "profile_required");
    assert!(msg.contains("pa") && msg.contains("pb"), "{msg}");
    assert_eq!(
        answer(&s, "browser.tabs", &json!({"profile":"pb"})).unwrap()["who"],
        "b"
    );
    let (code, _) = answer(&s, "browser.tabs", &json!({"profile":"nope"})).unwrap_err();
    assert_eq!(code, "profile_not_found");
}

#[test]
fn bad_arguments_are_refused_before_anything_is_sent() {
    let dir = short_dir();
    let s = server(dir.path());
    let _ext = fake_extension(s.socket_path(), "p1", |_| json!({"ok": true, "result": {}}));
    wait_for_profiles(&s, 1);
    for (m, p) in [
        ("browser.open", json!({"url":"javascript:alert(1)"})),
        ("browser.open", json!({"url":"file:///etc/passwd"})),
        ("browser.open", json!({"url":"chrome://settings"})),
        ("browser.open", json!({"url":"https://a.example/ b"})),
        ("browser.focus", json!({})),
        ("browser.close", json!({"tab_id":"3"})),
        ("browser.look", json!({"scope":"everything"})),
        ("browser.click", json!({})),
    ] {
        let (code, _) = answer(&s, m, &p).unwrap_err();
        assert!(
            code == "invalid_params" || code == "unknown_method",
            "{m} {p}: {code}"
        );
    }
    assert!(web_url_ok("https://example.com/a?b=1"));
}

#[test]
fn a_live_socket_is_not_taken_over() {
    let dir = short_dir();
    let first = server(dir.path());
    let err = ProbeServer::bind(dir.path().join("b.sock")).err().unwrap();
    assert_eq!(err.code(), "already_serving");
    assert!(first.socket_path().exists());
}
