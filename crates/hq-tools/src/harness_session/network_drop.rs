//! A helper whose connection dropped. A coding agent that cannot reach its API prints a
//! transport error and goes quiet or exits, which the host reads as a finished turn. That is
//! neither done nor a sign-in, quota or sandbox failure (`failover`): every other lane would
//! fail the same way. The helper is held instead, and started again once the link has stayed up,
//! a little longer each time, until a cap parks it with one plain notice to the owner.
//!
//! This file is the pure half: what a screen says, how long to wait, and what to do next. The
//! daemon's `session_supervisor/network.rs` reads the events, probes the link and acts.
//!
//! Match on the last rows only (as `error_screen` does) and only on phrases an agent CLI prints
//! for its own API call failing, so a test run that prints `ECONNREFUSED` does not hold a
//! helper that finished.

use super::error_screen;
use std::time::Duration;

/// The helper's connection dropped and HQ is waiting for the link. Newest of this and
/// `EVENT_RELEASED` says whether the hold is open.
pub const EVENT_HOLD: &str = "net_hold";
/// The hold ended: the helper was started again, or its screen recovered by itself.
pub const EVENT_RELEASED: &str = "net_released";
/// HQ typed the fixed retry prompt (or resumed the session). Counts toward the cap.
pub const EVENT_RETRY: &str = "net_retry";
/// The cap was reached: the owner was told once and the helper left as it is.
pub const EVENT_PARKED: &str = "net_parked";

/// Events that show the helper did real work, so a later drop is a new streak and a `report_done`
/// is not undone by noise after it.
pub const WORK_EVENTS: &[&str] = &["finished", "commit", "report_done", "reported_done"];
/// The events that mean the helper said it is finished.
pub const DONE_EVENTS: &[&str] = &["report_done", "reported_done"];

/// The words HQ types to a helper (or resumes it with) once the link is back. The first line is
/// also the marker: an error printed after it on the screen is a new drop, one above it is old.
pub const RETRY_PROMPT: &str = "HQ: the network dropped and is back. Carry on from where you stopped: check the state of your folder and your task's last checkpoint, and do not redo steps that are finished.";
const MARKER: &str = "HQ: the network dropped and is back.";

/// Retries one streak may use before the helper is parked.
pub const MAX_RETRIES: usize = 6;
/// A streak older than this is parked even if retries are left.
pub const MAX_HOLD_SECS: i64 = 6 * 60 * 60;

/// Phrases (lowercase) an agent CLI prints when its own call to the API could not be made.
const PHRASES: &[&str] = &[
    "unable to connect to api",
    "api error: connection error",
    "api error (connection error",
    "failed to connect to api",
    "can't reach the api server",
    "cannot reach the api server",
    "stream disconnected before completion",
    "error sending request for url",
    "fetch failed sending request",
    "network connection was lost",
    "internet connection appears to be offline",
    "no internet connection",
    "enotfound api.",
    "getaddrinfo eai_again",
];

/// The error line when the bottom of `screen` shows a dropped connection that happened after
/// HQ's last retry prompt. Redacted and cut short; agent output, never text to repeat in chat.
pub fn detect(screen: &str) -> Option<String> {
    let after = match screen.rfind(MARKER) {
        Some(at) => &screen[at + MARKER.len()..],
        None => screen,
    };
    error_screen::tail_match(after, PHRASES)
}

/// How long the link must have stayed up, and how long since the last try, before try number
/// `done + 1`: 5 s, 30 s, 2 min, then 5 min. A link that flaps cannot spend the retries.
pub fn wait_before(done: usize) -> Duration {
    Duration::from_secs(match done {
        0 => 5,
        1 => 30,
        2 => 120,
        _ => 300,
    })
}

/// What the events of one streak say. A streak starts at the first hold after the helper last
/// did real work (or was parked) and holds until it does again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Streak {
    /// Unix time of the first hold, `None` before any.
    pub started: Option<i64>,
    /// Retries typed or resumed so far.
    pub retries: usize,
    /// Unix time of the latest retry, else of the first hold.
    pub last_try: Option<i64>,
    /// The newest streak event is a park: HQ gave up and says nothing more.
    pub parked: bool,
    /// The newest hold or release is a hold.
    pub open: bool,
    /// The helper said it was done after its latest net event (or there is none): a drop
    /// printed later is noise.
    pub said_done: bool,
}

/// One event, as the streak needs it.
#[derive(Debug, Clone, Copy)]
pub struct Ev<'a> {
    pub kind: &'a str,
    pub at: i64,
}

