//! HQ sees and types into the desktop app's own terminals through the same backend calls it uses
//! for any host: the `<host>:desk` view of a computer. This is the only test in its binary, since
//! it points `HOME` and `HQ_HOST_DIR` at throwaway folders before anything reads them.
#![cfg(unix)]

use hq_host::{Host, Server, SpawnSpec};
use hq_tools::agent_host::{AgentStatus, Host as HostHandle, HostBackend, NativeBackend};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn serve(dir: &std::path::Path) -> (Arc<Host>, hq_host::StopHandle, std::thread::JoinHandle<()>) {
    let host = Arc::new(Host::new().with_state_dir(dir));
    let server = Server::bind(dir, host.clone()).unwrap();
    let stop = server.stop_handle();
    (host, stop, std::thread::spawn(move || server.serve()))
}

#[test]
fn the_desk_view_lists_reads_and_types_into_a_terminal_and_is_named_for_its_computer() {
    let home = tempfile::tempdir().unwrap();
    let machine = home.path().join("machine");
    // SAFETY: no other thread in this process reads the environment yet.
    unsafe {
        std::env::set_var("HOME", home.path());
        std::env::set_var("HQ_HOST_DIR", &machine);
    }
    let (terminals, stop_t, thread_t) = serve(&home.path().join(".hq/desktop/terminals"));
    let (_machine_host, stop_m, thread_m) = serve(&machine);
    terminals
        .spawn(SpawnSpec::new(
            "t1",
            vec!["cat".into()],
            std::env::temp_dir(),
        ))
        .unwrap();

    let desk: HostHandle = Arc::new(NativeBackend::new(&machine).into_desk("mac:desk"));
    assert_eq!(desk.name(), "mac:desk");

    let agents = desk.agents().unwrap();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].pane_id, "t1");
    assert_ne!(agents[0].status, AgentStatus::Blocked);
    assert!(desk.agent("t1").unwrap().is_some());
    assert!(desk.agent("nope").unwrap().is_none());

    desk.send_text("t1", "typed by hq\n").unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while !desk.read("t1", 20).unwrap().contains("typed by hq") {
        assert!(Instant::now() < until, "the typed text never showed");
        std::thread::sleep(Duration::from_millis(100));
    }

    // The machine's own view of the same computer does not see the owner's terminals.
    let plain: HostHandle = Arc::new(NativeBackend::new(&machine));
    assert!(plain.agents().unwrap().is_empty());

    stop_m.stop();
    stop_t.stop();
    let _ = thread_m.join();
    let _ = thread_t.join();
    terminals.shutdown();
}
