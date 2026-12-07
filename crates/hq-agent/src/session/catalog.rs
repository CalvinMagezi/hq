//! The list of deferred tools that rides in a request, so the model knows what `tool_search`
//! can load.
//!
//! On a phone most of HQ's tools are deferred, and every one of them used to cost a full line
//! (its name and the first 80 characters of its description) in every request. A family of
//! tools that share a prefix and have no search hint of their own is now one line that lists
//! the words after the prefix. A tool someone wrote keywords for keeps its own line, because
//! those keywords are how a request such as "remember what she prefers" finds it.

/// Longest hint a deferred tool gets in the catalog. Many tools fall back to their whole
/// description, and the catalog rides in every request; `tool_search` still matches the full text.
const CATALOG_HINT_CHARS: usize = 80;

/// How many tools without a hint of their own a prefix needs before they share one line.
const MIN_FAMILY: usize = 4;

/// Prefixes whose tools share a line, and what the family is, in the owner's words. A prefix
/// that is not here is never grouped, so a new family of tools keeps a line each until someone
/// names it.
const FAMILIES: &[(&str, &str)] = &[
    ("harness_session_", "coding helpers"),
    ("subagent_run_", "HQ's own child agents"),
    ("initiative_", "projects and goals"),
    ("task_", "tasks"),
    ("vault_", "notes"),
    ("host_", "connected computers"),
];

/// The deferred tools by name and first sentence, with how to load them. `None` when none are
/// deferred. Each entry is `(name, hint, has_own_hint)`, sorted by name.
pub(super) fn catalog_section(deferred: &[(String, String, bool)]) -> Option<String> {
    if deferred.is_empty() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    let mut written: Vec<&str> = Vec::new();
    for (name, hint, own) in deferred {
        let Some((prefix, what)) = family_of(name, *own, deferred) else {
            lines.push(format!("- {name}: {}", catalog_hint(hint)));
            continue;
        };
        if written.contains(&prefix) {
            continue;
        }
        written.push(prefix);
        let words: Vec<&str> = deferred
            .iter()
            .filter(|(n, _, own)| !own && n.starts_with(prefix))
            .map(|(n, _, _)| &n[prefix.len()..])
            .collect();
        lines.push(format!("- {prefix}*: {what}: {}", words.join(", ")));
    }
    // The key to a `*` line is worth its bytes only when there is one.
    let key = if written.is_empty() {
        ""
    } else {
        " A line ending in `*` stands for several tools: the prefix with each word after it."
    };
    Some(format!(
        "## Deferred Tools\nUse tool_search to load full schemas.{key}\n{}",
        lines.join("\n")
    ))
}

/// The family a tool is listed under, when it is listed with others: its prefix and what the
/// family is. A tool with a hint of its own, or in a family too small to share a line, is not.
fn family_of<'a>(
    name: &str,
    own_hint: bool,
    deferred: &[(String, String, bool)],
) -> Option<(&'a str, &'a str)> {
    if own_hint {
        return None;
    }
    let (prefix, what) = FAMILIES.iter().find(|(p, _)| name.starts_with(p))?;
    let members = deferred
        .iter()
        .filter(|(n, _, own)| !own && n.starts_with(prefix))
        .count();
    (members >= MIN_FAMILY).then_some((*prefix, *what))
}

/// The first sentence (or line) of `hint`, cut to `CATALOG_HINT_CHARS`.
fn catalog_hint(hint: &str) -> String {
    let line = hint.lines().next().unwrap_or(hint);
    let first = line.split_inclusive(". ").next().unwrap_or(line).trim_end();
    match first.char_indices().nth(CATALOG_HINT_CHARS) {
        Some((i, _)) => format!("{}...", first[..i].trim_end()),
        None => first.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, hint: &str, own: bool) -> (String, String, bool) {
        (name.to_string(), hint.to_string(), own)
    }

    #[test]
    fn a_hint_is_its_first_sentence_capped() {
        assert_eq!(
            catalog_hint("Spawn a session. It runs long."),
            "Spawn a session."
        );
        let long = "a".repeat(200);
        let hint = catalog_hint(&long);
        assert!(
            hint.ends_with("...") && hint.chars().count() == 83,
            "{hint}"
        );
        assert_eq!(catalog_hint("short"), "short");
        // A description that runs on to a usage list is cut at its first line.
        assert_eq!(
            catalog_hint("Replace text in a file\n\nUsage:\n- read it first"),
            "Replace text in a file"
        );
    }

    #[test]
    fn tools_that_share_a_prefix_share_one_line() {
        let deferred = vec![
            entry("host_add", "Add a machine.", false),
            entry("host_check", "Check a host.", false),
            entry("host_list", "List hosts.", false),
            entry("host_run", "Run a command.", false),
            entry("office_create", "Make a sheet.", false),
        ];
        let text = catalog_section(&deferred).unwrap();
        assert!(
            text.contains("- host_*: connected computers: add, check, list, run\n"),
            "{text}"
        );
        assert!(text.ends_with("- office_create: Make a sheet."), "{text}");
        assert!(!text.contains("host_add:"), "{text}");
    }

    #[test]
    fn a_tool_with_its_own_hint_keeps_its_line_and_does_not_count() {
        let deferred = vec![
            entry("task_activity", "What is going on in a task.", false),
            entry("task_claim", "claim a task, start work", true),
            entry("task_link_add", "Link a task.", false),
            entry("task_link_list", "List a task's links.", false),
            entry("task_restore", "Bring back a task.", false),
        ];
        let text = catalog_section(&deferred).unwrap();
        assert!(
            text.contains("- task_*: tasks: activity, link_add, link_list, restore\n"),
            "{text}"
        );
        assert!(
            text.contains("- task_claim: claim a task, start work"),
            "{text}"
        );
    }

    #[test]
    fn a_small_family_or_an_unnamed_prefix_keeps_a_line_each() {
        let deferred = vec![
            entry("host_add", "Add a machine.", false),
            entry("host_list", "List hosts.", false),
            entry("host_run", "Run a command.", false),
            entry("zebra_a", "A.", false),
            entry("zebra_b", "B.", false),
            entry("zebra_c", "C.", false),
            entry("zebra_d", "D.", false),
        ];
        let text = catalog_section(&deferred).unwrap();
        for name in ["host_add", "host_list", "host_run", "zebra_a", "zebra_d"] {
            assert!(text.contains(&format!("- {name}: ")), "{name}\n{text}");
        }
        assert!(!text.contains("*:"), "{text}");
    }

    #[test]
    fn every_deferred_tool_is_named_exactly_once() {
        let mut names = vec![
            "harness_fleet_status",
            "harness_session_answer",
            "harness_session_attach",
            "harness_session_events",
            "harness_session_goal",
            "subagent_run_cancel",
            "task_delete",
            "vault_move",
        ];
        let deferred: Vec<_> = names.iter().map(|n| entry(n, "A hint.", false)).collect();
        let text = catalog_section(&deferred).unwrap();
        let mut named: Vec<String> = Vec::new();
        for line in text.lines().filter(|l| l.starts_with("- ")) {
            let (head, rest) = line[2..].split_once(": ").unwrap();
            match head.strip_suffix('*') {
                Some(prefix) => {
                    let words = rest.split_once(": ").unwrap().1;
                    named.extend(words.split(", ").map(|w| format!("{prefix}{w}")));
                }
                None => named.push(head.to_string()),
            }
        }
        named.sort();
        names.sort_unstable();
        assert_eq!(named, names, "{text}");
    }
}
