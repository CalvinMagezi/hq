//! Writes who is in each space for `hq space` (see `hq_host::presence`): one note per space, made
//! from the window's own last look at its panes. Rewritten when something changed and now and then
//! while nothing does, so a reader can tell a stopped app from a quiet one.

use super::layout::{Layout, Space};
use super::unhooked::{self, UnhookedTracker};
use crate::agents::{AgentView, Need};
use hq_host::presence::{self, PanePresence, Presence};
use hq_host::space_events::{self, Event};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// How long a note that has not changed is left before it is written again, in seconds. Well
/// inside `presence::STALE_SECS`.
const REFRESH_SECS: i64 = 10;

#[derive(Default)]
struct State {
    /// What was last written for each space (without its time) and when.
    last: BTreeMap<String, (String, i64)>,
    /// Canonical git common-dir per space folder, cached so we never shell out twice per folder.
    repo_cache: BTreeMap<PathBuf, Option<String>>,
    /// Agent panes last observed per space (`space_id -> (pane_id -> agent_kind)`).
    seen: BTreeMap<String, BTreeMap<String, String>>,
    /// Scope key last used for each space, for cleanup and cross-space leave notices.
    scope_keys: BTreeMap<String, String>,
    /// False until the first observation after startup seeds `seen` silently.
    seeded: bool,
}

/// The key of `AgentView::meta` the app puts a plain shell's running program under.
pub const PROGRAM_META: &str = "program";

pub struct PresenceOut {
    dir: PathBuf,
    state: Mutex<State>,
    unhooked: Mutex<UnhookedTracker>,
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
    note_for_with_repo(space, agents, now, None)
}

fn note_for_with_repo(
    space: &Space,
    agents: &BTreeMap<String, AgentView>,
    now: i64,
    repo: Option<String>,
) -> Presence {
    let mut panes = Vec::new();
    for tab in &space.tabs {
        for pane in tab.root.panes() {
            let live = agents.get(&pane.id);
            panes.push(PanePresence {
                pane: pane.id.clone(),
                tab: tab.id.clone(),
                tab_name: tab.name.clone(),
                cwd: live
                    .map(|a| a.cwd.clone())
                    .filter(|c| !c.is_empty())
                    .unwrap_or_else(|| pane.folder.to_string_lossy().into_owned()),
                agent: live.and_then(|a| a.agent.clone()),
                state: live.map_or("unknown", |a| state_name(a.need)).to_string(),
                since_secs: live.map_or(0, |a| a.since_secs),
                title: live.map(|a| a.title.clone()).unwrap_or_default(),
                asks: live.and_then(|a| a.asks.clone()),
                program: live.and_then(|a| a.meta.get(PROGRAM_META).cloned()),
            });
        }
    }
    Presence {
        space: space.id.clone(),
        name: space.title(),
        folder: space.folder.to_string_lossy().into_owned(),
        repo,
        updated: now,
        panes,
    }
}

fn agent_panes(panes: &[PanePresence]) -> BTreeMap<String, String> {
    panes
        .iter()
        .filter_map(|p| Some((p.pane.clone(), p.agent.clone()?)))
        .collect()
}

fn joined_event(pane: &str, agent: &str, by_id: &BTreeMap<&str, &PanePresence>) -> Event {
    let folder = by_id.get(pane).map(|p| p.cwd.clone()).unwrap_or_default();
    let branch = if folder.is_empty() {
        None
    } else {
        presence::git_branch(Path::new(&folder))
    };
    Event::Joined {
        pane: pane.to_string(),
        agent: agent.to_string(),
        folder,
        branch,
    }
}

