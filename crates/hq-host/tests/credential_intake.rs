//! A key goes from a file to HQ whole over the real socket, which masks keys in other replies.
#![cfg(unix)]

use std::sync::Arc;

use hq_host::{Client, ClientError, Host, Server};
use serde_json::json;

/// The one test of this process, since it sets the home folder.
#[test]
fn a_key_arrives_whole_over_the_socket_and_nothing_does_after_a_lockdown() {
    let tmp = tempfile::Builder::new().prefix("ci").tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(home.join("Documents")).unwrap();
    // SAFETY: no other thread runs yet.
    unsafe { std::env::set_var("HOME", &home) };
    let key = ["sk", "-", &"a1B2c3D4".repeat(4)].concat();
    let note = format!("# acme\nAPI key: {key}\n");
    std::fs::write(home.join("Documents/notes.md"), note).unwrap();

    let run = tmp.path().join("run");
    let host = Arc::new(Host::new().with_state_dir(&run));
    let server = Server::bind(&run, host.clone()).unwrap();
    let stop = server.stop_handle();
    let thread = std::thread::spawn(move || server.serve());
    let mut client = Client::connect(&run).unwrap();

    let path = "~/Documents/notes.md";
    let seen = client
        .call("host.credential_look", json!({ "path": path }))
        .unwrap();
    assert!(!seen.to_string().contains(&key));
    let ask = json!({ "path": path, "sha256": seen["sha256"], "id": seen["findings"][0]["id"] });
    let taken = client.call("host.credential_take", ask.clone()).unwrap();
    assert!(taken["value"] == json!(key), "the key did not arrive whole");

    // Which files hold one, then the marker in its place: neither reply has the key.
    let found = client
        .call(
            "host.credential_sweep",
            json!({ "folders": ["~/Documents"] }),
        )
        .unwrap();
    assert_eq!(found["files"][0]["lines"], json!([2]), "{found}");
    let mut clean = ask.clone();
    clean["item"] = json!("acme");
    let cleaned = client.call("host.credential_clean", clean).unwrap();
    assert!(!format!("{found}{cleaned}").contains(&key));
    assert_eq!(
        std::fs::read_to_string(home.join("Documents/notes.md")).unwrap(),
        "# acme\nAPI key: [in-hq-lockbox:acme]\n"
    );

    host.lockdown("test", "test");
    for (method, ask) in [
        ("host.credential_take", ask.clone()),
        ("host.credential_clean", ask),
        ("host.credential_sweep", json!({ "folders": ["~"] })),
    ] {
        let refused = client.call(method, ask);
        assert!(matches!(refused, Err(ClientError::Remote { code, .. }) if code == "locked_down"));
    }
    stop.stop();
    thread.join().unwrap();
}
