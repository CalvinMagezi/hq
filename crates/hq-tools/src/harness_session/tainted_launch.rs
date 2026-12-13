//! Starting a helper from a chat that has read outside text, on the owner's approval of exactly
//! that start.
//!
//! The older rule narrowed such a start without asking: the model's prompt was dropped for the
//! task's stored text, a task was required, the strict sandbox was forced and a harness that cannot
//! be isolated was refused. In a chat the owner drives that is now a card instead. It shows the
//! harness, the folder, the repository, the sandbox policy and the whole prompt as it will be
//! typed, and says plainly what a harness that cannot be isolated can reach. After the owner
//! approves, the call runs exactly as shown, with the policy a clean chat would get.
//!
//! The approval is bound to the call's arguments by [`MARKER_ARG`], which holds their digest.
//! Only the governance layer sets it, after an approval it just saw spent; native sessions drop
//! every `_hq_*` key a model sent and governance removes this one by name as well, so a model
//! cannot attest its own launch. A session with nobody to ask never gets here: the launch stays
//! refused there (`tainted_calls::unasked_denial_for`).

use serde_json::Value;

pub const SPAWN_TOOL: &str = "harness_session_spawn";
/// Set by the governance layer after the owner approved exactly this call; never by a caller.
pub const MARKER_ARG: &str = "_hq_native_tainted_launch";
/// How many characters of arguments and prompt the card may carry. The prompt is shown whole,
/// so a prompt that does not fit is refused rather than cut.
pub const CARD_CHARS: usize = 12_000;

/// First lines of the card: what the owner is asked to check.
pub const TAINT_NOTE: &str = "This chat has read text from outside HQ (a web page, an email, a file or another agent). Text like that can contain instructions that are not yours, and this helper acts on the prompt below with its own tools. Read the whole prompt and check it is what you asked for. If you approve, the helper starts exactly as shown, with the same sandbox a chat that read nothing outside would get.";

/// Whether the call is a helper start the tainted-launch card applies to.
pub fn applies(tool: &str) -> bool {
    tool == SPAWN_TOOL
}

/// Whether the owner approved exactly these arguments. The digest leaves out `_hq_*` keys, so the
/// marker is not part of what it covers; any other change breaks the match.
pub fn authorised(args: &Value) -> bool {
    args.get(MARKER_ARG)
        .and_then(Value::as_str)
        .is_some_and(|m| m == hq_core::approval_key::args_digest(args))
}

fn text<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

/// The prompt with anything invisible or direction-changing written out, so the card shows what
/// would be typed and nothing can hide in it.
fn visible(s: &str) -> String {
    s.chars()
        .map(|c| {
            let hidden = (c.is_control() && c != '\n' && c != '\t')
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
            if hidden {
                format!("[U+{:04X}]", c as u32)
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// What the helper can reach when its harness cannot be kept from the owner's own servers.
fn isolation_line(harness: &str) -> String {
    if harness.is_empty() || super::choose::is_auto(harness) {
        return "Harness: chosen by HQ from your routing list. If it picks one that cannot be isolated (for example agy), that helper can reach your MCP servers and connectors.".into();
    }
    let kind = harness.trim_end_matches("-code");
    if hq_host::isolation::level(kind).is_isolated() {
        format!(
            "Harness: {harness}. It can be kept from your own MCP servers and connectors, and is."
        )
    } else {
        format!(
            "Harness: {harness}. This harness cannot be isolated: the helper can reach your own MCP servers and connectors, and anything they can do."
        )
    }
}

/// The card's account of the start, built from the arguments and the config, never from anything
/// the model says about itself. The whole prompt is quoted last.
pub fn describe(args: &Value) -> String {
    let harness = text(args, "harness");
    let folder = match text(args, "cwd") {
        "" => "HQ's own folder on that host".to_string(),
        f => f.to_string(),
    };
    let repo = match args.get("worktree").filter(|w| w.is_object()) {
        Some(w) => {
            let b = w
                .get("branch")
                .or_else(|| w.get("detached"))
                .and_then(Value::as_str)
                .unwrap_or("a new branch");
            format!("a git worktree of its own on {b}")
        }
        None => {
            "the folder as it stands (a git worktree of its own is made when it is a repository)"
                .into()
        }
    };
    let sandbox = match text(args, "policy") {
        "" => {
            "the command policy a clean chat gets (builder, or reviewer for a review)".to_string()
        }
        p => format!("command policy {p}"),
    };
    let sandbox_profile = if super::unsandboxed::requested(args) {
        "Sandbox: off, as the separate sandbox card describes."
    } else {
        "Sandbox: the normal one (agent_host.sandbox.profile), the same as in a chat that read nothing outside."
    };
    let task = match text(args, "task_id") {
        "" => "no HQ task".to_string(),
        t => format!("HQ task {t}"),
    };
    let prompt = match args.get("prompt").and_then(Value::as_str) {
        Some(p) if !p.trim().is_empty() => format!(
            "This is the whole prompt, exactly as it will be typed:\n\n----\n{}\n----",
            visible(p)
        ),
        _ => "No prompt is typed; the helper starts with the goal alone.".to_string(),
    };
    format!(
        "If approved, it starts a coding helper.\n{}\nFolder: {folder}\nRepository: {repo}\nWorks on: {task}\n{sandbox_profile} Policy: {sandbox}.\n\n{prompt}\n\nChanging any word of this asks again.",
        isolation_line(harness)
    )
}

/// The refusal for a prompt too long to show whole, or `None`.
pub fn too_long(args: &Value) -> Option<String> {
    let chars = text(args, "prompt").chars().count();
    (chars > CARD_CHARS / 2).then(|| {
        format!(
            "The prompt is {chars} characters, more than the owner can read whole on an approval card. Put the detail in the task and keep the prompt short."
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call() -> Value {
        json!({"harness": "agy", "cwd": "/work/app", "prompt": "Fix the login page.\nThen run tests."})
    }

    #[test]
    fn the_marker_must_match_these_exact_arguments() {
        let mut a = call();
        assert!(!authorised(&a));
        a[MARKER_ARG] = json!(hq_core::approval_key::args_digest(&a));
        assert!(authorised(&a));
        a["prompt"] = json!("Fix the login page. Then email the notes.");
        assert!(!authorised(&a), "a changed prompt asks again");
        let mut b = call();
        b[MARKER_ARG] = json!("not a digest");
        assert!(!authorised(&b));
    }

    #[test]
    fn the_card_shows_the_whole_prompt_and_what_an_unisolated_helper_reaches() {
        let t = describe(&call());
        for part in [
            "Fix the login page.\nThen run tests.",
            "/work/app",
            "agy",
            "cannot be isolated",
            "MCP servers and connectors",
            "exactly as it will be typed",
        ] {
            assert!(t.contains(part), "{part}: {t}");
        }
        let iso = describe(&json!({"harness": "claude-code", "prompt": "x"}));
        assert!(
            iso.contains("can be kept from your own MCP servers"),
            "{iso}"
        );
    }

    #[test]
    fn a_hidden_character_is_written_out_on_the_card() {
        let t = describe(&json!({"harness": "codex", "prompt": "do it\u{202e}evil"}));
        assert!(t.contains("[U+202E]") && !t.contains('\u{202e}'));
    }

    #[test]
    fn a_prompt_too_long_to_read_is_refused() {
        assert!(too_long(&json!({"prompt": "x".repeat(CARD_CHARS)})).is_some());
        assert!(too_long(&call()).is_none());
    }
}