/// Computes `Joined` and `Left` events between the previous and current agent panes of a space.
/// Plain shells (`agent: None`) are ignored; a kind change in one pane is `Left` then `Joined`.
fn diff_panes(
    prev: &BTreeMap<String, String>,
    panes: &[PanePresence],
) -> (BTreeMap<String, String>, Vec<Event>) {
    let curr = agent_panes(panes);
    let by_id: BTreeMap<&str, &PanePresence> = panes.iter().map(|p| (p.pane.as_str(), p)).collect();
    let mut events = Vec::new();
    for (pane, old_agent) in prev {
        match curr.get(pane) {
            None => events.push(Event::Left {
                pane: pane.clone(),
                agent: old_agent.clone(),
            }),
            Some(new_agent) if new_agent != old_agent => {
                events.push(Event::Left {
                    pane: pane.clone(),
                    agent: old_agent.clone(),
                });
                events.push(joined_event(pane, new_agent, &by_id));
            }
            Some(_) => {}
        }
    }
    for (pane, new_agent) in &curr {
        if !prev.contains_key(pane) {
            events.push(joined_event(pane, new_agent, &by_id));
        }
    }
    (curr, events)
}

impl PresenceOut {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            state: Mutex::default(),
            unhooked: Mutex::default(),
        }
    }

    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    /// Sets which agents hear about the space through their own hooks.
    pub fn set_hooked(&self, hooked: Vec<crate::awareness::AgentKind>) {
        self.unhooked.lock().unwrap().hooked = hooked;
    }

    /// Brings the notes up to date with `layout` and what the host knows of its panes. Failing to
    /// write is not an error worth showing: the notes are a convenience.
    pub fn update(&self, layout: &Layout, agents: &BTreeMap<String, AgentView>, now: i64) {
        self.update_with_typer(layout, agents, now, |_, _| false);
    }

    /// Updates space notes, polls git status for folders with unhooked agents, and types folded
    /// overlap notices into idle unhooked panes via `type_into`.
    pub fn update_with_typer(
        &self,
        layout: &Layout,
        agents: &BTreeMap<String, AgentView>,
        now: i64,
        type_into: impl FnMut(&str, &str) -> bool,
    ) {
        let notes = self.sync_notes(layout, agents, now);
        unhooked::tick(&self.unhooked, &self.dir, &notes, agents, now, type_into);
    }

    fn sync_notes(
        &self,
        layout: &Layout,
        agents: &BTreeMap<String, AgentView>,
        now: i64,
    ) -> Vec<Presence> {
        let mut state = self.state.lock().unwrap();
        let mut notes = Vec::with_capacity(layout.spaces.len());
        let mut live_ids = BTreeSet::new();
        let mut keep_keys = BTreeSet::new();
        for space in &layout.spaces {
            let repo = state
                .repo_cache
                .entry(space.folder.clone())
                .or_insert_with(|| presence::repo_key(&space.folder))
                .clone();
            let note = note_for_with_repo(space, agents, now, repo);
            live_ids.insert(space.id.clone());
            keep_keys.insert(space.id.clone());
            keep_keys.insert(presence::scope_key(&note));
            notes.push(note);
        }
        self.cleanup_gone(&mut state, &live_ids, &keep_keys, now);
        for note in &notes {
            self.write_note(&mut state, note, now);
        }
        state.seeded = true;
        notes
    }

    fn cleanup_gone(
        &self,
        state: &mut State,
        live_ids: &BTreeSet<String>,
        keep_keys: &BTreeSet<String>,
        now: i64,
    ) {
        let gone: Vec<String> = state
            .last
            .keys()
            .filter(|k| !live_ids.contains(*k))
            .cloned()
            .collect();
        if gone.is_empty() {
            return;
        }
        for sid in &gone {
            let Some(old_key) = state.scope_keys.get(sid) else {
                continue;
            };
            if !state.seeded || !keep_keys.contains(old_key) {
                continue;
            }
            let left: Vec<Event> = state
                .seen
                .get(sid)
                .into_iter()
                .flatten()
                .map(|(pane, agent)| Event::Left {
                    pane: pane.clone(),
                    agent: agent.clone(),
                })
                .collect();
            let _ = space_events::append(&self.dir, old_key, now, &left);
        }
        let keep: Vec<String> = keep_keys.iter().cloned().collect();
        presence::remove_except(&self.dir, &keep);
        state.last.retain(|k, _| live_ids.contains(k));
        state.seen.retain(|k, _| live_ids.contains(k));
        state.scope_keys.retain(|k, _| live_ids.contains(k));
    }

    fn write_note(&self, state: &mut State, note: &Presence, now: i64) {
        let key = presence::scope_key(note);
        state.scope_keys.insert(note.space.clone(), key.clone());
        if state.seeded {
            let prev = state.seen.get(&note.space).cloned().unwrap_or_default();
            let (curr, events) = diff_panes(&prev, &note.panes);
            state.seen.insert(note.space.clone(), curr);
            for event in &events {
                if let Event::Left { pane, .. } = event {
                    presence::forget_hook(&self.dir, pane);
                }
            }
            if !events.is_empty() {
                let _ = space_events::append(&self.dir, &key, now, &events);
            }
        } else {
            // An agent that ended while the app was closed leaves its mark behind.
            for pane in note.panes.iter().filter(|p| p.agent.is_none()) {
                presence::forget_hook(&self.dir, &pane.pane);
            }
            state
                .seen
                .insert(note.space.clone(), agent_panes(&note.panes));
        }
        // The seconds each agent has been at it move by themselves: they alone are no change, or
        // every note with an agent in it would be written at every look.
        let mut same = note.clone();
        same.updated = 0;
        same.panes.iter_mut().for_each(|p| p.since_secs = 0);
        let body = serde_json::to_string(&same).unwrap_or_default();
        let fresh = state
            .last
            .get(&note.space)
            .is_some_and(|(b, at)| *b == body && now - at < REFRESH_SECS);
        if !fresh && presence::write(&self.dir, note).is_ok() {
            state.last.insert(note.space.clone(), (body, now));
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

        // Nothing changed and little time passed: the file is left as it was. The agent has been at
        // it five seconds longer, which is no change.
        let mut later = agents.clone();
        later.get_mut(&pane).unwrap().since_secs = 35;
        out.update(&layout, &later, 105);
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

    #[test]
    fn event_diff_seeds_silently_then_records_join_leave_and_kind_change() {
        let dir = tempfile::tempdir().unwrap();
        let out = PresenceOut::new(dir.path().to_path_buf());
        let mut layout = Layout::default();
        let p1 = layout
            .new_space("/w/example-app".into(), None, None)
            .unwrap()
            .id;
        let sid = layout.spaces[0].id.clone();
        let p2 = layout.new_tab(&sid, None, None).unwrap().id;
        let p3 = layout.new_tab(&sid, None, None).unwrap().id;

        // First observation seeds silently: no join spam on startup.
        let initial: BTreeMap<String, AgentView> = [
            (p1.clone(), agent(&p1, Some("claude"), Need::Working)),
            (p2.clone(), agent(&p2, None, Need::Idle)),
        ]
        .into();
        out.update(&layout, &initial, 100);
        assert!(space_events::read_all(dir.path(), &sid).is_empty());

        // Plain shell stays None; codex joins p3.
        let mut second = initial.clone();
        second.insert(p3.clone(), agent(&p3, Some("codex"), Need::Working));
        out.update(&layout, &second, 110);
        let events = space_events::read_all(dir.path(), &sid);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].event,
            Event::Joined {
                pane: p3.clone(),
                agent: "codex".into(),
                folder: "/w/a/src".into(),
                branch: None,
            }
        );

        // Agent kind change in p1 emits Left(claude) then Joined(gemini).
        let mut third = second.clone();
        third.insert(p1.clone(), agent(&p1, Some("gemini"), Need::Working));
        out.update(&layout, &third, 120);
        let events = space_events::read_all(dir.path(), &sid);
        assert_eq!(events.len(), 3);
        assert_eq!(
            events[1].event,
            Event::Left {
                pane: p1.clone(),
                agent: "claude".into(),
            }
        );
        assert_eq!(
            events[2].event,
            Event::Joined {
                pane: p1.clone(),
                agent: "gemini".into(),
                folder: "/w/a/src".into(),
                branch: None,
            }
        );

        // Returning p3 to a plain shell emits Left(codex).
        let mut fourth = third.clone();
        fourth.insert(p3.clone(), agent(&p3, None, Need::Idle));
        out.update(&layout, &fourth, 130);
        let events = space_events::read_all(dir.path(), &sid);
        assert_eq!(events.len(), 4);
        assert_eq!(
            events[3].event,
            Event::Left {
                pane: p3,
                agent: "codex".into(),
            }
        );
    }
}
