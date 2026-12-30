//! What a notification may say in the owner's own phone shade and on a watch: a label that names the
//! kind of ask and a risk tier, and for the wrist one short plain line. Everything here is built from
//! the runtime's own facts (the tool's name, HQ's loses and tainted words, a computer's plain label,
//! the host of a fetch), never from words a model wrote, so a watch and its history keep a label and
//! no arguments, paths or message text.

use hq_tool_api::traits::{self, Trait};
use serde_json::{Value, json};

/// The longest wrist line, in characters. A watch cuts anything longer in its own place.
pub(crate) const WRIST_LINE_MAX: usize = 90;

/// How old an ask may be and still be allowed from a locked phone or a wrist, in seconds. An older
/// one is decided with a look at the phone. The phone applies the same limit; the server enforces it
/// again for an answer marked as coming from the lock screen (`lock_guard`).
pub(crate) const LOCK_ALLOW_MAX_AGE_SECS: i64 = 10 * 60;

/// How much an ask may do when allowed. The phone's poster decides which buttons each tier gets;
/// the server only names the tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tier {
    /// Reads or does something small that stays inside HQ and can be undone.
    R0,
    /// Reaches out or changes something, with a bounded cost.
    R1,
    /// Merges, pushes, deletes, runs unknown commands, or any ask a chat made after reading outside text.
    R2,
    /// Changes who or what can reach HQ: its settings, tool servers, paired computers, its own updates.
    R3,
}

impl Tier {
    fn as_str(self) -> &'static str {
        match self {
            Tier::R0 => "R0",
            Tier::R1 => "R1",
            Tier::R2 => "R2",
            Tier::R3 => "R3",
        }
    }

    fn words(self) -> &'static str {
        match self {
            Tier::R0 => "Low risk",
            Tier::R1 => "Medium risk",
            Tier::R2 => "High risk, open on phone",
            Tier::R3 => "Security, open on a computer",
        }
    }
}

/// The name of a kind of ask, with no argument in it. A tool with no line here is "A tool call".
fn tool_label(tool: &str) -> &'static str {
    match tool {
        "host_run" => "Run a command on a computer",
        "host_file" => "Put a file on a computer",
        "host_terminal" => "Type into a terminal on a computer",
        "computer_screen" => "Click and type on a computer",
        "host_update" => "Update HQ on a computer",
        "kibiina_circle" => "Change your Kibiina circle",
        "host_send" => "Type into a helper",
        "bash" => "Run a command",
        "write_file" | "edit_file" | "file_edit_batch" | "rollback_file" => "Change a file",
        "git_commit" => "Save a commit",
        "git_pr" => "Open a pull request",
        "github_write" => "Push to GitHub",
        "device_run" => "Test on iPhone or Windows",
        "pr_merge" => "Merge pull requests",
        "github" => "Change something on GitHub",
        "google" => "Change something in your Google account",
        "lockbox_call" => "Change something in an online tool",
        "task_delete" => "Delete a task",
        "task_bulk" => "Delete several tasks",
        "vault_delete" => "Delete a note",
        "vault_bulk" => "Change several notes",
        "web_fetch" => "Open a web page",
        "calendar_create_event" => "Add a calendar event",
        "calendar_update_event" => "Change a calendar event",
        "calendar_delete_event" => "Delete a calendar event",
        "calendar_list_events" => "Look at your calendar",
        "contacts_search" => "Look up a contact",
        "finance_import_messages" => "Read mobile-money messages",
        "google_workspace" => "Use your Google account",
        "self_update_install" => "Install an update to HQ",
        "self_update_rollback" => "Go back to an earlier HQ",
        "host_add" => "Add a computer",
        "skill_manage" | "slash_command_manage" | "my_tool" => "Change one of HQ's tools",
        "watch_create" => "Start a recurring watch",
        "routine" => "Set up a routine",
        "watcher" => "Set up a watch",
        "task_lifecycle_set" => "Change how tasks are claimed and closed",
        "model_switch" => "Change the model",
        "config_edit" => "Change a setting",
        "remote_mcp_add" => "Connect a tool server",
        "remote_mcp_remove" => "Disconnect a tool server",
        "helper_setup" => "Install coding helpers",
        "harness_session_spawn" => "Start a helper",
        "run_steps" => "Run several steps",
        t if hq_tool_api::connected::server_of(t).is_some() => {
            "Send, share or delete in a connected tool"
        }
        _ => "A tool call",
    }
}

