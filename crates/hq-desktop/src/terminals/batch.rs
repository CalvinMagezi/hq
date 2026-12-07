//! Output reaches the window as one event per chunk the shell wrote, which under a flood (a build,
//! a long diff, an agent printing a file) is thousands a second, each crossing into the web view.
//! This joins what arrives close together into fewer, larger events, without making a single key
//! wait: small output (an echo, a prompt) goes out at once, and only a pane that has already sent
//! `QUICK` bytes within `EVERY` has the rest of that window held to be sent together.

use super::session::{PaneEvent, Sink};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

/// How long a burst is held before it is sent on. About two frames at 120 Hz.
const EVERY: Duration = Duration::from_millis(8);
/// What a pane may send within one window before the rest is held. A typed key and its echo, or a
/// redrawn prompt, are far under this.
const QUICK: usize = 4096;
/// A burst this big is sent at once, so the page is never handed more than it can take in a piece.
const MOST: usize = 192 * 1024;

struct Pending {
    bytes: Vec<u8>,
    /// When the current window began, and how much was sent in it.
    began: Instant,
    sent: usize,
}

struct Batcher {
    inner: Sink,
    panes: Mutex<HashMap<String, Pending>>,
    wake: Condvar,
}

/// A sink that passes everything to `inner`, joining bursts of output. Order is kept: anything
/// else a pane says goes after the output before it.
pub fn batched(inner: Sink) -> Sink {
    let batcher = Arc::new(Batcher {
        inner,
        panes: Mutex::default(),
        wake: Condvar::new(),
    });
    let weak = Arc::downgrade(&batcher);
    std::thread::spawn(move || flusher(weak));
    Arc::new(move |pane, event| batcher.push(pane, event))
}

impl Batcher {
    fn push(&self, pane: &str, event: PaneEvent) {
        let mut panes = self.panes.lock().unwrap();
        let entry = panes.entry(pane.to_string()).or_insert_with(|| Pending {
            bytes: Vec::new(),
            began: Instant::now(),
            sent: 0,
        });
        match event {
            PaneEvent::Out { bytes } => {
                if entry.began.elapsed() >= EVERY {
                    entry.began = Instant::now();
                    entry.sent = 0;
                }
                if entry.bytes.is_empty() && entry.sent + bytes.len() <= QUICK {
                    entry.sent += bytes.len();
                    (self.inner)(pane, PaneEvent::Out { bytes });
                    return;
                }
                entry.bytes.extend_from_slice(&bytes);
                if entry.bytes.len() >= MOST {
                    self.send(pane, entry);
                } else {
                    self.wake.notify_one();
                }
            }
            other => {
                self.send(pane, entry);
                (self.inner)(pane, other);
            }
        }
    }

    /// Sends what is held for a pane. Called with the lock held, so a later event cannot pass it.
    fn send(&self, pane: &str, entry: &mut Pending) {
        if !entry.bytes.is_empty() {
            let bytes = std::mem::take(&mut entry.bytes);
            entry.began = Instant::now();
            entry.sent = bytes.len();
            (self.inner)(pane, PaneEvent::Out { bytes });
        }
    }
}

fn flusher(weak: Weak<Batcher>) {
    loop {
        let Some(batcher) = weak.upgrade() else {
            return;
        };
        let mut panes = batcher.panes.lock().unwrap();
        let now = Instant::now();
        let mut next: Option<Duration> = None;
        for (pane, entry) in panes.iter_mut() {
            if entry.bytes.is_empty() {
                continue;
            }
            let due = entry.began + EVERY;
            if due <= now {
                batcher.send(pane, entry);
            } else {
                let left = due - now;
                next = Some(next.map_or(left, |n| n.min(left)));
            }
        }
        // Nothing held: sleep until something is, but look up now and then, so the thread ends
        // when the sink is gone.
        let wait = next.unwrap_or(Duration::from_secs(2));
        let _ = batcher.wake.wait_timeout(panes, wait).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Log = Arc<Mutex<Vec<(String, String)>>>;

    fn sink() -> (Sink, Log) {
        let log: Log = Arc::default();
        let l = log.clone();
        let sink: Sink = Arc::new(move |pane, event| {
            let what = match event {
                PaneEvent::Out { bytes } => String::from_utf8(bytes).unwrap(),
                PaneEvent::Exit { code } => format!("<exit {code}>"),
                _ => "<other>".to_string(),
            };
            l.lock().unwrap().push((pane.to_string(), what));
        });
        (sink, log)
    }

    fn out(s: &str) -> PaneEvent {
        PaneEvent::Out {
            bytes: s.as_bytes().to_vec(),
        }
    }

    #[test]
    fn small_output_goes_out_at_once_however_often_it_comes() {
        let (sink, log) = sink();
        let b = batched(sink);
        for key in ["a", "b", "c"] {
            b("t1", out(key));
        }
        let seen: Vec<String> = log.lock().unwrap().iter().map(|e| e.1.clone()).collect();
        assert_eq!(seen, ["a", "b", "c"]);
    }

    #[test]
    fn a_burst_after_that_is_joined_and_sent_in_order() {
        let (sink, log) = sink();
        let b = batched(sink);
        let chunk = "x".repeat(QUICK);
        for part in ["a", &chunk, "b", "c"] {
            b("t1", out(part));
        }
        std::thread::sleep(Duration::from_millis(60));
        let log = log.lock().unwrap();
        assert_eq!(log[0].1, "a");
        assert_eq!(log[1].1, format!("{chunk}bc"));
        assert_eq!(log.len(), 2);
    }

    #[test]
    fn something_else_a_pane_says_waits_for_the_output_before_it() {
        let (sink, log) = sink();
        let b = batched(sink);
        let chunk = "x".repeat(QUICK);
        b("t1", out(&chunk));
        b("t1", out("b"));
        b("t1", PaneEvent::Exit { code: 0 });
        let seen: Vec<String> = log.lock().unwrap().iter().map(|e| e.1.clone()).collect();
        assert_eq!(seen, [chunk, "b".to_string(), "<exit 0>".to_string()]);
    }

    #[test]
    fn panes_do_not_hold_each_other_up() {
        let (sink, log) = sink();
        let b = batched(sink);
        b("t1", out(&"z".repeat(QUICK)));
        b("t1", out("b"));
        b("t2", out("x"));
        let log = log.lock().unwrap();
        assert!(log.contains(&("t2".into(), "x".into())));
    }

    #[test]
    fn a_big_burst_is_sent_without_waiting() {
        let (sink, log) = sink();
        let b = batched(sink);
        b("t1", out(&"a".repeat(QUICK)));
        b("t1", out(&"z".repeat(MOST)));
        let log = log.lock().unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!(log[1].1.len(), MOST);
    }
}
