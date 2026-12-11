//! Whether each computer HQ can use is here, awake, asleep or offline, for the Workbench hosts
//! list and the desktop Building window. "Reachable" alone cannot tell a laptop with its lid shut
//! from a machine that was switched off a month ago; a person reacts differently to each.
//!
//! The last time a computer answered comes from two places: an in-memory map filled each time
//! the hosts list reaches one (cheap, and exact for the running server), and the bridge's own
//! `last_seen_at` for a paired machine (survives a restart, so a laptop that slept before the
//! server came up is still "asleep" and not "offline").

use hq_core::config::{LOCAL_HOST, NATIVE_HOST};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// A computer that did not answer is "asleep" when it was seen this recently, "offline" after.
/// Twelve hours covers a laptop closed overnight without calling a week-old absence asleep.
pub(crate) const ASLEEP_WINDOW_SECS: i64 = 12 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostState {
    Here,
    Awake,
    Asleep,
    Offline,
}

impl HostState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            HostState::Here => "here",
            HostState::Awake => "awake",
            HostState::Asleep => "asleep",
            HostState::Offline => "offline",
        }
    }
}

/// The one place the four states are decided. `last_seen` is unix seconds, `None` when never seen.
pub(crate) fn classify(
    is_here: bool,
    answered: bool,
    last_seen: Option<i64>,
    now: i64,
) -> HostState {
    if is_here {
        return HostState::Here;
    }
    if answered {
        return HostState::Awake;
    }
    match last_seen {
        Some(seen) if now.saturating_sub(seen) <= ASLEEP_WINDOW_SECS => HostState::Asleep,
        _ => HostState::Offline,
    }
}

fn is_this_machine(name: &str) -> bool {
    name == NATIVE_HOST || name == LOCAL_HOST
}

fn answered_at() -> &'static Mutex<HashMap<String, i64>> {
    static MAP: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// Notes that `name` answered at `now`, and returns the newest of that and `paired_seen`.
fn remember(name: &str, answered: bool, paired_seen: Option<i64>, now: i64) -> Option<i64> {
    let mut map = answered_at().lock().unwrap_or_else(|p| p.into_inner());
    if answered {
        map.insert(name.to_string(), now);
    }
    map.get(name).copied().max(paired_seen)
}

/// Adds `state` and `last_seen` to one host row, keeping every field it already has.
pub(crate) fn annotate(row: &mut Value, paired_seen: Option<i64>, now: i64) {
    let Some(name) = row["host"].as_str().map(str::to_string) else {
        return;
    };
    let answered = row["reachable"].as_bool().unwrap_or(false);
    let seen = remember(&name, answered, paired_seen, now);
    let state = classify(is_this_machine(&name), answered, seen, now);
    row["state"] = json!(state.as_str());
    row["last_seen"] = json!(seen);
}

/// Each paired machine's bridge `last_seen_at`, by the name it was paired under.
pub(crate) fn paired_last_seen(db: &hq_db::Database) -> HashMap<String, i64> {
    let setups = hq_db::bridge_setup::list(db).unwrap_or_default();
    let peers = hq_db::bridge::list(db, false).unwrap_or_default();
    setups
        .into_iter()
        .filter_map(|s| {
            let seen = peers.iter().find(|p| p.id == s.peer_id)?.last_seen_at?;
            Some((s.peer_name, seen))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    #[test]
    fn this_machine_is_here_whatever_else_is_true() {
        assert_eq!(classify(true, false, None, NOW), HostState::Here);
        assert_eq!(classify(true, true, Some(NOW), NOW), HostState::Here);
    }

    #[test]
    fn a_computer_that_answers_is_awake() {
        assert_eq!(classify(false, true, None, NOW), HostState::Awake);
    }

    #[test]
    fn a_silent_computer_seen_lately_is_asleep() {
        assert_eq!(
            classify(false, false, Some(NOW - 60), NOW),
            HostState::Asleep
        );
    }

    #[test]
    fn the_window_edge_is_still_asleep_and_one_second_past_is_offline() {
        let at_edge = NOW - ASLEEP_WINDOW_SECS;
        assert_eq!(
            classify(false, false, Some(at_edge), NOW),
            HostState::Asleep
        );
        assert_eq!(
            classify(false, false, Some(at_edge - 1), NOW),
            HostState::Offline
        );
    }

    #[test]
    fn a_computer_never_seen_is_offline() {
        assert_eq!(classify(false, false, None, NOW), HostState::Offline);
    }

    #[test]
    fn annotating_keeps_the_fields_and_remembers_when_it_answered() {
        let mut up = json!({ "host": "state-test-laptop", "reachable": true, "extra": 1 });
        annotate(&mut up, None, NOW);
        assert_eq!(up["state"], "awake");
        assert_eq!(up["last_seen"], NOW);
        assert_eq!(up["extra"], 1);

        let mut down = json!({ "host": "state-test-laptop", "reachable": false });
        annotate(&mut down, None, NOW + 3 * 3600);
        assert_eq!(down["state"], "asleep");
        assert_eq!(down["last_seen"], NOW);
    }

    #[test]
    fn a_paired_machine_not_answered_since_a_restart_uses_the_bridge_time() {
        let mut row = json!({ "host": "state-test-paired", "reachable": false });
        annotate(&mut row, Some(NOW - 3600), NOW);
        assert_eq!(row["state"], "asleep");
        assert_eq!(row["last_seen"], NOW - 3600);
    }
}
