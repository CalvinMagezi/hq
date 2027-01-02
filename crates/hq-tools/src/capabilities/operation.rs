//! What a call did, for the tools where one name covers several things.
//!
//! `office_create` makes a sheet, a document or a deck, and `watcher` both sets up a watch and
//! lists them, so the tool's name alone cannot say which capability the person used. Each such call
//! is stored with a short fixed tag on its `tool_usage` row, and the catalog's `used_by` entries
//! (`office_create=sheet`) name the tag they count. A tag is picked from the arguments and the
//! answer, on the device; it is never a path, a title or any other argument value.

use std::collections::HashSet;
use std::sync::Mutex;

use hq_db::adoption::NO_OUTCOME;
use serde_json::Value;

/// The call did the one thing its capability is about.
pub const DONE: &str = "done";
/// A template start, beside the kind of file it made.
pub const TEMPLATE: &str = "template";
/// `office_export` of a note that is not a sheet, deck or document.
pub const PLAIN_NOTE: &str = "note";
const KINDS: [&str; 4] = ["sheet", "doc", "slides", "dashboard"];

/// The tools whose rows carry a tag. A row of one of these with none is from before tags, and what
/// it did is unknown.
pub const TAGGED_TOOLS: [&str; 18] = [
    "office_create",
    "office_export",
    "office_edit",
    "office_open",
    "office_file",
    "watcher",
    "pdf_form",
    "vault_import",
    "inbox_clear",
    "pr_watch",
    "pr_merge",
    "host_update",
    "helper_setup",
    "config_edit",
    "skill_manage",
    "app_test",
    "device_run",
    "google_workspace",
];

/// Whether `tag` is one [`TurnWork::operation`] can give `tool`, for checking the catalog.
pub fn can_give(tool: &str, tag: &str) -> bool {
    match tool {
        "office_create" => tag == TEMPLATE || KINDS.contains(&tag),
        "office_export" => tag == PLAIN_NOTE || KINDS.contains(&tag),
        _ => tag == DONE && TAGGED_TOOLS.contains(&tool),
    }
}

/// The notes `office_create` made while the current message is being worked on. Writing into one of
/// them is finishing it, not editing a document the person already had.
#[derive(Debug, Default)]
pub struct TurnWork {
    made: Mutex<HashSet<String>>,
}

impl TurnWork {
    /// A new message: what was made before it is now the person's own document.
    pub fn clear(&self) {
        self.made.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// The tag to store for a successful call. `performed` is false for a call that was held,
    /// refused or stopped before the tool finished: those answer with text, and count as nothing.
    /// `None` for a performed call of a tool whose name says what it did.
    pub fn operation(
        &self,
        tool: &str,
        args: &Value,
        result: &str,
        performed: bool,
    ) -> Option<String> {
        if !performed {
            return Some(NO_OUTCOME.to_string());
        }
        if !TAGGED_TOOLS.contains(&tool) {
            return None;
        }
        let answer = object_in(result);
        Some(
            self.tag(tool, args, &answer)
                .unwrap_or_else(|| NO_OUTCOME.to_string()),
        )
    }

    fn tag(&self, tool: &str, args: &Value, answer: &Value) -> Option<String> {
        let arg = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
        let said = |key: &str| answer.get(key).and_then(Value::as_str);
        let some_in = |key: &str| {
            answer
                .get(key)
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty())
        };
        let kind = || said("kind").filter(|k| KINDS.contains(k));
        let done = |yes: bool| yes.then(|| DONE.to_string());
        match tool {
            "office_create" => {
                let note = said("note")?;
                self.made
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(note.to_string());
                let kind = kind()?;
                Some(match args.get("template").and_then(Value::as_str) {
                    Some(_) => format!("{kind},{TEMPLATE}"),
                    None => kind.to_string(),
                })
            }
            "office_export" => {
                answer.get("files")?;
                Some(kind().unwrap_or(PLAIN_NOTE).to_string())
            }
            "office_edit" => {
                const LOOKS: [&str; 9] = [
                    "blocks",
                    "cards",
                    "parts",
                    "part",
                    "slots",
                    "comments",
                    "add_comment",
                    "resolve_comment",
                    "",
                ];
                let preview = answer.get("preview") == Some(&Value::Bool(true));
                let fresh = self
                    .made
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains(arg("note"));
                done(!LOOKS.contains(&arg("action")) && !preview && !fresh)
            }
            // `set` changes a copy of the file; without it the file is only read or taken in.
            "office_open" => done(args.get("set").and_then(Value::as_array).is_some()),
            "office_file" => done(arg("action") == "confirm"),
            "watcher" => done(arg("action") == "create"),
            "pr_watch" => done(arg("action") == "create"),
            "pdf_form" => done(arg("action") == "fill"),
            "vault_import" => done(["created", "updated"].iter().any(|k| {
                answer
                    .get(*k)
                    .and_then(Value::as_u64)
                    .is_some_and(|n| n > 0)
            })),
            "inbox_clear" => done(match arg("action") {
                "clear" => some_in("cleared"),
                "sweep" => answer.get("dry_run") == Some(&Value::Bool(false)),
                _ => false,
            }),
            "pr_merge" => done(arg("action") == "merge" && some_in("merged")),
            "host_update" => done(arg("action") == "apply"),
            "helper_setup" => done(matches!(arg("action"), "setup" | "install" | "login")),
            "config_edit" => done(arg("action") == "set"),
            "skill_manage" => done(matches!(arg("action"), "create" | "write_file" | "batch")),
            "app_test" => done(arg("action") == "start"),
            "device_run" => done(arg("action") == "start"),
            // The catalog's line is about email; the same tool does Drive, Calendar and more. A
            // failed command answers with `error`.
            "google_workspace" => done(
                arg("command").split_whitespace().next() == Some("gmail")
                    && answer.get("error") != Some(&Value::Bool(true)),
            ),
            _ => None,
        }
    }
}

