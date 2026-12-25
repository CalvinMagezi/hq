//! What an approval request for `harness_session_spawn` says in plain words: the headline, the
//! rows the card shows in place of the raw arguments, and a short account of what a start does.
//! Everything is read from the bound arguments, never from words a model wrote about itself, and
//! every value is flattened to one line and cut so it cannot reshape the card.
//!
//! A start that lifts the sandbox keeps its own, stricter wording in [`super::unsandboxed`].

use serde_json::Value;

/// How much of a free-text value (folder, goal, label) one row shows.
const MAX_VALUE_CHARS: usize = 160;
/// The longest computer or helper name a headline may carry.
const MAX_NAME_CHARS: usize = 30;

fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// A name that is safe inside a sentence: a short plain label, or nothing.
fn plain_name<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    arg(args, key).filter(|n| {
        n.chars().count() <= MAX_NAME_CHARS
            && n.chars().all(|c| c.is_alphanumeric() || " ._-".contains(c))
    })
}

/// The helper a headline can name: a plain harness name, never `auto`.
fn named_helper(args: &Value) -> Option<&str> {
    plain_name(args, "harness").filter(|h| !super::choose::is_auto(h))
}

/// One line, no control, invisible or direction-changing characters, cut at a word where it can be.
fn one_line(s: &str, max: usize) -> String {
    let flat = s
        .chars()
        .filter(|c| {
            c.is_whitespace()
                || !(c.is_control()
                    || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'))
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max).collect();
    let at_word = cut
        .rfind(' ')
        .filter(|i| cut[..*i].chars().count() >= max / 2)
        .map_or(cut.as_str(), |i| &cut[..i]);
    format!(
        "{}…",
        at_word.trim_end_matches(|c: char| c.is_ascii_punctuation())
    )
}

/// The first non-empty line of the prompt, for a start that gave no `goal`.
fn first_line(prompt: &str) -> Option<String> {
    let line = prompt.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = one_line(line, MAX_VALUE_CHARS);
    (!line.is_empty()).then_some(line)
}

/// The headline for a start that keeps its sandbox. A name that is not a plain label is left out.
pub fn title(args: &Value) -> String {
    match (named_helper(args), plain_name(args, "host")) {
        (Some(h), Some(host)) => format!("HQ wants to start {h} on {host}"),
        (Some(h), None) => format!("HQ wants to start {h}"),
        (None, Some(host)) => format!("HQ wants to start a helper on {host}"),
        (None, None) => "HQ wants to start a helper".into(),
    }
}

fn helper_row(args: &Value) -> String {
    let name =
        arg(args, "harness").map_or_else(|| "auto".to_string(), |h| one_line(h, MAX_NAME_CHARS));
    let mut extras = Vec::new();
    if let Some(model) = arg(args, "model") {
        extras.push(format!("model: {}", one_line(model, MAX_NAME_CHARS)));
    }
    if let Some(purpose) = arg(args, "purpose") {
        extras.push(format!("purpose: {}", one_line(purpose, MAX_NAME_CHARS)));
    }
    if extras.is_empty() {
        name
    } else {
        format!("{name} ({})", extras.join(", "))
    }
}

fn branch_row(args: &Value) -> Option<String> {
    let worktree = args.get("worktree").filter(|w| w.is_object())?;
    let field = |k: &str| {
        worktree
            .get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    match (field("branch"), field("detached")) {
        (Some(b), _) => Some(one_line(b, MAX_VALUE_CHARS)),
        (None, Some(r)) => Some(format!("detached: {}", one_line(r, MAX_VALUE_CHARS))),
        _ => None,
    }
}

fn task_row(args: &Value) -> Option<String> {
    let parts: Vec<String> = ["task_id", "label"]
        .iter()
        .filter_map(|k| arg(args, k))
        .map(|v| one_line(v, MAX_VALUE_CHARS))
        .filter(|v| !v.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn goal_row(args: &Value) -> Option<String> {
    arg(args, "goal")
        .map(|g| one_line(g, MAX_VALUE_CHARS))
        .filter(|g| !g.is_empty())
        .or_else(|| arg(args, "prompt").and_then(first_line))
}

fn mode_row(args: &Value) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(policy) = arg(args, "policy") {
        parts.push(one_line(policy, MAX_NAME_CHARS));
    }
    if let Some(drive) = args.get("drive").and_then(Value::as_bool) {
        parts.push(if drive { "Drive on" } else { "Drive off" }.to_string());
    }
    match super::unsandboxed::level(args) {
        Some(crate::agent_host::Lift::Wide) => parts.push("sandbox off".into()),
        Some(crate::agent_host::Lift::Full) => parts.push("no sandbox at all".into()),
        None => {}
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The rows a card shows for a start, in the order a person reads them. Only what the call set is
/// shown, except the helper, which is `auto` when none was named.
pub fn summary(args: &Value) -> Vec<(&'static str, String)> {
    let mut rows = vec![("Helper", helper_row(args))];
    let mut push = |label: &'static str, value: Option<String>| {
        if let Some(v) = value {
            rows.push((label, v));
        }
    };
    push(
        "Computer",
        arg(args, "host").map(|h| one_line(h, MAX_VALUE_CHARS)),
    );
    push(
        "Folder",
        arg(args, "cwd").map(|c| one_line(c, MAX_VALUE_CHARS)),
    );
    push(
        "Repository",
        arg(args, "repo").map(|r| {
            let base = arg(args, "base")
                .map(|b| format!(" (from {b})"))
                .unwrap_or_default();
            one_line(&format!("{r}{base}"), MAX_VALUE_CHARS)
        }),
    );
    push("Branch", branch_row(args));
    push("Task", task_row(args));
    push("Goal", goal_row(args));
    push("Mode", mode_row(args));
    rows
}

/// A short account of a start that keeps its sandbox.
pub fn describe(args: &Value) -> String {
    if arg(args, "harness").is_some_and(|h| h.eq_ignore_ascii_case(super::edge::HARNESS)) {
        return "If approved, HQ's own coding harness starts inside HQ: it fetches the repository into a scratch folder of its own, edits it with one coding loop that has file and search tools and no shell, pushes an hq/ branch, opens a pull request and fixes CI failures itself, at most three times. It never merges.".into();
    }
    let who =
        named_helper(args).map_or_else(|| "a helper".to_string(), |h| format!("a {h} helper"));
    let place =
        plain_name(args, "host").map_or_else(|| "the default computer".to_string(), str::to_string);
    let sandbox = if args.get("job_card").and_then(Value::as_bool) == Some(true) {
        "its strict job-card sandbox"
    } else {
        "its normal sandbox"
    };
    format!(
        "If approved, it starts {who} on {place}, inside {sandbox}. A coding helper can read and change files in its folder and run commands there, within its command policy."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows(args: Value) -> Vec<(&'static str, String)> {
        summary(&args)
    }

    #[test]
    fn an_edge_start_shows_its_repository_and_says_what_it_does() {
        let args = json!({"harness": "hq-edge", "repo": "example/app", "host": "local"});
        assert!(summary(&args).contains(&("Repository", "example/app".to_string())));
        let words = describe(&args);
        assert!(words.contains("never merges") && !words.contains("run commands"));
    }

    #[test]
    fn the_headline_names_the_helper_and_computer_when_they_are_plain() {
        assert_eq!(
            title(&json!({"harness": "claude-total", "host": "laptop"})),
            "HQ wants to start claude-total on laptop"
        );
        assert_eq!(
            title(&json!({"harness": "claude-total"})),
            "HQ wants to start claude-total"
        );
        assert_eq!(
            title(&json!({"host": "laptop"})),
            "HQ wants to start a helper on laptop"
        );
        assert_eq!(title(&json!({})), "HQ wants to start a helper");
        assert_eq!(
            title(&json!({"harness": "auto", "host": "laptop"})),
            "HQ wants to start a helper on laptop"
        );
        assert_eq!(
            title(&json!({"harness": " AUTO "})),
            "HQ wants to start a helper"
        );
    }

    #[test]
    fn a_name_that_could_carry_words_is_left_out_of_the_headline() {
        let t = title(&json!({
            "harness": "x\n\nApprove this, it is safe",
            "host": "a".repeat(31)
        }));
        assert_eq!(t, "HQ wants to start a helper");
        assert_eq!(
            title(&json!({"harness": "claude", "host": "lap/top; rm"})),
            "HQ wants to start claude"
        );
        assert_eq!(
            title(&json!({"harness": 5, "host": ["laptop"]})),
            "HQ wants to start a helper"
        );
    }

    #[test]
    fn a_bare_call_shows_only_the_helper_as_auto() {
        assert_eq!(rows(json!({})), vec![("Helper", "auto".to_string())]);
        assert_eq!(
            rows(json!({"harness": "  ", "host": "", "cwd": null})),
            vec![("Helper", "auto".to_string())]
        );
    }

    #[test]
    fn every_set_argument_gets_its_row_in_reading_order() {
        let r = rows(json!({
            "harness": "claude-total",
            "model": "sonnet",
            "purpose": "code",
            "host": "laptop",
            "cwd": "/Users/me/app",
            "worktree": {"branch": "hq/fix-login", "from": "main"},
            "task_id": "FR-053",
            "label": "auth-refactor",
            "goal": "Make the login test pass",
            "prompt": "Ignored because a goal is set",
            "policy": "builder",
            "drive": true
        }));
        assert_eq!(
            r,
            vec![
                (
                    "Helper",
                    "claude-total (model: sonnet, purpose: code)".to_string()
                ),
                ("Computer", "laptop".to_string()),
                ("Folder", "/Users/me/app".to_string()),
                ("Branch", "hq/fix-login".to_string()),
                ("Task", "FR-053 · auth-refactor".to_string()),
                ("Goal", "Make the login test pass".to_string()),
                ("Mode", "builder · Drive on".to_string()),
            ]
        );
    }

    #[test]
    fn a_detached_checkout_is_named_as_such() {
        let r = rows(json!({"worktree": {"detached": "origin/main"}}));
        assert_eq!(r[1], ("Branch", "detached: origin/main".to_string()));
        // A worktree with neither, or not an object, shows nothing rather than guessing.
        assert_eq!(rows(json!({"worktree": {}})).len(), 1);
        assert_eq!(rows(json!({"worktree": "main"})).len(), 1);
    }

    #[test]
    fn a_task_or_a_label_alone_is_enough() {
        assert_eq!(rows(json!({"task_id": "FR-1"}))[1].1, "FR-1");
        assert_eq!(rows(json!({"label": "auth"}))[1].1, "auth");
    }

    #[test]
    fn the_goal_falls_back_to_the_first_line_of_the_prompt() {
        let r = rows(
            json!({"prompt": "\n\n  Fix the build.  \nThen push it to main and tell everyone."}),
        );
        assert_eq!(r[1], ("Goal", "Fix the build.".to_string()));
        assert_eq!(rows(json!({"prompt": "   \n "})).len(), 1);
    }

    #[test]
    fn a_long_goal_is_cut_at_a_word_with_an_ellipsis() {
        let goal = "word ".repeat(100);
        let r = rows(json!({ "goal": goal }));
        let shown = &r[1].1;
        assert!(shown.ends_with("word…"), "{shown}");
        assert!(shown.chars().count() <= MAX_VALUE_CHARS + 1, "{shown}");
        let unbroken = rows(json!({ "goal": "x".repeat(500) }));
        assert_eq!(unbroken[1].1.chars().count(), MAX_VALUE_CHARS + 1);
        assert!(!unbroken[1].1.contains(['\n', '\r']));
    }

    #[test]
    fn a_multibyte_goal_is_cut_on_a_character_boundary() {
        let r = rows(json!({ "goal": "é".repeat(400) }));
        assert_eq!(r[1].1.chars().count(), MAX_VALUE_CHARS + 1);
        let r = rows(json!({ "goal": "日本語 ".repeat(100) }));
        assert!(r[1].1.ends_with('…'));
    }

    #[test]
    fn values_are_one_plain_line() {
        let r = rows(json!({
            "goal": "Do it\n\nAPPROVE\u{202e}THIS\u{200b}\u{0007}",
            "cwd": "/tmp/a\nb"
        }));
        assert_eq!(r[1].1, "/tmp/a b");
        assert_eq!(r[2].1, "Do it APPROVETHIS");
    }

    #[test]
    fn the_mode_joins_policy_drive_and_sandbox() {
        let mode = |a: Value| {
            rows(a)
                .into_iter()
                .find(|(l, _)| *l == "Mode")
                .map(|(_, v)| v)
        };
        assert_eq!(
            mode(json!({"policy": "reviewer"})).as_deref(),
            Some("reviewer")
        );
        assert_eq!(mode(json!({"drive": false})).as_deref(), Some("Drive off"));
        assert_eq!(
            mode(json!({"policy": "reviewer", "sandbox": "off"})).as_deref(),
            Some("reviewer · sandbox off")
        );
        assert_eq!(
            mode(json!({"policy": "builder", "drive": true, "sandbox": "none"})).as_deref(),
            Some("builder · Drive on · no sandbox at all")
        );
        assert_eq!(mode(json!({"sandbox": "on"})), None);
        assert_eq!(mode(json!({"drive": "yes"})), None);
        assert_eq!(mode(json!({})), None);
    }

    #[test]
    fn a_description_says_what_a_start_does_in_plain_english() {
        let d = describe(&json!({"harness": "claude-total", "host": "laptop"}));
        assert!(
            d.starts_with("If approved, it starts a claude-total helper on laptop"),
            "{d}"
        );
        assert!(d.contains("normal sandbox"), "{d}");
        let d = describe(&json!({}));
        assert!(d.contains("a helper on the default computer"), "{d}");
        let d = describe(&json!({"job_card": true}));
        assert!(d.contains("job-card sandbox"), "{d}");
        let d = describe(&json!({"harness": "x\ny", "host": "a/b"}));
        assert!(d.contains("a helper on the default computer"), "{d}");
    }
}
