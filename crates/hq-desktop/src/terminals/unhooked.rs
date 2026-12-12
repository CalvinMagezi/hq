//! Space awareness for agents without hooks (Copilot, OpenCode, pi, and any agent whose
//! awareness switch is off or whose hooks have not run). Two parts:
//! 1. Host-side `git status --porcelain` polling on a slow tick per folder that has an unhooked
//!    agent pane, recording newly changed paths as touches (attributed when one agent pane is in
//!    the folder, unattributed when more than one share it).
//! 2. Idle-typed notices: when an unhooked pane is idle or done and has an unseen `Overlap` event
//!    naming it or a recent touch collision, type one short folded line into it, rate-limited per
//!    pane, advancing its cursor only after typing succeeds.

use crate::agents::{AgentView, Need};
use crate::awareness::AgentKind;
use hq_host::presence::{self, Presence, Touch, UNATTRIBUTED_PANE};
use hq_host::space_events::{self, Entry, Event};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Minimum seconds between `git status --porcelain` polls for one folder.
pub const GIT_STATUS_POLL_SECS: i64 = 30;
/// Minimum seconds between idle-typed notices into the same pane.
pub const IDLE_NOTICE_WINDOW_SECS: i64 = 5 * 60;

/// Whether `agent` in `pane` hears about the space through its own hooks: its awareness switch
/// is on (`hooked`) and one has run there. Every other pane relies on git touches plus
/// idle-typed notices.
fn has_hooks(dir: &Path, pane: &str, agent: &str, hooked: &[AgentKind]) -> bool {
    let kind = match agent {
        "claude" => AgentKind::Claude,
        "codex" => AgentKind::Codex,
        "antigravity" => AgentKind::Antigravity,
        _ => return false,
    };
    hooked.contains(&kind) && presence::hook_heard(dir, pane, agent)
}

fn can_type_notice(need: Need) -> bool {
    matches!(need, Need::Idle | Need::Done)
}

#[derive(Default)]
struct FolderPoll {
    last_at: i64,
    dirty: BTreeSet<String>,
}

#[derive(Default)]
pub struct UnhookedTracker {
    /// Agents whose awareness switch is on.
    pub hooked: Vec<AgentKind>,
    folders: BTreeMap<PathBuf, FolderPoll>,
    /// Last unix time a notice was typed into each pane.
    last_notified: BTreeMap<String, i64>,
    /// Newest colliding other-agent touch timestamp already delivered to each pane, so the same
    /// touch is not re-announced after the rate-limit window passes.
    last_touch_at: BTreeMap<String, i64>,
}

struct FolderGroup {
    scope_key: String,
    agent_panes: Vec<String>,
    has_unhooked: bool,
}

struct DuePoll {
    folder: PathBuf,
    scope_key: String,
    attribution: String,
}

struct IdleCandidate {
    pane: String,
    agent: String,
    scope_key: String,
    last_touch_at: i64,
}

/// Runs one tick of host-side touch polling and idle-typed notices without holding the tracker
/// lock across git subprocesses or terminal typing.
pub fn tick(
    tracker: &Mutex<UnhookedTracker>,
    dir: &Path,
    notes: &[Presence],
    agents: &BTreeMap<String, AgentView>,
    now: i64,
    mut type_into: impl FnMut(&str, &str) -> bool,
) {
    let hooked = tracker.lock().unwrap().hooked.clone();
    let groups = group_folders(dir, notes, &hooked);
    poll_touches(tracker, dir, &groups, now);
    notify_idle(tracker, dir, notes, agents, now, &mut type_into);
    retain_live(tracker, &groups, notes);
}

fn group_folders(
    dir: &Path,
    notes: &[Presence],
    hooked: &[AgentKind],
) -> BTreeMap<PathBuf, FolderGroup> {
    let mut groups: BTreeMap<PathBuf, FolderGroup> = BTreeMap::new();
    for note in notes {
        let folder = PathBuf::from(&note.folder);
        let entry = groups.entry(folder).or_insert_with(|| FolderGroup {
            scope_key: presence::scope_key(note),
            agent_panes: Vec::new(),
            has_unhooked: false,
        });
        for pane in &note.panes {
            let Some(kind) = pane.agent.as_deref() else {
                continue;
            };
            if pane.state == "exited" {
                continue;
            }
            if !entry.agent_panes.contains(&pane.pane) {
                entry.agent_panes.push(pane.pane.clone());
            }
            if !has_hooks(dir, &pane.pane, kind, hooked) {
                entry.has_unhooked = true;
            }
        }
    }
    groups
}

