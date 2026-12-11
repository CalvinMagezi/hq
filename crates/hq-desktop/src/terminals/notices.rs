//! When to tell the person about an agent: it stops to ask them something, or it finishes a piece
//! of work they are not looking at. What is said names the agent and the space (the folder's name)
//! and nothing the agent printed, so a notice never carries the terminal's content.
//!
//! A burst is one notice: events wait `HOLD` for company, and agents of the same kind of news that
//! arrive together are written as one line ("3 agents need you"). Something the person looked at
//! while it waited is dropped, and one they dealt with leaves `settled` so its banner can go.

use super::app::View;
use crate::agents::Need;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// An agent must have been working this long before finishing is worth a notice; a quick answer
/// is not.
const WORKED: Duration = Duration::from_secs(15);
/// The same pane is not announced again within this.
const SPACING: Duration = Duration::from_secs(30);
/// News waits this long for company before it is said, so a burst becomes one notice.
const HOLD: Duration = Duration::from_secs(4);
/// Names spelled out in a group notice; the rest are counted.
const NAMED: usize = 2;

/// What the person wants to hear about. Their own choice, kept in the app's folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// An agent needs me, or finished a long piece of work.
    #[default]
    All,
    /// Only when an agent needs me.
    NeedsOnly,
    /// No banners. The Dock count still shows who is waiting.
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Needs,
    Finished,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// The pane a click on the notice shows (the first one, for a group).
    pub pane: Option<String>,
    /// Names the notice, so a new one replaces the old and a handled one can be taken away.
    pub id: String,
}

/// What one look found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Round {
    pub notices: Vec<Notice>,
    /// Notices (by id) about things that no longer need saying: take them off the screen.
    pub settled: Vec<String>,
    /// How many of the person's own terminals are waiting for them now.
    pub blocked: usize,
}

struct Seen {
    need: Need,
    working_since: Option<Instant>,
    announced: Option<Instant>,
    /// The id of the notice that is up for this pane, if any.
    up: Option<String>,
}

struct Waiting {
    pane: String,
    kind: String,
    space: String,
    what: What,
    since: Instant,
}

#[derive(Default)]
pub struct Notices {
    panes: HashMap<String, Seen>,
    waiting: Vec<Waiting>,
}

/// Panes of the person's own terminals that are waiting for them, whatever they are told.
pub fn blocked(view: &View) -> usize {
    view.panes
        .values()
        .filter(|a| a.agent.is_some() && a.need == Need::Blocked)
        .count()
}

impl Notices {
    /// Looks at a fresh view and returns what to announce. `watching` is the pane the person is
    /// looking at right now, if any: it is never announced.
    pub fn observe(
        &mut self,
        view: &View,
        watching: Option<&str>,
        level: Level,
        now: Instant,
    ) -> Round {
        let mut round = Round {
            blocked: blocked(view),
            ..Round::default()
        };
        let live: Vec<&str> = view
            .panes
            .values()
            .filter(|a| a.agent.is_some())
            .map(|a| a.name.as_str())
            .collect();
        self.panes.retain(|pane, _| live.contains(&pane.as_str()));
        self.waiting.retain(|w| live.contains(&w.pane.as_str()));
        for agent in view.panes.values() {
            let Some(kind) = agent.agent.as_deref() else {
                continue;
            };
            let Some(seen) = self.panes.get_mut(&agent.name) else {
                // First sight: what it is doing now is not news.
                self.panes.insert(
                    agent.name.clone(),
                    Seen {
                        need: agent.need,
                        working_since: (agent.need == Need::Working).then_some(now),
                        announced: None,
                        up: None,
                    },
                );
                continue;
            };
            // A notice for a pane the person looks at, or that no longer waits, is over.
            if seen.up.is_some()
                && (watching == Some(agent.name.as_str()) || agent.need != Need::Blocked)
            {
                round.settled.extend(seen.up.take());
            }
            if seen.need == agent.need {
                continue;
            }
            let was = seen.need;
            let worked = seen.working_since.is_some_and(|t| now - t >= WORKED);
            seen.need = agent.need;
            seen.working_since = match (agent.need, seen.working_since) {
                (Need::Working, None) => Some(now),
                (Need::Working, kept) => kept,
                _ => None,
            };
            let what = match agent.need {
                Need::Blocked => What::Needs,
                Need::Done | Need::Idle if was == Need::Working && worked => What::Finished,
                _ => continue,
            };
            if what == What::Finished && level != Level::All {
                continue;
            }
            self.waiting.push(Waiting {
                pane: agent.name.clone(),
                kind: label(kind),
                space: space_of(view, &agent.name),
                what,
                since: now,
            });
        }
        // A group notice stays while anyone in it still waits.
        let panes = &self.panes;
        round
            .settled
            .retain(|id| !panes.values().any(|s| s.up.as_deref() == Some(id)));
        if level == Level::Off {
            self.waiting.clear();
        } else if self.waiting.iter().any(|w| now - w.since >= HOLD) {
            self.say(view, watching, now, &mut round);
        }
        round
    }

