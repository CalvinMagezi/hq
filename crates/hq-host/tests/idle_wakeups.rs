//! A quiet host must stay quiet. With a handful of shells open and viewers attached, nothing is
//! happening, so the host should wake only for its own slow timers. It used to poll for callers
//! every 50 ms and check every viewer every 250 ms (about 56 wake-ups a second with 8 shells),
//! which the Mac paid for in battery. This guards the idle cost, and that a viewer that leaves
//! still frees its sending side at once.
//!
//! Linux only: it reads the process's own context-switch counts from /proc. It is the only test in
//! this binary, so no other test's threads are counted.
#![cfg(target_os = "linux")]

use hq_host::{Client, Host, Server, SpawnSpec, Transport};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Voluntary context switches of every thread in this process: one per wake from a sleep or wait.
fn wakeups() -> u64 {
    let mut total = 0;
    for entry in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
        let status = std::fs::read_to_string(entry.path().join("status")).unwrap_or_default();
        for line in status.lines() {
            if let Some(n) = line.strip_prefix("voluntary_ctxt_switches:") {
                total += n.trim().parse::<u64>().unwrap_or(0);
            }
        }
    }
    total
}

#[test]
fn a_quiet_host_with_viewers_and_waiting_agents_barely_wakes() {
    let dir = tempfile::tempdir().unwrap();
    let run = dir.path().join("run");
    let host = Arc::new(Host::new());
    let server = Server::bind(&run, host.clone()).unwrap();
    let stop = server.stop_handle();
    let thread = std::thread::spawn(move || server.serve());

    let mut control = Client::connect(&run).unwrap();
    let mut viewers = Vec::new();
    for i in 0..8 {
        let name = format!("quiet-{i}");
        control
            .call(
                "agent.spawn",
                json!({
                    "name": name,
                    "argv": ["sh", "-c", "sleep 100000"],
                    "cwd": std::env::temp_dir(),
                    "rows": 24,
                    "cols": 80,
                }),
            )
            .unwrap();
        let viewer = Client::connect(&run)
            .unwrap()
            .attach(&name, Some((24, 80)), Some(100))
            .unwrap();
        viewers.push(viewer);
    }
    // Agents driven by protocol, waiting for a prompt. Each used to look for work every 50 ms.
    for i in 0..8 {
        let mut waiting = SpawnSpec::new(
            format!("waiting-{i}"),
            vec![
                env!("CARGO_BIN_EXE_hq-host-fake-acp-agent").into(),
                "turn".into(),
            ],
            std::env::temp_dir(),
        );
        waiting.transport = Transport::Acp;
        host.spawn(waiting).unwrap();
    }
    // Let the spawns and first paints settle.
    std::thread::sleep(Duration::from_millis(800));

    let (before, t) = (wakeups(), Instant::now());
    std::thread::sleep(Duration::from_secs(3));
    let per_second = (wakeups() - before) as f64 / t.elapsed().as_secs_f64();
    eprintln!("woke {per_second:.1} times a second");
    assert!(
        per_second < 25.0,
        "a quiet host with 8 viewers and 8 waiting agents woke {per_second:.1} times a second; it \
         was 56 before the accept and viewer polls were removed, and 20 more for each such agent"
    );

    // A viewer that leaves frees its sending side now, not at the long backstop timer.
    drop(viewers);
    drop(control);
    stop.stop();
    let t = Instant::now();
    thread.join().unwrap();
    assert!(
        t.elapsed() < Duration::from_secs(5),
        "the host took {:?} to stop with its viewers gone",
        t.elapsed()
    );
}
