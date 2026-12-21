//! Which of HQ's own chat turns are running in this process and what they are doing.
//! It holds a fixed activity word only, never chat text, tool names or arguments.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;

use crate::types::SessionEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Activity {
    Thinking,
    Reading,
    Searching,
    Writing,
    Running,
    Delegating,
    WaitingApproval,
}

/// Checked in this order against the tool's name; the first match wins.
const TOOL_WORDS: &[(&[&str], Activity)] = &[
    (
        &[
            "spawn", "subagent", "delegate", "handoff", "call_", "hq_ask",
        ],
        Activity::Delegating,
    ),
    (
        &["search", "find", "grep", "discover", "recall"],
        Activity::Searching,
    ),
    (
        &[
            "read", "list", "get", "fetch", "outline", "status", "logs", "diff",
        ],
        Activity::Reading,
    ),
    (
        &[
            "write", "edit", "patch", "create", "update", "delete", "move", "save", "add", "send",
        ],
        Activity::Writing,
    ),
];
/// A gateway call names the tool it wraps in its `tool` argument.
const GATEWAY_TOOLS: [&str; 3] = ["hq_call", "hq_read", "hq_write"];

/// Where the desktop app writes its space notes and claims (`HQ_PRESENCE_DIR` overrides it, as for
/// `hq space`).
pub fn space_notes_dir() -> std::path::PathBuf {
    match std::env::var_os("HQ_PRESENCE_DIR") {
        Some(dir) if !dir.is_empty() => dir.into(),
        _ => crate::config::HqConfig::hq_dir()
            .join("desktop")
            .join("presence"),
    }
}

pub fn activity_for_tool(tool: &str, arguments: &Value) -> Activity {
    let name = match arguments.get("tool").and_then(Value::as_str) {
        Some(inner) if GATEWAY_TOOLS.contains(&tool) => inner,
        _ => tool,
    }
    .to_ascii_lowercase();
    TOOL_WORDS
        .iter()
        .find(|(parts, _)| parts.iter().any(|p| name.contains(p)))
        .map_or(Activity::Running, |(_, activity)| *activity)
}

#[derive(Debug, Clone, Copy)]
struct Turn {
    since: DateTime<Utc>,
    activity: Activity,
    changed: u64,
}

/// How many activity changes are kept for a poller that slept through them.
const RECENT_KEPT: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Recent {
    pub activity: Activity,
    #[serde(serialize_with = "to_the_second")]
    pub at: DateTime<Utc>,
}

fn to_the_second<S: serde::Serializer>(at: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

#[derive(Default)]
struct State {
    turns: BTreeMap<u64, Turn>,
    recent: VecDeque<Recent>,
    clock: u64,
}

impl State {
    fn note(&mut self, activity: Activity) {
        if self.recent.len() == RECENT_KEPT {
            self.recent.pop_front();
        }
        let at = Utc::now();
        self.recent.push_back(Recent { activity, at });
    }
}

/// The running turns: since the oldest one began, doing what the latest to change is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    pub since: DateTime<Utc>,
    pub activity: Activity,
}

#[derive(Clone, Default)]
pub struct Turns(Arc<Mutex<State>>);

static GLOBAL: LazyLock<Turns> = LazyLock::new(Turns::default);

impl Turns {
    pub fn global() -> &'static Turns {
        &GLOBAL
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The turn counts as running until the guard is dropped.
    pub fn begin(&self) -> TurnGuard {
        let mut state = self.state();
        state.clock += 1;
        let id = state.clock;
        let turn = Turn {
            since: Utc::now(),
            activity: Activity::Thinking,
            changed: id,
        };
        state.turns.insert(id, turn);
        state.note(Activity::Thinking);
        TurnGuard {
            turns: self.clone(),
            id,
        }
    }