    /// Writes what has waited long enough: one notice for each kind of news.
    fn say(&mut self, view: &View, watching: Option<&str>, now: Instant, round: &mut Round) {
        let held = std::mem::take(&mut self.waiting);
        let mut news: Vec<Waiting> = Vec::new();
        for w in held {
            // Still true now, and not under the person's eyes, and not said a moment ago.
            let agent = view.panes.get(&w.pane);
            let current = agent.is_some_and(|a| match w.what {
                What::Needs => a.need == Need::Blocked,
                What::Finished => matches!(a.need, Need::Done | Need::Idle),
            });
            let said = self
                .panes
                .get(&w.pane)
                .and_then(|s| s.announced)
                .is_some_and(|t| now - t < SPACING);
            if current && !said && watching != Some(w.pane.as_str()) {
                news.push(w);
            }
        }
        for what in [What::Needs, What::Finished] {
            let group: Vec<&Waiting> = news.iter().filter(|w| w.what == what).collect();
            let Some(first) = group.first() else { continue };
            let notice = if let [one] = group.as_slice() {
                Notice {
                    title: format!("{} {}", one.kind, verb(what, 1)),
                    body: format!("in {}", one.space),
                    pane: Some(one.pane.clone()),
                    id: format!("hq-agent-{}", one.pane),
                }
            } else {
                let shown: Vec<String> = group
                    .iter()
                    .take(NAMED)
                    .map(|w| format!("{} in {}", w.kind, w.space))
                    .collect();
                let more = group.len().saturating_sub(NAMED);
                let mut body = shown.join(", ");
                if more > 0 {
                    body.push_str(&format!(" and {more} more"));
                }
                Notice {
                    title: format!("{} agents {}", group.len(), verb(what, group.len())),
                    body,
                    pane: Some(first.pane.clone()),
                    id: match what {
                        What::Needs => "hq-agents-need".into(),
                        What::Finished => "hq-agents-finished".into(),
                    },
                }
            };
            for w in &group {
                if let Some(seen) = self.panes.get_mut(&w.pane) {
                    seen.announced = Some(now);
                    // Only a question stays up to be taken away; a finish is a plain notice.
                    seen.up = (what == What::Needs).then(|| notice.id.clone());
                }
            }
            round.notices.push(notice);
        }
    }
}

fn verb(what: What, count: usize) -> &'static str {
    match (what, count) {
        (What::Needs, 1) => "needs you",
        (What::Needs, _) => "need you",
        (What::Finished, 1) => "has finished",
        (What::Finished, _) => "have finished",
    }
}

/// How an agent kind is written to the person.
pub fn label(kind: &str) -> String {
    match kind {
        "claude" | "claude-code" => "Claude".into(),
        "codex" => "Codex".into(),
        "opencode" => "OpenCode".into(),
        "copilot" => "Copilot".into(),
        "antigravity" | "agy" => "Antigravity".into(),
        "cursor" => "Cursor".into(),
        "gemini" => "Gemini".into(),
        "pi" => "Pi".into(),
        other => {
            let mut chars = other.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        }
    }
}

