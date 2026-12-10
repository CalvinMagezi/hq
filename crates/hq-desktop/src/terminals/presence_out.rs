//! Writes who is in each space for `hq space` (see `hq_host::presence`): one note per space, made
//! from the window's own last look at its panes. Rewritten when something changed and now and then
//! while nothing does, so a reader can tell a stopped app from a quiet one.

use super::layout::{Layout, Space};
use crate::agents::{AgentView, Need};
use hq_host::presence::{self, PanePresence, Presence};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// How long a note that has not changed is left before it is written again, in seconds. Well
/// inside `presence::STALE_SECS`.
const REFRESH_SECS: i64 = 10;

pub struct PresenceOut {
    dir: PathBuf,
    /// What was last written for each space (without its time) and when.
    last: Mutex<BTreeMap<String, (String, i64)>>,
}

fn state_name(need: Need) -> &'static str {
    match need {
        Need::Blocked => "blocked",
        Need::Done => "done",
        Need::Working => "working",
        Need::Idle => "idle",
        Need::Unknown => "unknown",
        Need::Exited => "exited",
    }
}

/// What to say about one space now.
pub fn note_for(space: &Space, agents: &BTreeMap<String, AgentView>, now: i64) -> Presence {
    let mut panes = Vec::new();
    for tab in &space.tabs {
        for pane in tab.root.panes() {
            let live = agents.get(&pane.id);
            panes.push(PanePresence {
                pane: pane.id.clone(),
                tab: tab.id.clone(),
                cwd: live
                    .map(|a| a.cwd.clone())
                    .filter(|c| !c.is_empty())
                    .unwrap_or_else(|| pane.folder.to_string_lossy().into_owned()),
                agent: live.and_then(|a| a.agent.clone()),
                state: live.map_or("unknown", |a| state_name(a.need)).to_string(),
                since_secs: live.map_or(0, |a| a.since_secs),
                title: live.map(|a| a.title.clone()).unwrap_or_default(),
                asks: live.and_then(|a| a.asks.clone()),
            });
        }
    }
    Presence {
        space: space.id.clone(),
        name: space.title(),
        folder: space.folder.to_string_lossy().into_owned(),
        updated: now,
        panes,
    }
}

impl PresenceOut {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            last: Mutex::default(),
        }
    }

    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    /// Brings the notes up to date with `layout` and what the host knows of its panes. Failing to
    /// write is not an error worth showing: the notes are a convenience.
    pub fn update(&self, layout: &Layout, agents: &BTreeMap<String, AgentView>, now: i64) {
        let mut last = self.last.lock().unwrap();
        let keep: Vec<String> = layout.spaces.iter().map(|s| s.id.clone()).collect();
        if last.keys().any(|k| !keep.contains(k)) {
            presence::remove_except(&self.dir, &keep);
            last.retain(|k, _| keep.contains(k));
        }
        for space in &layout.spaces {
            let note = note_for(space, agents, now);
            let body = serde_json::to_string(&Presence {
                updated: 0,
                ..note.clone()
            })
            .unwrap_or_default();
            let fresh = last
                .get(&space.id)
                .is_some_and(|(b, at)| *b == body && now - at < REFRESH_SECS);
            if fresh {
                continue;
            }
            if presence::write(&self.dir, &note).is_ok() {
                last.insert(space.id.clone(), (body, now));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(name: &str, kind: Option<&str>, need: Need) -> AgentView {
        AgentView {
            asks: None,
            name: name.into(),
            agent: kind.map(str::to_string),
            need,
            title: "t".into(),
            cwd: "/w/a/src".into(),
            quiet_secs: 0,
            age_secs: 0,
            pid: None,
            since_secs: 30,
            meta: Default::default(),
        }
    }

    #[test]
    fn notes_follow_the_layout_and_are_not_rewritten_until_something_changes() {
        let dir = tempfile::tempdir().unwrap();
        let out = PresenceOut::new(dir.path().to_path_buf());
        let mut layout = Layout::default();
        let pane = layout.new_space("/w/a".into(), None, None).unwrap().id;
        let sid = layout.spaces[0].id.clone();
        let agents: BTreeMap<String, AgentView> =
            [(pane.clone(), agent(&pane, Some("claude"), Need::Working))].into();

        out.update(&layout, &agents, 100);
        let written = presence::read_all(dir.path());
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].space, sid);
        assert_eq!(written[0].panes[0].agent.as_deref(), Some("claude"));
        assert_eq!(written[0].panes[0].state, "working");
        assert_eq!(written[0].panes[0].cwd, "/w/a/src");
        assert_eq!(written[0].updated, 100);

        // Nothing changed and little time passed: the file is left as it was.
        out.update(&layout, &agents, 105);
        assert_eq!(presence::read_all(dir.path())[0].updated, 100);
        // A state change is written at once.
        let idle: BTreeMap<String, AgentView> =
            [(pane.clone(), agent(&pane, Some("claude"), Need::Idle))].into();
        out.update(&layout, &idle, 106);
        assert_eq!(presence::read_all(dir.path())[0].panes[0].state, "idle");
        // A quiet space is still refreshed now and then.
        out.update(&layout, &idle, 120);
        assert_eq!(presence::read_all(dir.path())[0].updated, 120);
        // A closed space loses its note.
        out.update(&Layout::default(), &BTreeMap::new(), 130);
        assert!(presence::read_all(dir.path()).is_empty());
    }
}
