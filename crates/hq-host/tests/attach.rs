//! A live view of a pane over the control socket: first paint, typing, resize, exit and a viewer
//! that stops reading.
#![cfg(unix)]

use hq_host::attach::{KIND_CLOSE, KIND_EXIT, KIND_OUT, KIND_SCREEN, KIND_SCROLLBACK};
use hq_host::{AttachReader, Client, Host, Server};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);

struct Running {
    dir: tempfile::TempDir,
    stop: hq_host::StopHandle,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Running {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::bind(&dir.path().join("run"), Arc::new(Host::new())).unwrap();
        let stop = server.stop_handle();
        let thread = std::thread::spawn(move || server.serve());
        Self {
            dir,
            stop,
            thread: Some(thread),
        }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dir.path().join("run")).unwrap()
    }

    fn spawn(&self, name: &str, script: &str, rows: u16, cols: u16) -> Client {
        let mut c = self.client();
        c.call(
            "agent.spawn",
            json!({
                "name": name,
                "argv": ["sh", "-c", script],
                "cwd": std::env::temp_dir(),
                "rows": rows,
                "cols": cols,
            }),
        )
        .unwrap();
        c
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Frames until one of `kind` arrives whose text contains `want`; everything seen on the way is kept.
fn until(reader: &mut AttachReader, kind: u8, want: &str) -> String {
    reader.set_timeout(Some(WAIT));
    let deadline = Instant::now() + WAIT;
    let mut seen = String::new();
    loop {
        let (k, payload) = reader
            .next_frame()
            .unwrap()
            .unwrap_or_else(|| panic!("stream ended before {want:?}; saw {seen:?}"));
        seen.push_str(&text(&payload));
        if k == kind && seen.contains(want) {
            return seen;
        }
        assert!(
            Instant::now() < deadline,
            "never saw {want:?}; saw {seen:?}"
        );
    }
}

#[test]
fn a_viewer_types_and_sees_the_echo() {
    let host = Running::start();
    let _owner = host.spawn("cat1", "cat", 24, 80);
    let view = host.client().attach("cat1", Some((24, 80)), None).unwrap();
    assert_eq!((view.rows, view.cols), (24, 80));
    let (mut reader, mut writer) = view.split();
    // The paint comes first: scrollback (empty here), then the screen.
    let (k, _) = reader.next_frame().unwrap().unwrap();
    assert_eq!(k, KIND_SCROLLBACK);
    let (k, payload) = reader.next_frame().unwrap().unwrap();
    assert_eq!(k, KIND_SCREEN);
    assert_eq!(u16::from_le_bytes([payload[0], payload[1]]), 24);
    assert_eq!(u16::from_le_bytes([payload[2], payload[3]]), 80);
    writer.input(b"hello from the window\n").unwrap();
    until(&mut reader, KIND_OUT, "hello from the window");
}

#[test]
fn what_was_already_on_screen_is_in_the_first_paint() {
    let host = Running::start();
    let mut owner = host.spawn("early", "printf 'before you came\\n'; sleep 30", 24, 80);
    let deadline = Instant::now() + WAIT;
    loop {
        let t = owner
            .call(
                "agent.read",
                json!({ "name": "early", "source": "visible" }),
            )
            .unwrap()["text"]
            .as_str()
            .unwrap()
            .to_string();
        if t.contains("before you came") {
            break;
        }
        assert!(Instant::now() < deadline, "the pane never printed");
        std::thread::sleep(Duration::from_millis(50));
    }
    let (mut reader, _w) = host.client().attach("early", None, None).unwrap().split();
    until(&mut reader, KIND_SCREEN, "before you came");
    owner
        .call("agent.kill", json!({ "name": "early" }))
        .unwrap();
}

#[test]
fn scrollback_arrives_before_the_screen_and_in_order() {
    let host = Running::start();
    let mut owner = host.spawn(
        "long",
        "i=1; while [ $i -le 60 ]; do echo row$i; i=$((i+1)); done; echo finished; sleep 30",
        10,
        40,
    );
    let deadline = Instant::now() + WAIT;
    while !owner
        .call("agent.read", json!({ "name": "long", "source": "visible" }))
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .contains("finished")
    {
        assert!(Instant::now() < deadline, "the pane never finished");
        std::thread::sleep(Duration::from_millis(50));
    }
    let (mut reader, _w) = host
        .client()
        .attach("long", None, Some(500))
        .unwrap()
        .split();
    reader.set_timeout(Some(WAIT));
    let (k, scrollback) = reader.next_frame().unwrap().unwrap();
    assert_eq!(k, KIND_SCROLLBACK);
    let scrollback = text(&scrollback);
    let at = |needle: &str| {
        scrollback
            .find(needle)
            .unwrap_or_else(|| panic!("{needle} missing from {scrollback:?}"))
    };
    assert!(at("row1\x1b") < at("row2\x1b") && at("row2\x1b") < at("row30\x1b"));
    assert!(scrollback.contains("\r\n"));
    // The screen holds the newest rows, not the ones above it.
    let (k, screen) = reader.next_frame().unwrap().unwrap();
    assert_eq!(k, KIND_SCREEN);
    let screen = text(&screen);
    assert!(screen.contains("finished"));
    assert!(!screen.contains("row1\x1b") && !screen.contains("row2 "));
    owner.call("agent.kill", json!({ "name": "long" })).unwrap();
}

#[test]
fn the_window_resizes_the_pane() {
    let host = Running::start();
    let mut owner = host.spawn("size", "sleep 30", 24, 80);
    let (_r, mut writer) = host
        .client()
        .attach("size", Some((24, 80)), None)
        .unwrap()
        .split();
    writer.resize(30, 100).unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        let info = owner.call("agent.get", json!({ "name": "size" })).unwrap();
        if info["rows"] == 30 && info["cols"] == 100 {
            break;
        }
        assert!(Instant::now() < deadline, "never resized: {info}");
        std::thread::sleep(Duration::from_millis(50));
    }
    owner.call("agent.kill", json!({ "name": "size" })).unwrap();
}