    /// The last activity changes of any turn within `window` of `now`, oldest first. They outlast
    /// their turn, so a tool call that began and ended between two polls is still seen.
    pub fn recent(&self, now: DateTime<Utc>, window: TimeDelta) -> Vec<Recent> {
        let state = self.state();
        let kept = state.recent.iter().filter(|r| now - r.at <= window);
        kept.copied().collect()
    }

    pub fn snapshot(&self) -> Option<Snapshot> {
        let state = self.state();
        let since = state.turns.values().map(|t| t.since).min()?;
        let latest = state.turns.values().max_by_key(|t| t.changed)?;
        Some(Snapshot {
            since,
            activity: latest.activity,
        })
    }
}

pub struct TurnGuard {
    turns: Turns,
    id: u64,
}

impl TurnGuard {
    /// A handle an event sink can keep; it does nothing once the turn has ended.
    pub fn observer(&self) -> impl Fn(SessionEvent) + Send + Sync + 'static {
        let (turns, id) = (self.turns.clone(), self.id);
        move |event| {
            let activity = match &event {
                SessionEvent::ToolStart {
                    tool_name,
                    arguments,
                    ..
                } => activity_for_tool(tool_name, arguments),
                SessionEvent::ToolPreparing { tool_name, .. } => {
                    activity_for_tool(tool_name, &Value::Null)
                }
                SessionEvent::ToolEnd { .. }
                | SessionEvent::Reasoning(_)
                | SessionEvent::TextDelta(_) => Activity::Thinking,
                _ => return,
            };
            let mut state = turns.state();
            state.clock += 1;
            let changed = state.clock;
            if let Some(turn) = state.turns.get_mut(&id)
                && turn.activity != activity
            {
                turn.activity = activity;
                turn.changed = changed;
                state.note(activity);
            }
        }
    }
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        self.turns.state().turns.remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn start(tool: &str) -> SessionEvent {
        SessionEvent::ToolStart {
            tool_name: tool.into(),
            tool_call_id: "1".into(),
            arguments: json!({}),
        }
    }

    #[test]
    fn a_turn_is_listed_while_its_guard_lives_and_follows_its_events() {
        let turns = Turns::default();
        assert_eq!(turns.snapshot(), None);
        let first = turns.begin();
        let second = turns.begin();
        first.observer()(start("vault_search"));
        assert_eq!(turns.snapshot().unwrap().activity, Activity::Searching);
        drop(first);
        assert_eq!(turns.snapshot().unwrap().activity, Activity::Thinking);
        drop(second);
        assert_eq!(turns.snapshot(), None);
    }

    #[test]
    fn recent_activity_outlasts_its_turn_and_stays_short() {
        let turns = Turns::default();
        let turn = turns.begin();
        let see = turn.observer();
        see(start("vault_search"));
        see(start("vault_search"));
        see(start("vault_read"));
        drop(turn);
        let window = TimeDelta::seconds(60);
        let words = |list: Vec<Recent>| list.iter().map(|r| r.activity).collect::<Vec<_>>();
        assert_eq!(
            words(turns.recent(Utc::now(), window)),
            [Activity::Thinking, Activity::Searching, Activity::Reading]
        );
        assert!(turns.recent(Utc::now() + window * 2, window).is_empty());
        for _ in 0..RECENT_KEPT {
            turns.begin();
        }
        assert_eq!(turns.recent(Utc::now(), window).len(), RECENT_KEPT);
    }

    #[test]
    fn tool_names_become_fixed_words() {
        for (tool, word) in [
            ("harness_session_spawn", Activity::Delegating),
            ("web_search", Activity::Searching),
            ("vault_read", Activity::Reading),
            ("vault_write_note", Activity::Writing),
            ("bash", Activity::Running),
        ] {
            assert_eq!(activity_for_tool(tool, &json!({})), word, "{tool}");
        }
        let wrapped = json!({"tool": "vault_read"});
        assert_eq!(activity_for_tool("hq_call", &wrapped), Activity::Reading);
    }
}
