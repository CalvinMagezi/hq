//! A check-in with nothing new says nothing and costs no model turn.
//!
//! A check-in is HQ's "look at this session again" on a timer. When the session shows exactly
//! what it showed the last time HQ looked (a wake or a driver turn), a turn would read the same
//! logs and answer "left it working", about 70 KB of context for no news. The fingerprint here
//! is what the session itself did: its agent status, the tool lines on its screen, events other
//! than HQ's own, the task's status and any pending wake. HQ's own instructions are left out, so
//! a nudge does not make the next check-in look like news by itself: the session answering it
//! shows up as tool activity.
//!
//! A stuck session is still noticed without this: the supervisor writes a `stalled` wake for a
//! silent screen and a `blocked` wake for a prompt, and the guards in `driver_guard` run before
//! this check. The map lives in memory, so the first check-in after a restart runs a turn.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{LazyLock, Mutex};

use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
use hq_db::tasks::Task;

use crate::WsState;

static LAST_LOOK: LazyLock<Mutex<HashMap<String, u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Most sessions kept; a longer map drops everything (the cost is one extra turn each).
const MAX_TRACKED: usize = 2_000;

/// Events read to find what the session did since the last look.
const EVENT_WINDOW: usize = 200;

fn fingerprint(state: &WsState, row: &HarnessSessionRow, task: Option<&Task>) -> u64 {
    let mut h = DefaultHasher::new();
    row.last_agent_status.hash(&mut h);
    row.status.hash(&mut h);
    row.pm_wake.hash(&mut h);
    row.drive.hash(&mut h);
    if let Some(t) = task {
        t.status.hash(&mut h);
        t.updated_at.hash(&mut h);
    }
    let screen = state
        .db
        .with_conn(|c| registry::last_snapshot(c, &row.id))
        .ok()
        .flatten()
        .unwrap_or_default();
    super::tool_activity(&screen).hash(&mut h);
    let events = state
        .db
        .with_conn(|c| registry::list_events(c, &row.id, EVENT_WINDOW))
        .unwrap_or_default();
    let theirs: Vec<_> = events
        .iter()
        .filter(|e| e.actor != registry::ACTOR_HQ && e.actor != registry::ACTOR_GUARD)
        .collect();
    theirs.len().hash(&mut h);
    if let Some(last) = theirs.last() {
        (&last.kind, &last.detail, &last.created_at).hash(&mut h);
    }
    h.finish()
}

fn put(session: &str, value: u64) {
    let mut map = LAST_LOOK.lock().unwrap_or_else(|e| e.into_inner());
    if map.len() >= MAX_TRACKED && !map.contains_key(session) {
        map.clear();
    }
    map.insert(session.to_string(), value);
}

/// Note what the session shows now, as the state HQ last looked at.
pub(super) fn remember(state: &WsState, row: &HarnessSessionRow, task: Option<&Task>) {
    put(&row.id, fingerprint(state, row, task));
}

/// Whether the session shows what it showed at HQ's last look, and so a check-in has nothing to
/// say. Remembers the current state either way. A session never looked at is not quiet.
pub(super) fn nothing_new(state: &WsState, row: &HarnessSessionRow, task: Option<&Task>) -> bool {
    let now = fingerprint(state, row, task);
    let before = LAST_LOOK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&row.id)
        .copied();
    put(&row.id, now);
    before == Some(now)
}
