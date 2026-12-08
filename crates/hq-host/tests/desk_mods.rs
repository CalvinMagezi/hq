//! A mod put through a real host socket lands in the desktop app's mods folder, is listed back, and
//! can be undone. This is the path HQ takes from a chat card. The test is the only one in its binary
//! and points `HOME` at a throwaway folder before anything reads it.
#![cfg(unix)]

use hq_host::{Client, Host, Server};
use serde_json::json;
use std::sync::Arc;

const MOD: &str = r##"{"schema":1,"id":"evening","name":"Evening",
  "theme":{"background":"#1b1612","foreground":"#eadfcf","accent":"#d79a55"},
  "actions":[{"id":"t","label":"Tests","folder":"~/code/hq","run":"cargo test"}]}"##;

#[test]
fn a_mod_put_over_the_socket_is_written_listed_and_undone() {
    let home = tempfile::tempdir().unwrap();
    // SAFETY: no other thread in this process reads the environment yet.
    unsafe { std::env::set_var("HOME", home.path()) };
    let run = tempfile::tempdir().unwrap();
    let server = Server::bind(&run.path().join("run"), Arc::new(Host::new())).unwrap();
    let stop = server.stop_handle();
    let thread = std::thread::spawn(move || server.serve());
    let mut client = Client::connect(&run.path().join("run")).unwrap();

    let put = client
        .call("desktop.mod_put", json!({"text": MOD, "on": true}))
        .unwrap();
    assert_eq!(put["standing"], "on");
    let file = home.path().join(".hq/desktop/mods/evening.json");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), MOD);
    let listed = client.call("desktop.mod_list", json!({})).unwrap();
    assert_eq!(listed["mods"][0]["id"], "evening");

    let bad = client
        .call(
            "desktop.mod_put",
            json!({"text": MOD.replace("cargo test", "ls\\nid")}),
        )
        .unwrap_err();
    assert_eq!(bad.code(), Some("bad_mod"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), MOD);

    client
        .call(
            "desktop.mod_undo",
            json!({"id": "evening", "digest": put["digest"]}),
        )
        .unwrap();
    assert!(!file.exists());

    stop.stop();
    let _ = thread.join();
}