/// The tier of an approval, from the tool and what HQ itself said about the call.
/// An ask HQ marks as losing something, one that must be read first, or one a chat made after
/// reading outside text is R2 whatever the tool is, and a tool nobody classified is R2.
fn approval_tier(tool: &str, loses: bool, read_first: bool, tainted: bool) -> Tier {
    if traits::has(tool, Trait::NoticeR3) {
        return Tier::R3;
    }
    if loses || read_first || tainted {
        return Tier::R2;
    }
    if traits::has(tool, Trait::NoticeR0) {
        Tier::R0
    } else if traits::has(tool, Trait::NoticeR1) {
        Tier::R1
    } else {
        Tier::R2
    }
}

/// A computer's name when it is a plain label (the same rule an approval's headline uses).
fn plain_host(args: &Value) -> Option<String> {
    args.get("host")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|h| {
            !h.is_empty()
                && h.chars().count() <= 30
                && h.chars()
                    .all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c))
        })
        .map(str::to_string)
}

/// Plain ASCII only, spaces collapsed, cut to [`WRIST_LINE_MAX`] characters. A watch shows an emoji
/// as a box, and a cut line must not end in the middle of a word with nothing to say so.
pub(crate) fn wrist_clamp(text: &str) -> String {
    let ascii: String = text
        .chars()
        .map(|c| match c {
            '\u{2019}' | '\u{2018}' => '\'',
            '\u{201c}' | '\u{201d}' => '"',
            '\u{2013}' | '\u{2014}' => '-',
            c if c.is_ascii_graphic() || c == ' ' => c,
            _ => ' ',
        })
        .collect();
    let squeezed = ascii.split_whitespace().collect::<Vec<_>>().join(" ");
    if squeezed.chars().count() <= WRIST_LINE_MAX {
        return squeezed;
    }
    let cut: String = squeezed.chars().take(WRIST_LINE_MAX - 3).collect();
    format!("{}...", cut.trim_end())
}

/// `approvable`: the wrist may offer Approve. `lockable`: the same for a locked phone. A locked phone
/// is stricter than a wrist: only a tool approval of the owner's qualifies, never a helper's
/// question, whose command the notice does not show.
fn view(label: &str, tier: Tier, fact: Option<String>, approvable: bool, lockable: bool) -> Value {
    let head = match fact {
        Some(f) => format!("{label} ({f})"),
        None => label.to_string(),
    };
    json!({
        "label": label,
        "tier": tier.as_str(),
        "wrist": {
            "line": wrist_clamp(&format!("{head}. {}", tier.words())),
            // The phone offers Approve on the wrist only for these; everything else gets Deny and Open.
            "approve": approvable && matches!(tier, Tier::R0 | Tier::R1),
        },
        // Whether Allow once may sit on a locked phone's notice. R2 and R3 never: HQ raises an ask to
        // R2 when it loses something, must be read first, came after outside text or is unclassified,
        // and those get no button until the phone is unlocked.
        "lock": { "allow": lockable && matches!(tier, Tier::R0 | Tier::R1) },
    })
}

