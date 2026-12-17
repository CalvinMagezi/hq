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

#[test]
fn steps_are_rebuilt_from_known_fields_only() {
    let step = json!({
        "kind": "click", "ref": "[f2:e5]", "approved": true, "script": "x", "sensitive": false
    });
    let clean = clean_step(Some(&step)).unwrap();
    assert_eq!(clean["ref"], "f2:e5");
    assert!(clean.get("approved").is_none() && clean.get("script").is_none());
    for bad in [
        json!({"kind": "click"}),
        json!({"kind": "click", "ref": "e3; drop"}),
        json!({"kind": "explode", "ref": "e1"}),
        json!({"kind": "press"}),
        json!({"kind": "upload", "ref": "e1", "files": ["relative.txt"]}),
        json!({"kind": "upload", "ref": "e1", "files": ["/a/../etc/passwd"]}),
        json!({"kind": "upload", "ref": "e1", "files": []}),
    ] {
        assert!(clean_step(Some(&bad)).is_err(), "{bad}");
    }
    assert!(act_batch_params(&json!({"steps": []})).is_err());
    let nine = json!({"steps": vec![json!({"kind":"click","ref":"e1"}); 9]});
    assert!(act_batch_params(&nine).is_err());
}

#[test]
fn acting_needs_a_live_grant_and_a_hard_block_is_never_sent() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", |_| json!({"ok": true, "result": {}}));
    wait_for_profiles(&s, 1);
    let act = json!({"step": {"kind": "click", "ref": "e1"}});
    answer(&s, "browser.revoke", &json!({})).unwrap();
    assert_eq!(
        answer(&s, "browser.act", &act).unwrap_err().0,
        "grant_required"
    );
    answer(&s, "browser.grant", &approved(json!({}))).unwrap();
    answer(&s, "browser.act", &act).unwrap();
    let cookie = json!({"step": {"kind": "fill", "ref": "e1", "text": "document.cookie"}});
    assert_eq!(answer(&s, "browser.act", &cookie).unwrap_err().0, "blocked");
    answer(&s, "browser.revoke", &json!({})).unwrap();
    assert_eq!(
        answer(&s, "browser.act", &act).unwrap_err().0,
        "grant_required"
    );
    drop(s);
    assert_eq!(
        ext.join().unwrap().len(),
        1,
        "only the granted act reached the extension"
    );
}

#[test]
fn a_reply_in_pieces_is_put_back_together() {
    let dir = short_dir();
    let s = server(dir.path());
    let mut stream = UnixStream::connect(s.socket_path()).unwrap();
    write_json_frame(
        &mut stream,
        &json!({"type":"hello","profile_id":"p1","tabs":[]}),
    )
    .unwrap();
    read_json_frame(&mut stream).unwrap();
    wait_for_profiles(&s, 1);
    let ext = thread::spawn(move || {
        for chunks in [2, 3] {
            let msg = read_json_frame(&mut stream).unwrap().unwrap();
            let id = msg["id"].clone();
            for seq in 0..2 {
                let piece = json!({"type":"cmd_chunk","id":id,"seq":seq,"data":format!("p{seq}")});
                write_json_frame(&mut stream, &piece).unwrap();
            }
            let done = json!({"type":"cmd_result","id":id,"profile_id":"p1","ok":true,"result":{"chunks":chunks,"width":3}});
            write_json_frame(&mut stream, &done).unwrap();
        }
    });
    let ok = answer(&s, "browser.screenshot", &json!({})).unwrap();
    assert_eq!(ok["data_b64"], "p0p1");
    assert!(ok.get("chunks").is_none());
    let (code, _) = answer(&s, "browser.screenshot", &json!({})).unwrap_err();
    assert_eq!(code, "chunk_mismatch");
    ext.join().unwrap();
}

fn approved(mut params: Value) -> Value {
    params[browser_policy::APPROVAL_PARAM] = json!(browser_policy::approval_for(&params));
    params
}

#[test]
fn a_grant_or_an_upload_without_the_cards_approval_is_refused_and_never_sent() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", |_| json!({"ok": true, "result": {}}));
    wait_for_profiles(&s, 1);
    answer(&s, "browser.revoke", &json!({})).unwrap();
    assert_eq!(
        answer(&s, "browser.grant", &json!({})).unwrap_err().0,
        "approval_required"
    );
    assert!(!GRANT.live(), "no grant started");
    answer(&s, "browser.grant", &approved(json!({}))).unwrap();
    let upload = json!({"step": {"kind": "upload", "ref": "e1", "files": ["/a/b.txt"]}});
    let sensitive = json!({"step": {"kind": "click", "ref": "e1", "sensitive": true}});
    for call in [&upload, &sensitive] {
        assert_eq!(
            answer(&s, "browser.act", call).unwrap_err().0,
            "approval_required"
        );
    }
    let mut forged = upload.clone();
    forged[browser_policy::APPROVAL_PARAM] = json!("not-the-digest");
    assert_eq!(
        answer(&s, "browser.act", &forged).unwrap_err().0,
        "approval_required"
    );
    let mut tampered = approved(upload.clone());
    tampered["step"]["files"] = json!(["/etc/hosts"]);
    assert_eq!(
        answer(&s, "browser.act", &tampered).unwrap_err().0,
        "approval_required"
    );
    answer(&s, "browser.act", &approved(sensitive)).unwrap();
    answer(&s, "browser.revoke", &json!({})).unwrap();
    drop(s);
    assert_eq!(
        ext.join().unwrap().len(),
        1,
        "only the approved step was sent"
    );
}