fn poll_touches(
    tracker: &Mutex<UnhookedTracker>,
    dir: &Path,
    groups: &BTreeMap<PathBuf, FolderGroup>,
    now: i64,
) {
    let due = collect_due_polls(tracker, groups, now);
    for poll in due {
        let Some(curr) = presence::git_dirty_paths(&poll.folder) else {
            continue;
        };
        let newly_changed = update_folder_dirty(tracker, &poll.folder, curr, now);
        for path in newly_changed {
            let touch = Touch {
                pane: poll.attribution.clone(),
                path,
                at: now,
            };
            let _ = presence::record_touch(dir, &poll.scope_key, &touch);
        }
    }
}

fn collect_due_polls(
    tracker: &Mutex<UnhookedTracker>,
    groups: &BTreeMap<PathBuf, FolderGroup>,
    now: i64,
) -> Vec<DuePoll> {
    let state = tracker.lock().unwrap();
    let mut due = Vec::new();
    for (folder, group) in groups {
        if !group.has_unhooked || group.agent_panes.is_empty() {
            continue;
        }
        let elapsed = state
            .folders
            .get(folder)
            .is_none_or(|p| now - p.last_at >= GIT_STATUS_POLL_SECS);
        if !elapsed {
            continue;
        }
        let attribution = if group.agent_panes.len() == 1 {
            group.agent_panes[0].clone()
        } else {
            UNATTRIBUTED_PANE.to_string()
        };
        due.push(DuePoll {
            folder: folder.clone(),
            scope_key: group.scope_key.clone(),
            attribution,
        });
    }
    due
}

fn update_folder_dirty(
    tracker: &Mutex<UnhookedTracker>,
    folder: &Path,
    curr: BTreeSet<String>,
    now: i64,
) -> Vec<String> {
    let mut state = tracker.lock().unwrap();
    let entry = state.folders.entry(folder.to_path_buf()).or_default();
    let newly_changed: Vec<String> = curr.difference(&entry.dirty).cloned().collect();
    entry.last_at = now;
    entry.dirty = curr;
    newly_changed
}

fn notify_idle(
    tracker: &Mutex<UnhookedTracker>,
    dir: &Path,
    notes: &[Presence],
    agents: &BTreeMap<String, AgentView>,
    now: i64,
    type_into: &mut impl FnMut(&str, &str) -> bool,
) {
    let candidates = collect_idle_candidates(tracker, dir, notes, agents, now);
    let pane_agents = pane_agent_map(notes, agents);
    for cand in candidates {
        let Some(notice) = build_notice(dir, &cand, &pane_agents, now) else {
            continue;
        };
        if !type_into(&cand.pane, &notice.line) {
            continue;
        }
        if let Some(seq) = notice.overlap_seq {
            let _ = space_events::write_cursor(dir, &cand.scope_key, &cand.pane, seq);
        }
        let mut state = tracker.lock().unwrap();
        state.last_notified.insert(cand.pane.clone(), now);
        if let Some(ts) = notice.touch_at {
            state.last_touch_at.insert(cand.pane, ts);
        }
    }
}