/// A shell that prints and ends at once, viewed at the moment it ends: what it printed is shown
/// whichever side of the exit the viewer arrives on. Attaching used to be slow enough to hide a
/// gap where the exit was seen before the output queued after the paint.
#[test]
fn a_process_that_prints_and_ends_at_once_still_shows_what_it_printed() {
    let host = Running::start();
    for i in 0..40 {
        let name = format!("blip-{i}");
        let _owner = host.spawn(&name, &format!("echo marker-{i}"), 24, 80);
        // A pane that has already ended refuses the view (the app then reads its screen instead).
        let Ok(attach) = host.client().attach(&name, None, None) else {
            continue;
        };
        let (mut reader, _w) = attach.split();
        reader.set_timeout(Some(WAIT));
        let mut seen = String::new();
        while let Some((k, p)) = reader.next_frame().unwrap() {
            if k != KIND_CLOSE && k != KIND_EXIT {
                seen.push_str(&text(&p));
            }
            if k == KIND_CLOSE {
                break;
            }
        }
        assert!(
            seen.contains(&format!("marker-{i}")),
            "run {i} showed {seen:?}"
        );
    }
}

#[test]
fn an_ending_process_sends_its_exit_code_then_closes() {
    let host = Running::start();
    let _owner = host.spawn("short", "sleep 0.5; exit 3", 24, 80);
    let (mut reader, _w) = host.client().attach("short", None, None).unwrap().split();
    reader.set_timeout(Some(WAIT));
    let mut exit = None;
    while let Some((k, p)) = reader.next_frame().unwrap() {
        if k == KIND_EXIT {
            exit = Some(u32::from_le_bytes([p[0], p[1], p[2], p[3]]));
        }
        if k == KIND_CLOSE {
            break;
        }
    }
    assert_eq!(exit, Some(3));
}

#[test]
fn a_viewer_that_stops_reading_is_cut_loose_and_the_pane_carries_on() {
    let host = Running::start();
    let mut owner = host.spawn(
        "flood",
        "dd if=/dev/zero bs=1048576 count=24 2>/dev/null | tr '\\0' x; echo flood-finished; sleep 30",
        24,
        80,
    );
    // Attached, and then never read from.
    let _stuck = host.client().attach("flood", None, None).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let t = owner
            .call(
                "agent.read",
                json!({ "name": "flood", "source": "visible" }),
            )
            .unwrap()["text"]
            .as_str()
            .unwrap()
            .to_string();
        if t.contains("flood-finished") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the stuck viewer held the pane back"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    owner
        .call("agent.kill", json!({ "name": "flood" }))
        .unwrap();
}

#[test]
fn attaching_to_nothing_is_an_error() {
    let host = Running::start();
    let err = host.client().attach("nobody", None, None).err().unwrap();
    assert_eq!(err.code(), Some("agent_not_found"), "{err}");
}
