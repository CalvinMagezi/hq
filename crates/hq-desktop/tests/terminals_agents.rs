//! An agent started by hand in a pane is found, and its pane is read as that agent: through the
//! app's own view, with a real host and a real process tree.
#![cfg(unix)]

use hq_desktop::terminals::app::App;
use hq_desktop::terminals::layout::Layout;
use hq_desktop::terminals::own_host;
use hq_desktop::terminals::session::Sink;
use hq_desktop::terminals::store;
use hq_host::{Host, Server};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(15);

#[test]
fn a_pane_with_claude_in_it_reads_as_working_and_a_plain_one_does_not() {
    let root = tempfile::tempdir().unwrap();
    let desktop_dir = root.path().join("desktop");
    let server = Server::bind(&own_host::host_dir(&desktop_dir), Arc::new(Host::new())).unwrap();
    let stop = server.stop_handle();
    let thread = std::thread::spawn(move || server.serve());

    // A program named `claude`, so the process list shows one in the tree: a shell started under
    // that name. (Not a copy or a link of `sleep`, which may be a multi-call program that refuses
    // an unknown name. It stays a shell: with one command, macOS runs `sleep` in its place.)
    let screen =
        "printf '\\342\\217\\265\\342\\217\\265 bypass permissions \\302\\267 esc to interrupt\\n'";
    let with_agent = format!("{screen}; (exec -a claude /bin/sh -c 'sleep 60; true'); true");

    let mut layout = Layout::default();
    let agent_pane = layout
        .new_space(
            root.path().to_path_buf(),
            None,
            Some(vec!["bash".into(), "-c".into(), with_agent]),
        )
        .unwrap();
    let plain_pane = layout
        .new_space(
            root.path().to_path_buf(),
            None,
            Some(vec!["sh".into(), "-c".into(), "sleep 60".into()]),
        )
        .unwrap();
    store::save(&store::path_in(&desktop_dir), &layout).unwrap();

    let sink: Sink = Arc::new(|_, _| {});
    let app = App::new(desktop_dir.clone(), root.path().to_path_buf(), sink);
    app.open(&agent_pane.id, 24, 80).unwrap();
    app.open(&plain_pane.id, 24, 80).unwrap();

    let end = Instant::now() + WAIT;
    let found = loop {
        let view = app.view();
        let info = &view.panes[&agent_pane.id];
        if info.agent.as_deref() == Some("claude")
            && serde_json::to_value(info.need).unwrap() == "working"
        {
            break view;
        }
        if Instant::now() >= end {
            // What the pane printed says why it never looked like an agent.
            let said = hq_host::Client::connect(&own_host::host_dir(&desktop_dir))
                .and_then(|mut c| {
                    c.call("agent.read", serde_json::json!({ "name": agent_pane.id }))
                })
                .map(|v| v.to_string())
                .unwrap_or_default();
            panic!("never found the agent: {info:?}; the pane said {said}");
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let plain = &found.panes[&plain_pane.id];
    assert_eq!(plain.agent, None);
    assert!(found.panes[&agent_pane.id].since_secs < 10);
    assert!(Path::new(&found.home).is_dir());

    app.detach_all();
    stop.stop();
    let _ = thread.join();
}
