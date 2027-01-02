//! What to do after a call fails.
//!
//! A small model that is told only that a path or an id does not exist guesses another one. Naming
//! the tool that lists the real ones turns the second try into a look. The same goes for the other
//! ways work stops: a computer that does not answer, a helper that is not signed in or has no
//! allowance left. Told only what went wrong, a run ends there; told the way past it, it goes on.

/// Words an error uses when the thing named does not exist.
const NOT_THERE: &[&str] = &[
    "not found",
    "no such",
    "does not exist",
    "no reminder",
    "no harness session",
    "no sub-agent run",
    "no background turn",
    "no task",
    "no space",
    "no initiative",
];

/// Tools whose own answer already says what to do about a computer that is away.
const ABOUT_COMPUTERS: &[&str] = &[
    "wait_for_host",
    "host_list",
    "host_overview",
    "host_fix",
    "diagnose",
];

/// Tools that start or steer a coding helper: their failures are about sign-ins and allowance.
fn runs_a_helper(tool: &str) -> bool {
    tool.starts_with("harness_session_")
        || matches!(tool, "helper_handover" | "spawn_subagents" | "split_work")
}

/// Tools whose call may have taken effect although no answer came back.
fn may_have_happened(tool: &str) -> bool {
    runs_a_helper(tool) || matches!(tool, "host_run" | "host_file" | "pr_merge" | "drive_save")
}

/// The way past `error` from `tool`, when it is a kind of stop HQ knows.
pub fn past_blocker(tool: &str, error: &str) -> Option<&'static str> {
    let said = error.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| said.contains(w));
    let computer_away = (said.contains("host '") && said.contains("' unreachable"))
        || has(&["the gate refused or dropped the request"]);
    if computer_away {
        return (!ABOUT_COMPUTERS.contains(&tool)).then_some(
            "Do not stop on this: `host_list` shows which computers answer, so do the work on one \
             of those. If it has to be this computer, `wait_for_host` brings you back when it \
             connects.",
        );
    }
    if runs_a_helper(tool) {
        if has(&[
            "not signed in",
            "not logged in",
            "login found",
            "auth login",
        ]) {
            return Some(
                "`helper_setup` shows which helpers are signed in on that computer. Start one of \
                 those, and tell the owner which one needs a sign-in.",
            );
        }
        if has(&["rate limit", "usage limit", "quota", "http 429"]) {
            return Some(
                "`allowance` shows which helpers still have room. Start one of those instead of \
                 waiting.",
            );
        }
    }
    if may_have_happened(tool) && has(&["timed out", "timeout", "deadline"]) {
        return Some("It may have happened anyway: look before you do it again.");
    }
    None
}

/// Every sentence to put after `error` from `tool`: where to look, and the way past.
pub fn after_error(tool: &str, error: &str) -> Option<String> {
    after_not_found(tool, error).or_else(|| past_blocker(tool, error).map(str::to_string))
}

/// Where the real names or ids of what `tool` takes are listed.
fn listed_by(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "vault_read"
        | "vault_read_section"
        | "vault_outline"
        | "vault_links"
        | "vault_append_note"
        | "vault_patch_section"
        | "vault_move"
        | "vault_delete"
        | "vault_pin"
        | "vault_frontmatter_update"
        | "vault_export"
        | "vault_export_pdf"
        | "canvas_look"
        | "layout_study" => "vault_search",
        "file_deliver" | "look_at_image" | "ocr_extract_text" | "convert_to_markdown" => {
            "vault_list"
        }
        "remind_update" | "remind_cancel" => "remind_list",
        "task_create" | "task_list" => return None,
        "space_update" | "folder_create" | "initiative_create" => "space_list",
        t if t.starts_with("task_") => "task_list",
        t if t.starts_with("harness_session_") => "harness_session_list",
        t if t.starts_with("subagent_run_") => "subagent_run_list",
        t if t.starts_with("initiative_") => "initiative_list",
        _ => return None,
    })
}

/// The sentence to put after `error` from `tool`, when it says something was not there.
pub fn after_not_found(tool: &str, error: &str) -> Option<String> {
    let said = error.to_lowercase();
    if !NOT_THERE.iter().any(|words| said.contains(words)) {
        return None;
    }
    let list = listed_by(tool)?;
    // Already named: the tool said it itself.
    (!said.contains(list)).then(|| format!("Look up the right one with `{list}`, then call again."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_thing_names_where_to_look() {
        let said = after_not_found("remind_cancel", "no reminder 'x'").unwrap();
        assert!(said.contains("`remind_list`"), "{said}");
        assert!(
            after_not_found("task_update", "task nope-1 not found")
                .unwrap()
                .contains("`task_list`")
        );
        assert!(
            after_not_found(
                "vault_outline",
                "reading note: a.md: No such file or directory"
            )
            .unwrap()
            .contains("`vault_search`")
        );
    }

    #[test]
    fn a_computer_that_does_not_answer_is_not_the_end() {
        let said = "host 'laptop' unreachable: the gate refused or dropped the request: the \
                    connection closed with no reply";
        let next = after_error("harness_session_send", said).unwrap();
        assert!(next.contains("`wait_for_host`"), "{next}");
        assert!(next.contains("`host_list`"), "{next}");
        assert_eq!(after_error("wait_for_host", said), None);
    }

    #[test]
    fn a_helper_that_cannot_work_names_another_way() {
        let next = after_error("harness_session_spawn", "codex is not signed in").unwrap();
        assert!(next.contains("`helper_setup`"), "{next}");
        let next = after_error("harness_session_spawn", "usage limit reached").unwrap();
        assert!(next.contains("`allowance`"), "{next}");
        let next = after_error("harness_session_send", "request timed out").unwrap();
        assert!(next.contains("look before"), "{next}");
        // A site's limit is not a helper's.
        assert_eq!(after_error("web_fetch", "http 429 rate limit"), None);
        assert_eq!(after_error("vault_search", "request timed out"), None);
    }

    #[test]
    fn other_errors_and_other_tools_get_nothing() {
        assert_eq!(after_not_found("task_update", "title is required"), None);
        assert_eq!(after_not_found("web_fetch", "404 not found"), None);
        assert_eq!(after_not_found("task_create", "no task"), None);
        assert_eq!(
            after_not_found(
                "harness_session_logs",
                "no harness session; see harness_session_list"
            ),
            None
        );
    }
}
