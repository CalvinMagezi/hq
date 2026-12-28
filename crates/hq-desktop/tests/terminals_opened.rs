//! A shell started in the terminals host for an agent shows up as a tab the person can open, type
//! in and close.
#![cfg(unix)]

use hq_desktop::terminals::app::{Action, App};
use hq_desktop::terminals::own_host;
use hq_desktop::terminals::session::Sink;
use hq_host::{Client, Host, Server};
use serde_json::json;
use std::sync::Arc;

#[test]
fn a_shell_opened_for_an_agent_gets_a_tab_that_opens_and_closes() {
    let root = tempfile::tempdir().unwrap();
    let desktop_dir = root.path().join("desktop");
    let host_dir = own_host::host_dir(&desktop_dir);
    let server = Server::bind(&host_dir, Arc::new(Host::new())).unwrap();
    let stop = server.stop_handle();
    let thread = std::thread::spawn(move || server.serve());

    let mut client = Client::connect(&host_dir).unwrap();
    client
        .call(
            "agent.spawn",
            json!({ "name": "ag-0a1b2c", "argv": ["sh"], "cwd": root.path() }),
        )
        .unwrap();
    let opened = desktop_dir.join("opened");
    std::fs::create_dir_all(&opened).unwrap();
    let note = |pane: &str| {
        let text = json!({ "pane": pane, "folder": root.path() }).to_string();
        std::fs::write(opened.join(format!("{pane}.json")), text).unwrap();
    };
    note("ag-0a1b2c");
    note("ag-gone");

    let sink: Sink = Arc::new(|_, _| {});
    let app = App::new(desktop_dir.clone(), root.path().to_path_buf(), sink);
    let view = app.view();
    let panes: Vec<&str> = view.layout.panes().iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        panes,
        ["ag-0a1b2c"],
        "a shell that is not there gets no tab"
    );
    assert_eq!(std::fs::read_dir(&opened).unwrap().count(), 0);

    app.open("ag-0a1b2c", 24, 80).unwrap();
    app.act(Action::ClosePane {
        pane: "ag-0a1b2c".into(),
    })
    .unwrap();
    let left = client.call("agent.list", json!({})).unwrap();
    assert_eq!(left["agents"].as_array().map(Vec::len), Some(0), "{left}");

    app.detach_all();
    stop.stop();
    let _ = thread.join();
}