/// The name of the space a pane is in: its own name, else its folder's.
fn space_of(view: &View, pane: &str) -> String {
    view.layout
        .spaces
        .iter()
        .find(|s| {
            s.tabs
                .iter()
                .any(|t| t.root.panes().iter().any(|p| p.id == pane))
        })
        .map(|s| {
            s.name.clone().unwrap_or_else(|| {
                s.folder
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::AgentView;
    use crate::terminals::layout::Layout;
    use std::path::PathBuf;

    /// One space per `(kind, need)`, folders `/work/a`, `/work/b`, and so on. The pane ids come
    /// back in the same order.
    fn crowd(agents: &[(Option<&str>, Need)]) -> (View, Vec<String>) {
        let mut layout = Layout::default();
        let mut panes = std::collections::BTreeMap::new();
        let mut ids = Vec::new();
        for (i, (kind, need)) in agents.iter().enumerate() {
            let folder = PathBuf::from(format!("/work/{}", (b'a' + i as u8) as char));
            let id = layout.new_space(folder, None, None).unwrap().id;
            panes.insert(
                id.clone(),
                AgentView {
                    asks: None,
                    name: id.clone(),
                    agent: kind.map(str::to_string),
                    need: *need,
                    title: "secret title".into(),
                    cwd: "/work".into(),
                    quiet_secs: 0,
                    age_secs: 0,
                    pid: Some(1),
                    since_secs: 0,
                    meta: Default::default(),
                },
            );
            ids.push(id);
        }
        let view = View {
            layout,
            git: Default::default(),
            reachable: true,
            panes,
            helpers: Vec::new(),
            lanes: Vec::new(),
            agents: Vec::new(),
            home: PathBuf::from("/tmp/hq-test-home"),
        };
        (view, ids)
    }

    /// The same panes as `base`, each now in the need given.
    fn now_is(base: &View, ids: &[String], needs: &[Need]) -> View {
        let mut v = base.clone();
        for (id, need) in ids.iter().zip(needs) {
            v.panes.get_mut(id).unwrap().need = *need;
        }
        v
    }

    fn at(secs: u64) -> Instant {
        // A fixed origin, far enough from the clock's start to subtract from.
        static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *ORIGIN.get_or_init(Instant::now) + Duration::from_secs(secs)
    }

    const ALL: Level = Level::All;

    #[test]
    fn what_an_agent_is_doing_when_first_seen_is_not_news() {
        let mut n = Notices::default();
        let (v, _) = crowd(&[(Some("claude"), Need::Blocked)]);
        let r = n.observe(&v, None, ALL, at(0));
        assert!(r.notices.is_empty());
        assert!(n.observe(&v, None, ALL, at(20)).notices.is_empty());
        assert_eq!(r.blocked, 1, "it still waits, so the Dock count shows it");
    }

    #[test]
    fn an_agent_that_stops_to_ask_is_announced_by_kind_and_space_only() {
        let mut n = Notices::default();
        let (v, ids) = crowd(&[(Some("claude"), Need::Working)]);
        n.observe(&v, None, ALL, at(0));
        let blocked = now_is(&v, &ids, &[Need::Blocked]);
        assert!(n.observe(&blocked, None, ALL, at(5)).notices.is_empty());
        let got = n.observe(&blocked, None, ALL, at(5) + HOLD).notices;
        assert_eq!(
            got,
            [Notice {
                title: "Claude needs you".into(),
                body: "in a".into(),
                pane: Some(ids[0].clone()),
                id: format!("hq-agent-{}", ids[0]),
            }]
        );
    }

    #[test]
    fn finishing_is_announced_only_after_real_work() {
        let mut n = Notices::default();
        let (v, ids) = crowd(&[(Some("claude"), Need::Working)]);
        n.observe(&v, None, ALL, at(0));
        let idle = now_is(&v, &ids, &[Need::Idle]);
        n.observe(&idle, None, ALL, at(5));
        assert!(n.observe(&idle, None, ALL, at(20)).notices.is_empty());
        n.observe(&v, None, ALL, at(21));
        let done = now_is(&v, &ids, &[Need::Done]);
        n.observe(&done, None, ALL, at(60));
        let got = n.observe(&done, None, ALL, at(60) + HOLD).notices;
        assert_eq!(got[0].title, "Claude has finished");
    }

    #[test]
    fn a_burst_is_one_notice_that_names_a_few_and_counts_the_rest() {
        let mut n = Notices::default();
        let (v, ids) = crowd(&[
            (Some("claude"), Need::Working),
            (Some("codex"), Need::Working),
            (Some("opencode"), Need::Working),
            (Some("claude"), Need::Working),
        ]);
        n.observe(&v, None, ALL, at(0));
        let all = now_is(&v, &ids, &[Need::Blocked; 4]);
        n.observe(&all, None, ALL, at(5));
        let got = n.observe(&all, None, ALL, at(5) + HOLD);
        assert_eq!(got.notices.len(), 1);
        assert_eq!(got.notices[0].title, "4 agents need you");
        assert_eq!(got.notices[0].body.matches(" in ").count(), 2);
        assert!(got.notices[0].body.ends_with("and 2 more"));
        assert_eq!(got.blocked, 4);
        assert!(got.notices[0].pane.is_some());
    }

    #[test]
    fn needing_you_and_finishing_are_said_apart() {
        let mut n = Notices::default();
        let (v, ids) = crowd(&[
            (Some("claude"), Need::Working),
            (Some("codex"), Need::Working),
        ]);
        n.observe(&v, None, ALL, at(0));
        n.observe(&v, None, ALL, at(20));
        let mixed = now_is(&v, &ids, &[Need::Blocked, Need::Done]);
        n.observe(&mixed, None, ALL, at(21));
        let got = n.observe(&mixed, None, ALL, at(21) + HOLD).notices;
        let titles: Vec<&str> = got.iter().map(|x| x.title.as_str()).collect();
        assert_eq!(titles, ["Claude needs you", "Codex has finished"]);
    }

    #[test]
    fn the_pane_in_front_is_never_announced_and_the_same_one_is_not_repeated() {
        let mut n = Notices::default();
        let (v, ids) = crowd(&[(Some("codex"), Need::Working)]);
        let blocked = now_is(&v, &ids, &[Need::Blocked]);
        n.observe(&v, None, ALL, at(0));
        n.observe(&blocked, Some(&ids[0]), ALL, at(2));
        assert!(
            n.observe(&blocked, Some(&ids[0]), ALL, at(2) + HOLD)
                .notices
                .is_empty()
        );
        n.observe(&v, None, ALL, at(10));
        n.observe(&blocked, None, ALL, at(11));
        assert_eq!(
            n.observe(&blocked, None, ALL, at(11) + HOLD).notices.len(),
            1
        );
        n.observe(&v, None, ALL, at(20));
        n.observe(&blocked, None, ALL, at(21));
        assert!(
            n.observe(&blocked, None, ALL, at(21) + HOLD)
                .notices
                .is_empty(),
            "said 10 seconds ago"
        );
        n.observe(&v, None, ALL, at(50));
        n.observe(&blocked, None, ALL, at(51));
        assert_eq!(
            n.observe(&blocked, None, ALL, at(51) + HOLD).notices.len(),
            1
        );
    }

    #[test]
    fn news_the_person_looked_at_or_that_passed_while_it_waited_is_dropped() {
        let mut n = Notices::default();
        let (v, ids) = crowd(&[(Some("claude"), Need::Working)]);
        n.observe(&v, None, ALL, at(0));
        let blocked = now_is(&v, &ids, &[Need::Blocked]);
        n.observe(&blocked, None, ALL, at(5));
        // The person answered it before the wait ended.
        assert!(n.observe(&v, None, ALL, at(5) + HOLD).notices.is_empty());
        n.observe(&blocked, None, ALL, at(30));
        // Or opened that pane.
        let r = n.observe(&blocked, Some(&ids[0]), ALL, at(30) + HOLD);
        assert!(r.notices.is_empty());
    }

    #[test]
    fn answering_takes_the_banner_away_but_a_group_stays_while_anyone_waits() {
        let mut n = Notices::default();
        let (v, ids) = crowd(&[
            (Some("claude"), Need::Working),
            (Some("codex"), Need::Working),
        ]);
        n.observe(&v, None, ALL, at(0));
        let both = now_is(&v, &ids, &[Need::Blocked; 2]);
        n.observe(&both, None, ALL, at(5));
        let said = n.observe(&both, None, ALL, at(5) + HOLD).notices;
        let group = said[0].id.clone();
        let one = now_is(&v, &ids, &[Need::Working, Need::Blocked]);
        let r = n.observe(&one, None, ALL, at(20));
        assert!(r.settled.is_empty(), "one still waits");
        assert_eq!(r.blocked, 1);
        let r = n.observe(&v, None, ALL, at(25));
        assert_eq!(r.settled, [group]);
        assert_eq!(r.blocked, 0);
    }

    #[test]
    fn what_the_person_chose_to_hear_is_kept() {
        let (v, ids) = crowd(&[
            (Some("claude"), Need::Working),
            (Some("codex"), Need::Working),
        ]);
        let mixed = now_is(&v, &ids, &[Need::Blocked, Need::Done]);
        for (level, want) in [(Level::All, 2), (Level::NeedsOnly, 1), (Level::Off, 0)] {
            let mut n = Notices::default();
            n.observe(&v, None, level, at(0));
            n.observe(&v, None, level, at(20));
            n.observe(&mixed, None, level, at(21));
            let r = n.observe(&mixed, None, level, at(21) + HOLD);
            assert_eq!(r.notices.len(), want, "{level:?}");
            assert_eq!(r.blocked, 1, "the count shows whatever is chosen");
        }
    }

    #[test]
    fn a_plain_shell_is_never_announced_or_counted() {
        let mut n = Notices::default();
        let (v, ids) = crowd(&[(None, Need::Working)]);
        n.observe(&v, None, ALL, at(0));
        let blocked = now_is(&v, &ids, &[Need::Blocked]);
        n.observe(&blocked, None, ALL, at(20));
        let r = n.observe(&blocked, None, ALL, at(20) + HOLD);
        assert!(r.notices.is_empty());
        assert_eq!(r.blocked, 0);
    }

    #[test]
    fn kinds_are_written_for_people() {
        assert_eq!(label("opencode"), "OpenCode");
        assert_eq!(label("hermes"), "Hermes");
        // Every spelling of one agent reads the same, and none reads as another agent.
        assert_eq!(label("agy"), "Antigravity");
        assert_eq!(label("antigravity"), "Antigravity");
        assert_eq!(label("claude-code"), "Claude");
        assert_eq!(label("cursor"), "Cursor");
        assert_eq!(label("gemini"), "Gemini");
    }
}
