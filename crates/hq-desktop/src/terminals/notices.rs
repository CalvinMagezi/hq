//! When to tell the person about an agent: it stops to ask them something, or it finishes a piece
//! of work they are not looking at. What is said names the agent and the space (the folder's name)
//! and nothing the agent printed, so a notice never carries the terminal's content.

use super::app::View;
use crate::agents::Need;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// An agent must have been working this long before finishing is worth a notice; a quick answer
/// is not.
const WORKED: Duration = Duration::from_secs(15);
/// The same pane is not announced again within this.
const SPACING: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

struct Seen {
    need: Need,
    working_since: Option<Instant>,
    announced: Option<Instant>,
}

#[derive(Default)]
pub struct Notices {
    panes: HashMap<String, Seen>,
}

impl Notices {
    /// Looks at a fresh view and returns what to announce. `watching` is the pane the person is
    /// looking at right now, if any: it is never announced.
    pub fn observe(&mut self, view: &View, watching: Option<&str>, now: Instant) -> Vec<Notice> {
        let mut out = Vec::new();
        let live: Vec<&str> = view
            .panes
            .values()
            .filter(|a| a.agent.is_some())
            .map(|a| a.name.as_str())
            .collect();
        self.panes.retain(|pane, _| live.contains(&pane.as_str()));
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
                    },
                );
                continue;
            };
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
                Need::Blocked => "needs you",
                Need::Done | Need::Idle if was == Need::Working && worked => "has finished",
                _ => continue,
            };
            if watching == Some(agent.name.as_str())
                || seen.announced.is_some_and(|t| now - t < SPACING)
            {
                continue;
            }
            seen.announced = Some(now);
            out.push(Notice {
                title: format!("{} {what}", label(kind)),
                body: format!("in {}", space_of(view, &agent.name)),
            });
        }
        out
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

    fn view(need: Need, kind: Option<&str>) -> View {
        let mut layout = Layout::default();
        let pane = layout
            .new_space(PathBuf::from("/work/hq"), None, None)
            .unwrap()
            .id;
        let agent = AgentView {
            name: pane.clone(),
            agent: kind.map(str::to_string),
            need,
            title: "secret title".into(),
            cwd: "/work/hq".into(),
            quiet_secs: 0,
            age_secs: 0,
            pid: Some(1),
            since_secs: 0,
            meta: Default::default(),
        };
        View {
            layout,
            git: Default::default(),
            reachable: true,
            panes: [(pane, agent)].into(),
            helpers: Vec::new(),
            home: PathBuf::from("/tmp/hq-test-home"),
        }
    }

    fn at(secs: u64) -> Instant {
        // A fixed origin, far enough from the clock's start to subtract from.
        static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *ORIGIN.get_or_init(Instant::now) + Duration::from_secs(secs)
    }

    #[test]
    fn what_an_agent_is_doing_when_first_seen_is_not_news() {
        let mut n = Notices::default();
        assert!(
            n.observe(&view(Need::Blocked, Some("claude")), None, at(0))
                .is_empty()
        );
    }

    #[test]
    fn an_agent_that_stops_to_ask_is_announced_by_kind_and_space_only() {
        let mut n = Notices::default();
        n.observe(&view(Need::Working, Some("claude")), None, at(0));
        let got = n.observe(&view(Need::Blocked, Some("claude")), None, at(5));
        assert_eq!(
            got,
            [Notice {
                title: "Claude needs you".into(),
                body: "in hq".into()
            }]
        );
    }

    #[test]
    fn finishing_is_announced_only_after_real_work() {
        let mut n = Notices::default();
        n.observe(&view(Need::Working, Some("claude")), None, at(0));
        assert!(
            n.observe(&view(Need::Idle, Some("claude")), None, at(5))
                .is_empty()
        );
        n.observe(&view(Need::Working, Some("claude")), None, at(6));
        let got = n.observe(&view(Need::Done, Some("claude")), None, at(40));
        assert_eq!(got[0].title, "Claude has finished");
    }

    #[test]
    fn the_pane_in_front_is_never_announced_and_the_same_one_is_not_repeated() {
        let mut n = Notices::default();
        n.observe(&view(Need::Working, Some("codex")), None, at(0));
        let pane = view(Need::Blocked, Some("codex")).layout.panes()[0]
            .id
            .clone();
        assert!(
            n.observe(&view(Need::Blocked, Some("codex")), Some(&pane), at(2))
                .is_empty()
        );
        n.observe(&view(Need::Working, Some("codex")), None, at(3));
        assert_eq!(
            n.observe(&view(Need::Blocked, Some("codex")), None, at(4))
                .len(),
            1
        );
        n.observe(&view(Need::Working, Some("codex")), None, at(5));
        assert!(
            n.observe(&view(Need::Blocked, Some("codex")), None, at(6))
                .is_empty()
        );
        n.observe(&view(Need::Working, Some("codex")), None, at(7));
        assert_eq!(
            n.observe(&view(Need::Blocked, Some("codex")), None, at(50))
                .len(),
            1
        );
    }

    #[test]
    fn a_plain_shell_is_never_announced() {
        let mut n = Notices::default();
        n.observe(&view(Need::Working, None), None, at(0));
        assert!(
            n.observe(&view(Need::Blocked, None), None, at(20))
                .is_empty()
        );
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
