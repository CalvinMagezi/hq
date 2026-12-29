//! What to do after "not found".
//!
//! A small model that is told only that a path or an id does not exist guesses another one. Naming
//! the tool that lists the real ones turns the second try into a look.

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
        | "canvas_look" => "vault_search",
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
