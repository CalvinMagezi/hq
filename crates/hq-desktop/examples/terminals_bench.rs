//! Measures the Terminals pipeline without a window: how long a key takes to come back as output,
//! and how fast and in how many pieces a flood of output reaches the sink. A host runs in this
//! process, so the numbers are the app's own cost, not the web view's.
//!
//! `cargo run --release -p hq-desktop --example terminals_bench`
//!
//! Not part of the app. Nothing here touches the user's own layout or host.

use hq_desktop::terminals::app::App;
use hq_desktop::terminals::layout::Layout;
use hq_desktop::terminals::session::{PaneEvent, Sink};
use hq_desktop::terminals::{batch, own_host, store};
use hq_host::{Host, Server};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Seen {
    at: Vec<(Instant, usize)>,
    text: Vec<u8>,
}

fn main() {
    let work = tempfile::tempdir().unwrap();
    let desktop_dir = work.path().join("desktop");
    let server = Server::bind(&own_host::host_dir(&desktop_dir), Arc::new(Host::new())).unwrap();
    let stop = server.stop_handle();
    let thread = std::thread::spawn(move || server.serve());

    let program = |script: &str| Some(vec!["sh".into(), "-c".into(), script.to_string()]);
    let mut layout = Layout::default();
    let echo = layout
        .new_space(
            work.path().to_path_buf(),
            None,
            program("stty raw -echo; exec cat"),
        )
        .unwrap();
    let flood = layout
        .new_space(
            work.path().to_path_buf(),
            None,
            program("sleep 1; head -c 24000000 /dev/zero | base64 -w 120; sleep 5"),
        )
        .unwrap();
    store::save(&store::path_in(&desktop_dir), &layout).unwrap();

    let seen: Arc<Mutex<std::collections::HashMap<String, Seen>>> = Arc::default();
    let log = seen.clone();
    let raw: Sink = Arc::new(move |pane, event| {
        if let PaneEvent::Out { bytes } = event {
            let mut log = log.lock().unwrap();
            let s = log.entry(pane.to_string()).or_default();
            s.at.push((Instant::now(), bytes.len()));
            if bytes.len() < 64 {
                s.text.extend_from_slice(&bytes);
            }
        }
    });
    let sink = if std::env::args().any(|a| a == "--raw") {
        raw
    } else {
        batch::batched(raw)
    };
    let app = App::new(desktop_dir, work.path().to_path_buf(), sink);
    app.open(&echo.id, 40, 120).unwrap();
    app.open(&flood.id, 40, 120).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    // Key to echo, one key at a time, as typing is.
    let mut times = Vec::new();
    for i in 0..200u32 {
        let before = seen
            .lock()
            .unwrap()
            .get(&echo.id)
            .map_or(0, |s| s.text.len());
        let t = Instant::now();
        app.input(&echo.id, b"x").unwrap();
        loop {
            let now = seen
                .lock()
                .unwrap()
                .get(&echo.id)
                .map_or(0, |s| s.text.len());
            if now > before {
                break;
            }
            if t.elapsed() > Duration::from_secs(2) {
                panic!("no echo for key {i}");
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        times.push(t.elapsed());
        std::thread::sleep(Duration::from_millis(5));
    }
    times.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!(
        "key to output: p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms",
        ms(times[times.len() / 2]),
        ms(times[times.len() * 95 / 100]),
        ms(*times.last().unwrap())
    );

    // The flood.
    std::thread::sleep(Duration::from_secs(8));
    let seen = seen.lock().unwrap();
    let s = &seen[&flood.id];
    let bytes: usize = s.at.iter().map(|(_, n)| n).sum();
    let span = s.at.last().unwrap().0 - s.at.first().unwrap().0;
    let biggest = s.at.iter().map(|(_, n)| *n).max().unwrap();
    println!(
        "flood: {:.1} MB in {} events over {:.2} s ({:.0} MB/s), biggest event {} KB, {:.0} events/s",
        bytes as f64 / 1e6,
        s.at.len(),
        span.as_secs_f64(),
        bytes as f64 / 1e6 / span.as_secs_f64(),
        biggest / 1024,
        s.at.len() as f64 / span.as_secs_f64()
    );
    // What a tab switch costs before any pane is shown: one layout edit and the view it returns.
    let tab = |app: &App| {
        let v = app.view();
        let sp = &v.layout.spaces[0];
        sp.tabs[0].id.clone()
    };
    let first = tab(&app);
    let mut act = Vec::new();
    let mut view = Vec::new();
    for _ in 0..30 {
        let t = Instant::now();
        app.act(hq_desktop::terminals::app::Action::ShowTab { tab: first.clone() })
            .unwrap();
        act.push(t.elapsed());
        let t = Instant::now();
        app.view();
        view.push(t.elapsed());
    }
    act.sort();
    view.sort();
    println!(
        "tab switch (act): p50 {:.1} ms, max {:.1} ms; view: p50 {:.1} ms, max {:.1} ms",
        ms(act[15]),
        ms(*act.last().unwrap()),
        ms(view[15]),
        ms(*view.last().unwrap())
    );
    app.detach_all();
    stop.stop();
    let _ = thread.join();
}