fn collect_idle_candidates(
    tracker: &Mutex<UnhookedTracker>,
    dir: &Path,
    notes: &[Presence],
    agents: &BTreeMap<String, AgentView>,
    now: i64,
) -> Vec<IdleCandidate> {
    let state = tracker.lock().unwrap();
    let mut out = Vec::new();
    for note in notes {
        let scope_key = presence::scope_key(note);
        for pane in &note.panes {
            let Some(kind) = pane.agent.as_deref() else {
                continue;
            };
            if has_hooks(dir, &pane.pane, kind, &state.hooked) {
                continue;
            }
            let need = agents.get(&pane.pane).map_or(Need::Unknown, |a| a.need);
            if !can_type_notice(need) {
                continue;
            }
            let limited = state
                .last_notified
                .get(&pane.pane)
                .is_some_and(|at| now - at < IDLE_NOTICE_WINDOW_SECS);
            if limited {
                continue;
            }
            out.push(IdleCandidate {
                pane: pane.pane.clone(),
                agent: kind.to_string(),
                scope_key: scope_key.clone(),
                last_touch_at: state.last_touch_at.get(&pane.pane).copied().unwrap_or(0),
            });
        }
    }
    out
}

fn pane_agent_map(
    notes: &[Presence],
    agents: &BTreeMap<String, AgentView>,
) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for note in notes {
        for p in &note.panes {
            if let Some(kind) = p.agent.as_deref() {
                map.insert(p.pane.clone(), kind.to_string());
            }
        }
    }
    for (pane, view) in agents {
        if let Some(kind) = view.agent.as_deref() {
            map.insert(pane.clone(), kind.to_string());
        }
    }
    map
}

struct PreparedNotice {
    line: String,
    overlap_seq: Option<u64>,
    touch_at: Option<i64>,
}

fn build_notice(
    dir: &Path,
    cand: &IdleCandidate,
    pane_agents: &BTreeMap<String, String>,
    now: i64,
) -> Option<PreparedNotice> {
    let cursor = space_events::read_cursor(dir, &cand.scope_key, &cand.pane);
    let unseen = space_events::unseen(dir, &cand.scope_key, Some(&cand.pane), cursor);
    let mut entries: Vec<Entry> = unseen
        .into_iter()
        .filter(|e| overlap_names_pane(&e.event, &cand.pane))
        .collect();
    let overlap_seq = entries.iter().map(|e| e.seq).max();
    let base_seq = overlap_seq.unwrap_or(cursor);

    let (touch_entries, touch_at) = touch_collision_entries(dir, cand, pane_agents, now, base_seq);
    entries.extend(touch_entries);

    let line = space_events::fold(&entries, now)?;
    Some(PreparedNotice {
        line,
        overlap_seq,
        touch_at,
    })
}

fn overlap_names_pane(event: &Event, pane: &str) -> bool {
    matches!(
        event,
        Event::Overlap {
            pane: p1,
            other_pane: p2,
            ..
        } if p1 == pane || p2 == pane
    )
}

fn touch_collision_entries(
    dir: &Path,
    cand: &IdleCandidate,
    pane_agents: &BTreeMap<String, String>,
    now: i64,
    base_seq: u64,
) -> (Vec<Entry>, Option<i64>) {
    let touches = presence::recent_touches(dir, &cand.scope_key, now);
    let my_paths: BTreeSet<&str> = touches
        .iter()
        .filter(|t| t.pane == cand.pane)
        .map(|t| t.path.as_str())
        .collect();
    if my_paths.is_empty() {
        return (Vec::new(), None);
    }

    let mut by_other: BTreeMap<&str, (i64, BTreeSet<String>)> = BTreeMap::new();
    let mut max_at: Option<i64> = None;
    for t in &touches {
        if t.pane == cand.pane || t.at <= cand.last_touch_at {
            continue;
        }
        if !my_paths.contains(t.path.as_str()) {
            continue;
        }
        let slot = by_other.entry(t.pane.as_str()).or_default();
        slot.0 = slot.0.max(t.at);
        slot.1.insert(t.path.clone());
        max_at = Some(max_at.map_or(t.at, |m| m.max(t.at)));
    }

    let mut entries = Vec::with_capacity(by_other.len());
    for (idx, (other_pane, (at, paths))) in by_other.into_iter().enumerate() {
        let other_agent = pane_agents
            .get(other_pane)
            .cloned()
            .unwrap_or_else(|| "agent".to_string());
        entries.push(Entry {
            seq: base_seq.saturating_add(1 + idx as u64),
            at,
            event: Event::Overlap {
                pane: cand.pane.clone(),
                agent: cand.agent.clone(),
                other_pane: other_pane.to_string(),
                other_agent,
                paths: paths.into_iter().collect(),
            },
        });
    }
    (entries, max_at)
}

