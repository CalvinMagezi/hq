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

    // A program named `claude`, so the process list shows one in the tree.
    let bin = root.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("claude");
    // A link, not a copy: a freshly written program can fail to start (text file busy) when
    // another process forks while it is open for writing.
    std::os::unix::fs::symlink(which("sleep").canonicalize().unwrap(), &fake).unwrap();
    let screen =
        "printf '\\342\\217\\265\\342\\217\\265 bypass permissions \\302\\267 esc to interrupt\\n'";
    let with_agent = format!("{screen}; {} 60", fake.display());

    let mut layout = Layout::default();
    let agent_pane = layout
        .new_space(
            root.path().to_path_buf(),
            None,
            Some(vec!["sh".into(), "-c".into(), with_agent]),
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
    let app = App::new(desktop_dir, root.path().to_path_buf(), sink);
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
        assert!(Instant::now() < end, "never found the agent: {info:?}");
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

fn which(program: &str) -> std::path::PathBuf {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join(program))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("no {program} on PATH"))
}
