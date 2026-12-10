//! Measures what the Terminals pipeline costs while nothing happens: the CPU the host spends on
//! its own timers with N quiet shells, and what the window's two timers (a full look every 1.5 s,
//! the notice look every 3 s) add on top, children included (the `ps` each look runs).
//!
//! `cargo run --release -p hq-desktop --example idle_bench -- [panes] [seconds]`
//!
//! Linux only (reads /proc). Not part of the app. Nothing here touches the user's own layout or host.

use hq_desktop::terminals::app::App;
use hq_desktop::terminals::layout::Layout;
use hq_desktop::terminals::session::Sink;
use hq_desktop::terminals::{own_host, store};
use hq_host::{Host, Server};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Wake-ups the process has had (voluntary plus not), and its own and its children's CPU seconds.
fn usage() -> (u64, f64, f64) {
    let tick = 100.0;
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let after = &stat[stat.rfind(')').unwrap() + 2..];
    let f: Vec<&str> = after.split_whitespace().collect();
    // Fields after the state: utime 11, stime 12, cutime 13, cstime 14 (0-based from `state`).
    let own = (f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap()) / tick;
    let kids = (f[13].parse::<f64>().unwrap() + f[14].parse::<f64>().unwrap()) / tick;
    let mut switches = 0;
    for entry in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
        let status = std::fs::read_to_string(entry.path().join("status")).unwrap_or_default();
        for line in status.lines() {
            if line.starts_with("voluntary_ctxt_switches:") {
                switches += line
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .parse::<u64>()
                    .unwrap();
            }
        }
    }
    (switches, own, kids)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let panes: usize = args.next().and_then(|a| a.parse().ok()).unwrap_or(8);
    let seconds: u64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(30);

    let work = tempfile::tempdir().unwrap();
    let desktop_dir = work.path().join("desktop");
    let server = Server::bind(&own_host::host_dir(&desktop_dir), Arc::new(Host::new())).unwrap();
    let stop = server.stop_handle();
    let thread = std::thread::spawn(move || server.serve());

    let mut layout = Layout::default();
    let mut ids = Vec::new();
    for _ in 0..panes {
        let space = layout
            .new_space(
                work.path().to_path_buf(),
                None,
                Some(vec!["sh".into(), "-c".into(), "sleep 100000".into()]),
            )
            .unwrap();
        ids.push(space.id);
    }
    store::save(&store::path_in(&desktop_dir), &layout).unwrap();
    let sink: Sink = Arc::new(|_, _| {});
    let app = App::new(desktop_dir, work.path().to_path_buf(), sink);
    for id in &ids {
        app.open(id, 40, 120).unwrap();
    }
    std::thread::sleep(Duration::from_secs(2));

    let report = |label: &str, before: (u64, f64, f64), after: (u64, f64, f64), secs: f64| {
        println!(
            "{label:<34} host+app {:>5.2}% cpu, children {:>5.2}% cpu, {:>6.1} wakeups/s",
            (after.1 - before.1) / secs * 100.0,
            (after.2 - before.2) / secs * 100.0,
            (after.0 - before.0) as f64 / secs,
        );
    };

    println!("{panes} quiet shells, {seconds} s per case");
    // 1. Nothing asks: the host's own timers.
    let (b, t) = (usage(), Instant::now());
    std::thread::sleep(Duration::from_secs(seconds));
    report(
        "no window (host timers only)",
        b,
        usage(),
        t.elapsed().as_secs_f64(),
    );

    // 2. The Terminals page: a full look every 1.5 s.
    let (b, t) = (usage(), Instant::now());
    while t.elapsed() < Duration::from_secs(seconds) {
        app.view();
        std::thread::sleep(Duration::from_millis(1500));
    }
    report(
        "page look every 1.5 s",
        b,
        usage(),
        t.elapsed().as_secs_f64(),
    );

    // 3. The notice loop alone: a look every 3 s.
    let (b, t) = (usage(), Instant::now());
    while t.elapsed() < Duration::from_secs(seconds) {
        app.notices(false);
        std::thread::sleep(Duration::from_secs(3));
    }
    report(
        "notice look every 3 s",
        b,
        usage(),
        t.elapsed().as_secs_f64(),
    );

    // 4. Both together, as the app runs them.
    let (b, t) = (usage(), Instant::now());
    let mut next_notice = Instant::now();
    while t.elapsed() < Duration::from_secs(seconds) {
        app.view();
        if Instant::now() >= next_notice {
            app.notices(false);
            next_notice = Instant::now() + Duration::from_secs(3);
        }
        std::thread::sleep(Duration::from_millis(1500));
    }
    report(
        "page 1.5 s + notices 3 s",
        b,
        usage(),
        t.elapsed().as_secs_f64(),
    );

    let t = Instant::now();
    for _ in 0..20 {
        app.view();
    }
    println!(
        "one full look: {:.1} ms",
        t.elapsed().as_secs_f64() * 1000.0 / 20.0
    );

    app.detach_all();
    stop.stop();
    let _ = thread.join();
}
