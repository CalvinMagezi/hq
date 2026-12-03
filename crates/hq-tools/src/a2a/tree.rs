//! The team as a tree: who started whom, what each member is doing, and what each last said.
//!
//! `team_roster` lists members flat. A lead with a dozen workers across three levels needs the
//! shape, and the person following the work needs one view that answers "who did what" without
//! opening every session. This is that view, built from the same rows and nothing new stored.

use std::collections::BTreeMap;

use serde_json::{Value, json};

/// Characters of a member's last report shown in the tree.
const SAID_CHARS: usize = 160;

/// One member of a team, as the tree needs it.
#[derive(Debug, Clone)]
pub struct Node {
    pub id: String,
    pub parent: Option<String>,
    pub harness: String,
    pub purpose: String,
    pub status: String,
    pub agent_status: Option<String>,
    /// Display id of the member's task, such as `TAIH-026`, and its status.
    pub task: Option<(String, String)>,
    /// The member's last report to its parent.
    pub said: Option<String>,
}

/// A report body without HQ's framing line, squeezed to one short line.
pub fn said_of(body: &str) -> String {
    let text = body
        .split_once(":\n")
        .map_or(body, |(_, rest)| rest)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out: String = text.chars().take(SAID_CHARS).collect();
    if text.chars().count() > SAID_CHARS {
        out.push('…');
    }
    out
}

/// Indented lines, parents before their workers, in the order given among siblings. A member
/// whose parent is not listed (the roster leaves some ended ones out) is shown at the top.
pub fn lines(nodes: &[Node]) -> Vec<String> {
    let ids: std::collections::HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    let mut kids: BTreeMap<&str, Vec<&Node>> = BTreeMap::new();
    let mut tops: Vec<&Node> = Vec::new();
    for n in nodes {
        match n.parent.as_deref().filter(|p| ids.contains(p)) {
            Some(p) => kids.entry(p).or_default().push(n),
            None => tops.push(n),
        }
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for top in tops {
        walk(top, 0, &kids, &mut seen, &mut out);
    }
    // Members only a cycle of corrupt rows reaches are still listed.
    for n in nodes {
        walk(n, 0, &kids, &mut seen, &mut out);
    }
    out
}

fn walk<'a>(
    n: &'a Node,
    depth: usize,
    kids: &BTreeMap<&str, Vec<&'a Node>>,
    seen: &mut std::collections::HashSet<&'a str>,
    out: &mut Vec<String>,
) {
    // A cycle in corrupt rows ends here instead of looping.
    if !seen.insert(n.id.as_str()) || depth > 16 {
        return;
    }
    let state = match &n.agent_status {
        Some(a) if n.status == "running" => format!("running/{a}"),
        _ => n.status.clone(),
    };
    let task = n
        .task
        .as_ref()
        .map(|(id, status)| format!(" {id} {status}"))
        .unwrap_or_default();
    let said = n
        .said
        .as_ref()
        .filter(|s| !s.is_empty())
        .map(|s| format!(" | said: {s}"))
        .unwrap_or_default();
    out.push(format!(
        "{}{} [{} {}] {state}{task}{said}",
        "  ".repeat(depth),
        n.id,
        n.harness,
        n.purpose
    ));
    for k in kids.get(n.id.as_str()).into_iter().flatten() {
        walk(k, depth + 1, kids, seen, out);
    }
}

/// How the team stands: members by session status, by agent, and tasks by status.
pub fn rollup(nodes: &[Node]) -> Value {
    let mut sessions: BTreeMap<&str, usize> = BTreeMap::new();
    let mut agents: BTreeMap<&str, usize> = BTreeMap::new();
    let mut tasks: BTreeMap<&str, usize> = BTreeMap::new();
    for n in nodes {
        *sessions.entry(n.status.as_str()).or_default() += 1;
        *agents.entry(n.harness.as_str()).or_default() += 1;
        if let Some((_, status)) = &n.task {
            *tasks.entry(status.as_str()).or_default() += 1;
        }
    }
    json!({ "sessions": sessions, "agents": agents, "tasks": tasks })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, parent: Option<&str>, status: &str) -> Node {
        Node {
            id: id.into(),
            parent: parent.map(str::to_string),
            harness: "claude-code".into(),
            purpose: "code".into(),
            status: status.into(),
            agent_status: None,
            task: Some((format!("T-{id}"), "in_progress".into())),
            said: None,
        }
    }

    #[test]
    fn workers_sit_under_the_session_that_started_them() {
        let mut nodes = vec![
            node("root", None, "running"),
            node("a", Some("root"), "exited"),
            node("b", Some("root"), "running"),
            node("a1", Some("a"), "exited"),
        ];
        nodes[1].said = Some(said_of(
            "Delegated session a finished. Its final reply:\nall   done",
        ));
        nodes[2].harness = "codex".into();
        let text = lines(&nodes);
        assert_eq!(text.len(), 4);
        assert!(
            text[0].starts_with("root [claude-code code] running T-root"),
            "{text:?}"
        );
        assert!(
            text[1].starts_with("  a ") && text[1].ends_with("| said: all done"),
            "{text:?}"
        );
        assert!(text[2].starts_with("    a1 "), "{text:?}");
        assert!(text[3].starts_with("  b [codex code]"), "{text:?}");
        let r = rollup(&nodes);
        assert_eq!(r["sessions"]["exited"], 2);
        assert_eq!(r["agents"]["codex"], 1);
        assert_eq!(r["tasks"]["in_progress"], 4);
    }

    #[test]
    fn a_member_with_an_unlisted_parent_still_shows_and_a_cycle_ends() {
        let nodes = vec![node("x", Some("gone"), "running")];
        assert_eq!(lines(&nodes).len(), 1);
        let cyc = vec![
            node("p", Some("q"), "running"),
            node("q", Some("p"), "running"),
        ];
        assert_eq!(lines(&cyc).len(), 2);
    }

    #[test]
    fn a_long_report_is_cut_to_a_line() {
        let long = format!("header:\n{}", "word ".repeat(100));
        let said = said_of(&long);
        assert!(said.chars().count() <= SAID_CHARS + 1 && said.ends_with('…'));
    }
}