fn retain_live(
    tracker: &Mutex<UnhookedTracker>,
    groups: &BTreeMap<PathBuf, FolderGroup>,
    notes: &[Presence],
) {
    let live_panes: BTreeSet<&str> = notes
        .iter()
        .flat_map(|n| n.panes.iter().map(|p| p.pane.as_str()))
        .collect();
    let mut state = tracker.lock().unwrap();
    state.folders.retain(|f, _| groups.contains_key(f));
    state
        .last_notified
        .retain(|p, _| live_panes.contains(p.as_str()));
    state
        .last_touch_at
        .retain(|p, _| live_panes.contains(p.as_str()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminals::layout::Layout;
    use crate::terminals::presence_out::PresenceOut;
    use std::process::Command;

    fn agent(name: &str, kind: Option<&str>, need: Need, cwd: &Path) -> AgentView {
        AgentView {
            asks: None,
            name: name.into(),
            agent: kind.map(str::to_string),
            need,
            title: String::new(),
            cwd: cwd.to_string_lossy().into_owned(),
            quiet_secs: 0,
            age_secs: 0,
            pid: None,
            since_secs: 10,
            meta: Default::default(),
        }
    }

    fn init_repo() -> Option<(tempfile::TempDir, PathBuf)> {
        let ok = Command::new("git")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success());
        if !ok {
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("example-app");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/lib.rs"), "pub fn a() {}\n").unwrap();
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        };
        run(&["init", "-b", "main"]);
        run(&["config", "user.email", "dev@example.com"]);
        run(&["config", "user.name", "Dev"]);
        run(&["add", "."]);
        run(&["commit", "-m", "init"]);
        Some((dir, repo))
    }

    fn read_touches(dir: &Path, key: &str) -> Vec<Touch> {
        let path = dir.join(format!("{key}.touch.jsonl"));
        let Ok(text) = std::fs::read_to_string(path) else {
            return Vec::new();
        };
        text.lines()
            .filter_map(|l| serde_json::from_str::<Touch>(l).ok())
            .collect()
    }

    #[test]
    fn host_poll_attributes_to_single_unhooked_pane_and_records_stays_changed_once() {
        let Some((_root, repo)) = init_repo() else {
            return;
        };
        let notes_dir = tempfile::tempdir().unwrap();
        let out = PresenceOut::new(notes_dir.path().to_path_buf());
        let mut layout = Layout::default();
        let p1 = layout.new_space(repo.clone(), None, None).unwrap().id;
        let key = presence::repo_hash(&presence::repo_key(&repo).unwrap());

        // Hooked-only folder is not polled by host-side git status.
        out.set_hooked(vec![AgentKind::Claude]);
        presence::mark_hook_heard(notes_dir.path(), &p1, "claude");
        std::fs::write(repo.join("src/lib.rs"), "pub fn b() {}\n").unwrap();
        let claude_only: BTreeMap<String, AgentView> =
            [(p1.clone(), agent(&p1, Some("claude"), Need::Working, &repo))].into();
        out.update(&layout, &claude_only, 100);
        assert!(read_touches(notes_dir.path(), &key).is_empty());

        // Single unhooked pane in the folder gets attributed for the changed path.
        let copilot: BTreeMap<String, AgentView> = [(
            p1.clone(),
            agent(&p1, Some("copilot"), Need::Working, &repo),
        )]
        .into();
        out.update(&layout, &copilot, 100);
        let touches = read_touches(notes_dir.path(), &key);
        assert_eq!(touches.len(), 1);
        assert_eq!(touches[0].pane, p1);
        assert_eq!(touches[0].path, "src/lib.rs");

        // Inside the slow poll window, a new file is not polled yet.
        std::fs::write(repo.join("src/extra.rs"), "pub fn c() {}\n").unwrap();
        out.update(&layout, &copilot, 100 + GIT_STATUS_POLL_SECS - 1);
        assert_eq!(read_touches(notes_dir.path(), &key).len(), 1);

        // Next poll records only the newly changed path; src/lib.rs stays changed and is not re-recorded.
        out.update(&layout, &copilot, 100 + GIT_STATUS_POLL_SECS);
        let touches = read_touches(notes_dir.path(), &key);
        assert_eq!(touches.len(), 2);
        assert_eq!(touches[1].pane, p1);
        assert_eq!(touches[1].path, "src/extra.rs");
    }

    #[test]
    fn an_agent_counts_as_hooked_only_with_its_switch_on_and_a_hook_run() {
        let dir = tempfile::tempdir().unwrap();
        let on = [AgentKind::Codex];
        assert!(!has_hooks(dir.path(), "t1", "codex", &on));
        presence::mark_hook_heard(dir.path(), "t1", "codex");
        assert!(has_hooks(dir.path(), "t1", "codex", &on));
        assert!(!has_hooks(dir.path(), "t1", "codex", &[]));
        assert!(!has_hooks(dir.path(), "t1", "claude", &[AgentKind::Claude]));
        assert!(!has_hooks(dir.path(), "t2", "codex", &on));
        presence::forget_hook(dir.path(), "t1");
        assert!(!has_hooks(dir.path(), "t1", "codex", &on));
    }

    #[test]
    fn host_poll_records_unattributed_when_two_agents_share_a_folder() {
        let Some((_root, repo)) = init_repo() else {
            return;
        };
        let notes_dir = tempfile::tempdir().unwrap();
        let out = PresenceOut::new(notes_dir.path().to_path_buf());
        let mut layout = Layout::default();
        let p1 = layout.new_space(repo.clone(), None, None).unwrap().id;
        let sid = layout.spaces[0].id.clone();
        let p2 = layout.new_tab(&sid, None, None).unwrap().id;
        let key = presence::repo_hash(&presence::repo_key(&repo).unwrap());

        std::fs::write(repo.join("src/lib.rs"), "pub fn b() {}\n").unwrap();
        let agents: BTreeMap<String, AgentView> = [
            (
                p1.clone(),
                agent(&p1, Some("copilot"), Need::Working, &repo),
            ),
            (p2.clone(), agent(&p2, Some("claude"), Need::Working, &repo)),
        ]
        .into();
        out.update(&layout, &agents, 200);

        let touches = read_touches(notes_dir.path(), &key);
        assert_eq!(touches.len(), 1);
        assert_eq!(touches[0].pane, UNATTRIBUTED_PANE);
        assert_eq!(touches[0].path, "src/lib.rs");
        let seen = presence::touched_by_other(notes_dir.path(), &key, Some(&p2), "src/lib.rs", 220)
            .unwrap();
        assert!(presence::is_unattributed(&seen));
    }

    #[test]
    fn idle_notice_types_only_into_idle_or_done_unhooked_pane_and_only_for_overlap() {
        let notes_dir = tempfile::tempdir().unwrap();
        let out = PresenceOut::new(notes_dir.path().to_path_buf());
        out.set_hooked(vec![AgentKind::Claude]);
        let mut layout = Layout::default();
        let folder = PathBuf::from("/w/example-app");
        let p1 = layout.new_space(folder.clone(), None, None).unwrap().id;
        let sid = layout.spaces[0].id.clone();
        let p2 = layout.new_tab(&sid, None, None).unwrap().id;
        presence::mark_hook_heard(notes_dir.path(), &p2, "claude");
        let p3 = layout.new_tab(&sid, None, None).unwrap().id;

        // Seed silently with p1 (copilot), p2 (claude), p3 (pi).
        let mut agents: BTreeMap<String, AgentView> = [
            (p1.clone(), agent(&p1, Some("copilot"), Need::Idle, &folder)),
            (p2.clone(), agent(&p2, Some("claude"), Need::Idle, &folder)),
            (p3.clone(), agent(&p3, Some("pi"), Need::Idle, &folder)),
        ]
        .into();
        let mut typed: Vec<(String, String)> = Vec::new();
        out.update_with_typer(&layout, &agents, 100, |p, l| {
            typed.push((p.into(), l.into()));
            true
        });
        assert!(typed.is_empty());

        // Plain join, leave and claim never trigger idle typing.
        space_events::append(
            notes_dir.path(),
            &sid,
            105,
            &[
                Event::Joined {
                    pane: p2.clone(),
                    agent: "claude".into(),
                    folder: "/w/example-app".into(),
                    branch: Some("main".into()),
                },
                Event::Left {
                    pane: "p9".into(),
                    agent: "codex".into(),
                },
                Event::Claimed {
                    pane: p2.clone(),
                    agent: "claude".into(),
                    paths: vec!["src/auth.rs".into()],
                    label: "auth work".into(),
                },
            ],
        )
        .unwrap();
        out.update_with_typer(&layout, &agents, 110, |p, l| {
            typed.push((p.into(), l.into()));
            true
        });
        assert!(typed.is_empty());

        // Overlap naming p1 and p2: working or blocked p1 is never typed into; hooked p2 and
        // unrelated idle p3 are never typed into.
        let seq = space_events::append(
            notes_dir.path(),
            &sid,
            115,
            &[Event::Overlap {
                pane: p2.clone(),
                agent: "claude".into(),
                other_pane: p1.clone(),
                other_agent: "copilot".into(),
                paths: vec!["src/auth.rs".into()],
            }],
        )
        .unwrap();
        for busy in [Need::Working, Need::Blocked] {
            agents.insert(p1.clone(), agent(&p1, Some("copilot"), busy, &folder));
            out.update_with_typer(&layout, &agents, 120, |p, l| {
                typed.push((p.into(), l.into()));
                true
            });
            assert!(typed.is_empty(), "must not type while {busy:?}");
            assert_eq!(space_events::read_cursor(notes_dir.path(), &sid, &p1), 0);
        }

        // Once p1 is idle, it receives one short folded line and its cursor advances.
        agents.insert(p1.clone(), agent(&p1, Some("copilot"), Need::Idle, &folder));
        out.update_with_typer(&layout, &agents, 125, |p, l| {
            typed.push((p.into(), l.into()));
            true
        });
        assert_eq!(typed.len(), 1);
        assert_eq!(typed[0].0, p1);
        assert!(!typed[0].1.contains('\n'));
        assert!(typed[0].1.chars().count() <= space_events::MAX_FOLD_CHARS);
        assert!(typed[0].1.contains("`src/auth.rs`"), "{}", typed[0].1);
        assert_eq!(space_events::read_cursor(notes_dir.path(), &sid, &p1), seq);

        // Done state also receives an overlap notice.
        let seq2 = space_events::append(
            notes_dir.path(),
            &sid,
            130,
            &[Event::Overlap {
                pane: p3.clone(),
                agent: "pi".into(),
                other_pane: p2.clone(),
                other_agent: "claude".into(),
                paths: vec!["src/db.rs".into()],
            }],
        )
        .unwrap();
        agents.insert(p3.clone(), agent(&p3, Some("pi"), Need::Done, &folder));
        typed.clear();
        out.update_with_typer(&layout, &agents, 135, |p, l| {
            typed.push((p.into(), l.into()));
            true
        });
        assert_eq!(typed.len(), 1);
        assert_eq!(typed[0].0, p3);
        assert_eq!(space_events::read_cursor(notes_dir.path(), &sid, &p3), seq2);
    }

    #[test]
    fn idle_notice_triggers_on_touch_collision_including_unattributed() {
        let notes_dir = tempfile::tempdir().unwrap();
        let out = PresenceOut::new(notes_dir.path().to_path_buf());
        let mut layout = Layout::default();
        let folder = PathBuf::from("/w/example-app");
        let p1 = layout.new_space(folder.clone(), None, None).unwrap().id;
        let sid = layout.spaces[0].id.clone();

        presence::record_touch(
            notes_dir.path(),
            &sid,
            &Touch {
                pane: p1.clone(),
                path: "src/lib.rs".into(),
                at: 100,
            },
        )
        .unwrap();
        presence::record_touch(
            notes_dir.path(),
            &sid,
            &Touch {
                pane: UNATTRIBUTED_PANE.into(),
                path: "src/lib.rs".into(),
                at: 110,
            },
        )
        .unwrap();

        let agents: BTreeMap<String, AgentView> = [(
            p1.clone(),
            agent(&p1, Some("opencode"), Need::Idle, &folder),
        )]
        .into();
        let mut typed: Vec<(String, String)> = Vec::new();
        out.update_with_typer(&layout, &agents, 120, |p, l| {
            typed.push((p.into(), l.into()));
            true
        });
        assert_eq!(typed.len(), 1);
        assert!(
            typed[0].1.contains("an agent in this space"),
            "{}",
            typed[0].1
        );
        assert!(typed[0].1.contains("`src/lib.rs`"), "{}", typed[0].1);
        assert!(!typed[0].1.contains(UNATTRIBUTED_PANE), "{}", typed[0].1);

        // Even after the rate-limit window passes, the same touch is not re-announced.
        typed.clear();
        out.update_with_typer(
            &layout,
            &agents,
            120 + IDLE_NOTICE_WINDOW_SECS + 1,
            |p, l| {
                typed.push((p.into(), l.into()));
                true
            },
        );
        assert!(typed.is_empty());
    }

    #[test]
    fn idle_notice_rate_limits_and_advances_cursor_only_after_typing() {
        let notes_dir = tempfile::tempdir().unwrap();
        let out = PresenceOut::new(notes_dir.path().to_path_buf());
        let mut layout = Layout::default();
        let folder = PathBuf::from("/w/example-app");
        let p1 = layout.new_space(folder.clone(), None, None).unwrap().id;
        let sid = layout.spaces[0].id.clone();
        let agents: BTreeMap<String, AgentView> =
            [(p1.clone(), agent(&p1, Some("copilot"), Need::Idle, &folder))].into();

        let seq1 = space_events::append(
            notes_dir.path(),
            &sid,
            100,
            &[Event::Overlap {
                pane: "p2".into(),
                agent: "claude".into(),
                other_pane: p1.clone(),
                other_agent: "copilot".into(),
                paths: vec!["src/a.rs".into()],
            }],
        )
        .unwrap();

        // Failing to type leaves the cursor untouched and does not start the rate-limit window.
        out.update_with_typer(&layout, &agents, 105, |_, _| false);
        assert_eq!(space_events::read_cursor(notes_dir.path(), &sid, &p1), 0);

        // Succeeding advances the cursor and records the rate-limit timestamp.
        let mut typed = Vec::new();
        out.update_with_typer(&layout, &agents, 110, |p, l| {
            typed.push((p.to_string(), l.to_string()));
            true
        });
        assert_eq!(typed.len(), 1);
        assert_eq!(space_events::read_cursor(notes_dir.path(), &sid, &p1), seq1);

        // A second overlap inside the 5-minute window is held back and does not advance the cursor.
        let seq2 = space_events::append(
            notes_dir.path(),
            &sid,
            120,
            &[Event::Overlap {
                pane: "p2".into(),
                agent: "claude".into(),
                other_pane: p1.clone(),
                other_agent: "copilot".into(),
                paths: vec!["src/b.rs".into()],
            }],
        )
        .unwrap();
        typed.clear();
        out.update_with_typer(
            &layout,
            &agents,
            110 + IDLE_NOTICE_WINDOW_SECS - 1,
            |p, l| {
                typed.push((p.to_string(), l.to_string()));
                true
            },
        );
        assert!(typed.is_empty());
        assert_eq!(space_events::read_cursor(notes_dir.path(), &sid, &p1), seq1);

        // Once the window expires, the second overlap is typed and the cursor advances to seq2.
        out.update_with_typer(&layout, &agents, 110 + IDLE_NOTICE_WINDOW_SECS, |p, l| {
            typed.push((p.to_string(), l.to_string()));
            true
        });
        assert_eq!(typed.len(), 1);
        assert!(typed[0].1.contains("`src/b.rs`"), "{}", typed[0].1);
        assert_eq!(space_events::read_cursor(notes_dir.path(), &sid, &p1), seq2);
    }
}