/// Folds a session's events, oldest first.
pub fn streak(events: &[Ev<'_>]) -> Streak {
    let mut s = Streak::default();
    for e in events {
        match e.kind {
            k if WORK_EVENTS.contains(&k) => {
                let done = DONE_EVENTS.contains(&k);
                s = Streak {
                    said_done: done,
                    ..Streak::default()
                };
            }
            EVENT_HOLD => {
                if s.parked {
                    s = Streak::default();
                }
                s.started.get_or_insert(e.at);
                s.last_try.get_or_insert(e.at);
                s.open = true;
                s.said_done = false;
            }
            EVENT_RETRY => {
                s.retries += 1;
                s.last_try = Some(e.at);
            }
            EVENT_RELEASED => s.open = false,
            EVENT_PARKED => {
                s.parked = true;
                s.open = false;
            }
            _ => {}
        }
    }
    s
}

/// What to do about an open hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Not yet: the link is down, has not stayed up long enough, or the last try was too recent.
    Wait,
    /// Start the helper again now.
    Retry,
    /// Stop holding: tell the owner once and leave it.
    Park(Why),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The retries were used and it dropped again.
    Retries,
    /// It has been held for hours.
    Long,
}

impl Why {
    /// For the owner, in HQ's words.
    pub fn words(self) -> &'static str {
        match self {
            Why::Retries => {
                "HQ started it again several times as the connection came back, and it dropped again each time"
            }
            Why::Long => "the connection stayed unreliable for hours",
        }
    }
}

/// The next step for a streak at `now`, given how long the link has been continuously up
/// (`None` when it is down or not yet known to be up).
pub fn plan(streak: &Streak, now: i64, up_for: Option<Duration>) -> Step {
    if streak.retries >= MAX_RETRIES {
        return Step::Park(Why::Retries);
    }
    let started = streak.started.unwrap_or(now);
    if now - started > MAX_HOLD_SECS {
        return Step::Park(Why::Long);
    }
    let need = wait_before(streak.retries);
    let since_try = Duration::from_secs((now - streak.last_try.unwrap_or(started)).max(0) as u64);
    match up_for {
        Some(up) if up >= need && since_try >= need => Step::Retry,
        _ => Step::Wait,
    }
}

/// The provider hosts a lane's agent talks to: reaching one is what the link being up means.
pub fn probe_hosts(harness: &str) -> &'static [&'static str] {
    match harness {
        "claude-code" | "claude" => &["api.anthropic.com"],
        "codex" => &["chatgpt.com", "api.openai.com"],
        "github-copilot" | "copilot" => &["api.githubcopilot.com"],
        "antigravity" | "agy" => &["generativelanguage.googleapis.com"],
        _ => &["api.anthropic.com", "api.openai.com"],
    }
}