/// The first JSON object in a tool's answer. A session may put a warning before it or a note
/// after it. `Null` when there is none.
fn object_in(text: &str) -> Value {
    text.match_indices('{')
        .take(8)
        .find_map(|(at, _)| {
            serde_json::Deserializer::from_str(&text[at..])
                .into_iter::<Value>()
                .next()?
                .ok()
        })
        .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn op(work: &TurnWork, tool: &str, args: Value, result: Value) -> Option<String> {
        work.operation(tool, &args, &result.to_string(), true)
    }

    #[test]
    fn office_calls_say_which_kind_of_file() {
        let w = TurnWork::default();
        let made = json!({"note": "n.md", "kind": "sheet"});
        assert_eq!(
            op(&w, "office_create", json!({"kind": "sheet"}), made.clone()).as_deref(),
            Some("sheet")
        );
        assert_eq!(
            op(&w, "office_create", json!({"template": "t"}), made).as_deref(),
            Some("sheet,template")
        );
        let files = json!({"files": [{}], "kind": "slides"});
        assert_eq!(
            op(&w, "office_export", json!({}), files).as_deref(),
            Some("slides")
        );
        assert_eq!(
            op(&w, "office_export", json!({}), json!({"files": [{}]})).as_deref(),
            Some(PLAIN_NOTE)
        );
    }

    #[test]
    fn finishing_a_new_file_is_not_editing_one_until_the_next_message() {
        let w = TurnWork::default();
        op(
            &w,
            "office_create",
            json!({"kind": "doc"}),
            json!({"note": "n.md", "kind": "doc"}),
        );
        let write = || json!({"action": "replace_part", "note": "n.md"});
        assert_eq!(
            op(&w, "office_edit", write(), json!({})).as_deref(),
            Some(NO_OUTCOME)
        );
        w.clear();
        assert_eq!(
            op(&w, "office_edit", write(), json!({})).as_deref(),
            Some(DONE)
        );
    }

    #[test]
    fn looking_listing_and_previewing_are_not_use() {
        let w = TurnWork::default();
        let none = Some(NO_OUTCOME.to_string());
        for (tool, args, result) in [
            ("office_edit", json!({"action": "blocks"}), json!({})),
            (
                "office_edit",
                json!({"action": "delete_rows"}),
                json!({"preview": true, "token": "x"}),
            ),
            ("office_open", json!({"look": true}), json!({})),
            ("office_file", json!({"action": "shrink"}), json!({})),
            ("watcher", json!({"action": "list"}), json!({})),
            ("pdf_form", json!({"action": "look"}), json!({})),
            (
                "pr_merge",
                json!({"action": "merge"}),
                json!({"merged": []}),
            ),
            (
                "inbox_clear",
                json!({"action": "sweep"}),
                json!({"dry_run": true}),
            ),
            (
                "vault_import",
                json!({"dry_run": true}),
                json!({"created": 0, "would_create": 2}),
            ),
            (
                "google_workspace",
                json!({"command": "drive files list"}),
                json!({}),
            ),
            (
                "google_workspace",
                json!({"command": "gmail users messages list"}),
                json!({"error": true}),
            ),
        ] {
            assert_eq!(op(&w, tool, args.clone(), result), none, "{tool} {args}");
        }
    }

    #[test]
    fn a_held_call_counts_as_nothing_and_a_single_purpose_tool_needs_no_tag() {
        let w = TurnWork::default();
        assert_eq!(
            w.operation("host_run", &json!({}), "waiting for the owner", false),
            Some(NO_OUTCOME.into())
        );
        assert_eq!(w.operation("host_run", &json!({}), "ok", true), None);
    }

    #[test]
    fn a_warning_before_the_answer_is_skipped() {
        let w = TurnWork::default();
        let text = "Warning: {not read first}\n{\"files\": [], \"kind\": \"doc\"}\nnote after";
        assert_eq!(
            w.operation("office_export", &json!({}), text, true)
                .as_deref(),
            Some("doc")
        );
    }
}