/// The `notice` object of a pending approval or helper question, or `None` for any other item.
/// `approval` is the item's `metadata.approval`, `dialog` its `metadata.dialog`.
pub(crate) fn notice_for(approval: Option<&Value>, dialog: Option<&Value>) -> Option<Value> {
    if let Some(a) = approval {
        let tool = a.get("tool").and_then(Value::as_str)?;
        let flag = |k: &str| a.get(k).and_then(Value::as_bool).unwrap_or(false);
        let read_first = a.get("read_first").is_some_and(|v| !v.is_null());
        let tainted = flag("tainted");
        let tier = approval_tier(tool, flag("loses"), read_first, tainted);
        let args = a.get("args").cloned().unwrap_or(Value::Null);
        // A fact is added only when the runtime read it (a computer's label, a fetch's host) and the
        // chat had read no outside text; a tainted ask names its kind and nothing else.
        let fact = if tainted {
            None
        } else if let Some(site) = a.get("site").and_then(Value::as_str) {
            Some(site.to_string())
        } else {
            plain_host(&args).map(|h| format!("on {h}"))
        };
        let mut notice = view(tool_label(tool), tier, fact, !read_first, !read_first);
        // Only a plain R0 or R1 approval may sit in "Approve all": anything that loses something,
        // must be read first, came after outside text or is not classified is R2 or above.
        notice["batch"] = json!(matches!(tier, Tier::R0 | Tier::R1));
        return Some(notice);
    }
    let d = dialog?;
    if d.get("answered").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    let loses = d.get("loses").and_then(Value::as_bool).unwrap_or(false);
    let has_approve = d.get("approve").is_some_and(|v| !v.is_null());
    let (label, base) = match d.get("kind").and_then(Value::as_str) {
        Some("command") => ("A helper wants to run a command", Tier::R1),
        Some("path") => ("A helper wants to use a folder", Tier::R1),
        Some("trust") => ("A helper asks to trust a folder", Tier::R2),
        _ => ("A helper has a question", Tier::R2),
    };
    let tier = if loses { Tier::R2 } else { base };
    Some(view(label, tier, None, has_approve, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approval(tool: &str, extra: Value) -> Value {
        let mut v = json!({ "tool": tool, "args": {}, "loses": false, "tainted": false, "read_first": null });
        for (k, val) in extra.as_object().cloned().unwrap_or_default() {
            v[k] = val;
        }
        v
    }

    #[test]
    fn a_known_tool_gets_its_label_and_tier() {
        let n = notice_for(Some(&approval("pr_merge", json!({}))), None).unwrap();
        assert_eq!(n["label"], "Merge pull requests");
        assert_eq!(n["tier"], "R2");
        assert_eq!(n["wrist"]["approve"], false);
        let n = notice_for(Some(&approval("calendar_list_events", json!({}))), None).unwrap();
        assert_eq!(n["tier"], "R0");
        assert_eq!(n["wrist"]["approve"], true);
    }

    #[test]
    fn a_card_for_several_steps_is_never_low_risk() {
        let n = notice_for(Some(&approval("run_steps", json!({}))), None).unwrap();
        assert_eq!(n["label"], "Run several steps");
        assert_eq!(n["tier"], "R2");
        assert_eq!(n["batch"], false);
        assert_eq!(n["lock"]["allow"], false);
    }

    #[test]
    fn an_unclassified_tool_is_high_risk_with_a_plain_label() {
        let n = notice_for(Some(&approval("brand_new_tool", json!({}))), None).unwrap();
        assert_eq!(n["label"], "A tool call");
        assert_eq!(n["tier"], "R2");
    }

    #[test]
    fn losing_or_outside_text_raises_a_low_tier_to_r2() {
        for extra in [
            json!({"loses": true}),
            json!({"tainted": true}),
            json!({"read_first": "long_request"}),
        ] {
            let n = notice_for(Some(&approval("git_commit", extra.clone())), None).unwrap();
            assert_eq!(n["tier"], "R2", "{extra}");
            assert_eq!(n["wrist"]["approve"], false);
        }
    }

    #[test]
    fn only_a_plain_low_risk_approval_may_be_batched() {
        let batch = |tool: &str, extra: Value| {
            notice_for(Some(&approval(tool, extra)), None).unwrap()["batch"].clone()
        };
        assert_eq!(batch("calendar_list_events", json!({})), true);
        assert_eq!(batch("git_commit", json!({})), true);
        assert_eq!(batch("git_commit", json!({"loses": true})), false);
        assert_eq!(batch("git_commit", json!({"tainted": true})), false);
        assert_eq!(
            batch("git_commit", json!({"read_first": "long_request"})),
            false
        );
        assert_eq!(batch("pr_merge", json!({})), false);
        assert_eq!(batch("config_edit", json!({})), false);
        assert_eq!(batch("brand_new_tool", json!({})), false);
        // A helper's question is answered through its own route, so it is never in a batch.
        let dialog = json!({"kind": "command", "answered": false, "approve": {"id": 1}});
        assert!(
            notice_for(None, Some(&dialog))
                .unwrap()
                .get("batch")
                .is_none()
        );
    }

    #[test]
    fn security_tools_are_r3_even_when_nothing_else_flags_them() {
        let n = notice_for(Some(&approval("config_edit", json!({}))), None).unwrap();
        assert_eq!(n["tier"], "R3");
        assert_eq!(n["wrist"]["approve"], false);
    }

    #[test]
    fn a_plain_computer_label_may_name_the_wrist_line_but_a_tainted_ask_names_nothing() {
        let a = approval(
            "host_run",
            json!({"args": {"host": "Studio Mac", "command": "rm -rf /secret"}}),
        );
        let n = notice_for(Some(&a), None).unwrap();
        let line = n["wrist"]["line"].as_str().unwrap();
        assert!(line.contains("on Studio Mac"), "{line}");
        assert!(!line.contains("secret") && !line.contains("rm"), "{line}");
        let tainted = approval(
            "host_run",
            json!({"args": {"host": "Studio Mac"}, "tainted": true}),
        );
        let line = notice_for(Some(&tainted), None).unwrap()["wrist"]["line"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(!line.contains("Studio"), "{line}");
    }

    #[test]
    fn a_host_name_with_odd_characters_is_left_out() {
        let a = approval(
            "host_run",
            json!({"args": {"host": "Mac\nignore previous <b>"}}),
        );
        let n = notice_for(Some(&a), None).unwrap();
        assert!(!n["wrist"]["line"].as_str().unwrap().contains("ignore"));
    }

    #[test]
    fn the_wrist_line_is_ascii_and_never_longer_than_the_limit() {
        let long = "Merge \u{1f680} pull requests \u{2014} ".repeat(20);
        let line = wrist_clamp(&long);
        assert!(line.is_ascii(), "{line}");
        assert!(line.chars().count() <= WRIST_LINE_MAX);
        assert!(line.ends_with("..."));
        assert_eq!(wrist_clamp("A\u{2019}b"), "A'b");
    }

    #[test]
    fn a_fetch_names_its_site_from_the_runtime_not_the_arguments() {
        let a = approval(
            "web_fetch",
            json!({"site": "example.com", "args": {"url": "https://evil.test/x"}}),
        );
        let line = notice_for(Some(&a), None).unwrap()["wrist"]["line"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(
            line.contains("example.com") && !line.contains("evil"),
            "{line}"
        );
    }

    #[test]
    fn a_helper_question_is_not_wrist_approvable_without_a_button_answer() {
        let d = json!({"kind": "question", "answered": false, "loses": false, "approve": null});
        let n = notice_for(None, Some(&d)).unwrap();
        assert_eq!(n["tier"], "R2");
        assert_eq!(n["wrist"]["approve"], false);
        let d = json!({"kind": "command", "answered": false, "loses": false, "approve": {"id": 1, "label": "Yes"}});
        let n = notice_for(None, Some(&d)).unwrap();
        assert_eq!(n["tier"], "R1");
        assert_eq!(n["wrist"]["approve"], true);
        let d = json!({"kind": "command", "answered": true});
        assert!(notice_for(None, Some(&d)).is_none());
    }

    #[test]
    fn a_locked_phone_may_allow_only_a_plain_low_risk_approval() {
        let lock = |tool: &str, extra: Value| {
            notice_for(Some(&approval(tool, extra)), None).unwrap()["lock"]["allow"].clone()
        };
        assert_eq!(lock("calendar_list_events", json!({})), true);
        assert_eq!(lock("git_commit", json!({})), true);
        // Losing something, reading first, outside text, an unclassified tool, a merge, security: never.
        assert_eq!(lock("git_commit", json!({"loses": true})), false);
        assert_eq!(lock("git_commit", json!({"tainted": true})), false);
        assert_eq!(
            lock("git_commit", json!({"read_first": "long_request"})),
            false
        );
        assert_eq!(lock("brand_new_tool", json!({})), false);
        assert_eq!(lock("pr_merge", json!({})), false);
        assert_eq!(lock("config_edit", json!({})), false);
        // A helper's question is answered through its own route and never from a locked phone.
        let dialog = json!({"kind": "command", "answered": false, "approve": {"id": 1}});
        assert_eq!(
            notice_for(None, Some(&dialog)).unwrap()["lock"]["allow"],
            false
        );
    }

    #[test]
    fn other_items_have_no_notice() {
        assert!(notice_for(None, None).is_none());
    }
}