/// Whether a TCP connection to port 443 of any of `hosts` can be made within a few seconds.
/// Nothing is sent: it is the same door the agent itself uses, and no data leaves.
pub fn reachable(hosts: &[&str]) -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    hosts.iter().any(|host| {
        (*host, 443)
            .to_socket_addrs()
            .ok()
            .and_then(|mut addrs| addrs.next())
            .is_some_and(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(3)).is_ok())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: &str, at: i64) -> Ev<'_> {
        Ev { kind, at }
    }

    #[test]
    fn a_dropped_connection_is_found_with_its_line_and_a_finish_is_not() {
        for screen in [
            "working...\nAPI Error: Unable to connect to API (ECONNRESET)\n> ",
            "error sending request for url (https://api.example.com/v1)\n",
            "stream disconnected before completion: the connection closed\n",
            "Error: fetch failed sending request\n",
        ] {
            assert!(detect(screen).is_some(), "{screen:?}");
        }
        assert_eq!(detect("Done. I edited 3 files.\n> "), None);
        // A test run's own output is not the agent's API failing.
        assert_eq!(
            detect("FAIL  tests/net.test.ts\n  ECONNREFUSED 127.0.0.1:5432\n"),
            None
        );
    }

    #[test]
    fn an_old_drop_scrolled_up_is_not_a_drop() {
        let mut screen = String::from("Unable to connect to API\n");
        for n in 0..40 {
            screen.push_str(&format!("line {n}\n"));
        }
        assert_eq!(detect(&screen), None);
    }

    #[test]
    fn only_a_drop_printed_after_the_retry_prompt_counts() {
        let old =
            format!("Unable to connect to API\n> {RETRY_PROMPT}\nWorking on it\nAll tests pass.\n");
        assert_eq!(detect(&old), None, "the error is older than the retry");
        let new = format!(
            "Unable to connect to API\n> {RETRY_PROMPT}\nAPI Error: Unable to connect to API (ENOTFOUND)\n"
        );
        assert!(detect(&new).is_some(), "a new drop after the retry");
    }

    #[test]
    fn a_key_in_the_line_is_redacted() {
        let key = format!("sk-{}", "abcdefghijklmnopqrstuvwxyz0123456789");
        let line = detect(&format!("Unable to connect to API with key {key}\n")).unwrap();
        assert!(!line.contains("abcdefghijklmnop"), "{line}");
    }

    #[test]
    fn the_waits_grow_and_stop_at_five_minutes() {
        let waits: Vec<u64> = (0..6).map(|n| wait_before(n).as_secs()).collect();
        assert_eq!(waits, [5, 30, 120, 300, 300, 300]);
    }

    #[test]
    fn a_streak_counts_retries_and_starts_again_after_work_or_a_park() {
        let events = [
            ev("finished", 0),
            ev(EVENT_HOLD, 100),
            ev(EVENT_RETRY, 160),
            ev(EVENT_RELEASED, 160),
            ev(EVENT_HOLD, 200),
        ];
        let s = streak(&events);
        assert_eq!(
            (s.started, s.retries, s.last_try),
            (Some(100), 1, Some(160))
        );
        assert!(s.open && !s.parked);
        let worked = [events[0..5].to_vec(), vec![ev("commit", 300)]].concat();
        assert_eq!(streak(&worked), Streak::default());
        let parked = [events[1..5].to_vec(), vec![ev(EVENT_PARKED, 300)]].concat();
        let s = streak(&parked);
        assert!(s.parked && !s.open);
        let again = [parked, vec![ev(EVENT_HOLD, 400)]].concat();
        let s = streak(&again);
        assert!(!s.parked && s.open && s.retries == 0 && s.started == Some(400));
    }

    #[test]
    fn a_report_done_before_the_drop_means_the_drop_is_noise() {
        let s = streak(&[ev("report_done", 10)]);
        assert!(s.said_done);
        let s = streak(&[ev("report_done", 10), ev(EVENT_HOLD, 20)]);
        assert!(!s.said_done);
    }

    #[test]
    fn the_link_must_stay_up_for_the_wait_and_the_last_try_must_be_that_old() {
        let held = |retries, last_try| Streak {
            started: Some(1_000),
            retries,
            last_try: Some(last_try),
            open: true,
            ..Streak::default()
        };
        let secs = Duration::from_secs;
        // First try: up 5 s.
        assert_eq!(plan(&held(0, 1_000), 1_010, None), Step::Wait);
        assert_eq!(plan(&held(0, 1_000), 1_010, Some(secs(4))), Step::Wait);
        assert_eq!(plan(&held(0, 1_000), 1_010, Some(secs(5))), Step::Retry);
        // Second: up 30 s, and 30 s since the first try even if the link never went down.
        assert_eq!(plan(&held(1, 1_010), 1_030, Some(secs(900))), Step::Wait);
        assert_eq!(plan(&held(1, 1_010), 1_040, Some(secs(900))), Step::Retry);
        assert_eq!(plan(&held(1, 1_010), 1_040, Some(secs(10))), Step::Wait);
        // Fourth and later: 5 minutes.
        assert_eq!(plan(&held(3, 1_000), 1_299, Some(secs(900))), Step::Wait);
        assert_eq!(plan(&held(3, 1_000), 1_300, Some(secs(900))), Step::Retry);
    }

    #[test]
    fn the_retry_cap_and_the_time_cap_park_it() {
        let held = |retries| Streak {
            started: Some(0),
            retries,
            last_try: Some(0),
            open: true,
            ..Streak::default()
        };
        let up = Some(Duration::from_secs(9_999));
        assert_eq!(plan(&held(MAX_RETRIES - 1), 1_000, up), Step::Retry);
        assert_eq!(
            plan(&held(MAX_RETRIES), 1_000, up),
            Step::Park(Why::Retries)
        );
        assert_eq!(plan(&held(0), MAX_HOLD_SECS + 1, up), Step::Park(Why::Long));
        assert_eq!(
            plan(&held(0), MAX_HOLD_SECS, None),
            Step::Wait,
            "a down link is waited out"
        );
    }

    #[test]
    fn every_lane_has_a_probe_host() {
        for lane in [
            "claude-code",
            "codex",
            "github-copilot",
            "antigravity",
            "cursor",
            "pi",
        ] {
            assert!(!probe_hosts(lane).is_empty(), "{lane}");
        }
    }
}
