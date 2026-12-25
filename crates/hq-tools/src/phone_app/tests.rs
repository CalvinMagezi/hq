use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;

use serde_json::{Value, json};

use super::{link, on, row_of};

/// Plays the app: answers each request with what `say` returns for it.
fn app(path: std::path::PathBuf, say: impl Fn(&Value) -> Value + Send + 'static) {
    let stream = UnixStream::connect(path).unwrap();
    std::thread::spawn(move || {
        let mut out = stream.try_clone().unwrap();
        for line in BufReader::new(stream).lines() {
            let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
            let mut answer = say(&request);
            if answer.get("id").is_none() {
                answer["id"] = request["id"].clone();
            }
            writeln!(out, "{answer}").unwrap();
        }
    });
}

/// The link takes a connection on its own thread.
fn until_connected(link: &dyn hq_screen::AppLink) {
    for _ in 0..200 {
        match link.ask(json!({ "op": "status" })) {
            Err(("app_off", _)) => std::thread::sleep(std::time::Duration::from_millis(5)),
            _ => return,
        }
    }
    panic!("the app never connected");
}

#[test]
fn hq_asks_the_app_and_hears_its_answer_or_its_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.sock");
    let link = link::open(&path).unwrap();
    let off = row_of(on(link.as_ref(), "screen.status", &json!({}), false));
    assert_eq!(off["supported"], json!(false));
    assert!(off["note"].as_str().unwrap().contains("Screen control"));

    app(path, |r| match r["op"].as_str() {
        Some("status") => json!({ "ok": { "width": 100, "height": 200 } }),
        Some("tap") if r["owner"] == json!(true) => json!({ "ok": {} }),
        Some("tap") => json!({ "code": "screen_denied", "message": "not in this app" }),
        _ => json!({ "ok": {} }),
    });
    until_connected(link.as_ref());
    let status = on(link.as_ref(), "screen.status", &json!({}), false).unwrap();
    assert_eq!(status["displays"][0]["height"], json!(200));
    let tap = json!({ "actions": [{ "type": "click", "x": 0.5, "y": 0.5 }] });
    on(link.as_ref(), "screen.act", &tap, true).unwrap();
    let (code, why) = on(link.as_ref(), "screen.act", &tap, false).unwrap_err();
    assert_eq!(code, "screen_denied");
    assert!(why.contains("not in this app"), "{why}");
}

#[test]
fn an_answer_out_of_step_ends_the_connection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.sock");
    let link = link::open(&path).unwrap();
    app(path, |r| {
        if r["op"] == json!("status") && r.get("check").is_none() {
            json!({ "ok": {} })
        } else {
            json!({ "id": 9999, "ok": {} })
        }
    });
    until_connected(link.as_ref());
    use hq_screen::AppLink;
    let first = link.ask(json!({ "op": "tap" })).unwrap_err();
    assert_eq!(first.0, "app_off");
    assert_eq!(
        link.ask(json!({ "op": "status" })).unwrap_err().0,
        "app_off"
    );
}
