//! A request laid out to be read (`hq_tools::request_view`): who asks, and an email as an email,
//! with how it ended once answered. Built from the call HQ kept beside the card, or from the call
//! of an approval. A card with neither is shown in its own words.

use hq_db::connector_requests::HeldCall;
use hq_tools::approval_note;
use hq_tools::request_view::{self, View};
use serde_json::Value;

/// The layout of a connection's kept call.
fn connector(held: &HeldCall) -> View {
    let why = held.why.as_deref();
    let mut view = request_view::of(&held.tool, &held.args).from(Some(&held.from), why);
    // What HQ says of a call repeats an email the card already lays out.
    if view.mail.is_none()
        && let Some(said) = approval_note::for_call(&held.tool, &held.args)
    {
        view.notes.push(hq_core::text::show_hidden(&said));
    }
    match held.stored.as_deref() {
        Some(stored) if stored.lines().any(|l| l.starts_with("Attachment:")) => {
            view.with_stored(stored)
        }
        Some(stored) => {
            let note = approval_note::stored_note(stored);
            view.notes.push(hq_core::text::show_hidden(&note));
            view
        }
        None => view,
    }
}

/// The layout for an item, or `None` to show it as it is.
pub(super) fn of(held: Option<&str>, description: &str, approval: Option<&Value>) -> Option<View> {
    if let Some(held) = held.and_then(|h| serde_json::from_str::<HeldCall>(h).ok()) {
        return Some(connector(&held));
    }
    let approval = approval?;
    let tool = approval.get("tool")?.as_str()?;
    let view = request_view::laid_out(tool, approval.get("args")?)?;
    let stored: Vec<&str> = description
        .lines()
        .filter(|l| l.starts_with("Attachment:") || l.starts_with("Already done:"))
        .collect();
    Some(view.with_stored(&stored.join("\n")))
}

/// What became of an answered request, in a sentence. `None` while it waits, or when there is
/// nothing to add to Approved or Declined.
pub(super) fn outcome(
    held: Option<&str>,
    state: &str,
    run: Option<&str>,
    detail: Option<&str>,
    note: Option<&str>,
) -> Option<String> {
    let held: HeldCall = serde_json::from_str(held?).ok()?;
    let detail = detail.map(str::trim).filter(|d| !d.is_empty());
    let because = |lead: &str| match detail {
        Some(detail) => format!("{lead}: {}", hq_core::text::show_hidden(detail)),
        None => format!("{lead}."),
    };
    match (state, run) {
        ("engaged", Some("ok")) => Some("It ran after you allowed it.".into()),
        ("engaged", Some("error")) => Some(because("You allowed it, and it failed")),
        ("engaged", Some("refused")) => Some(because("You allowed it, and HQ did not run it")),
        ("engaged", _) => Some(format!(
            "You allowed it. It has not run yet: {} has to send it again.",
            held.from
        )),
        ("dismissed", _) => note
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(|n| format!("You told {}: {}", held.from, hq_core::text::show_hidden(n))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn held(tool: &str, args: Value, stored: Option<&str>) -> String {
        serde_json::to_string(&HeldCall {
            from: "Claude".into(),
            tool: tool.into(),
            args,
            stored: stored.map(str::to_string),
            why: Some("to file the note".into()),
        })
        .unwrap()
    }

    #[test]
    fn a_connection_s_request_says_who_asks_why_and_keeps_every_value() {
        let args = json!({"path": "Notes/a.md", "content": "two\n\nparagraphs"});
        let kept = held("vault_note", args, None);
        let view = of(Some(&kept), "", None).unwrap();
        assert_eq!(view.who.as_deref(), Some("Claude"));
        assert_eq!(view.why.as_deref(), Some("to file the note"));
        assert_eq!(view.rows.len(), 2);
        assert_eq!(view.rows[0].value, "two\n\nparagraphs");
    }

    #[test]
    fn stored_text_stays_on_the_card() {
        let kept = held("vault_note", json!({}), Some("line one\nline two"));
        let view = of(Some(&kept), "", None).unwrap();
        assert!(view.notes.iter().any(|n| n.contains("line one\nline two")));
    }

    #[test]
    fn a_card_with_no_kept_call_is_left_alone() {
        assert!(of(None, "Water the plants", None).is_none());
        let approval = json!({"tool": "vault_delete", "args": {"path": "a"}});
        assert!(of(None, "text", Some(&approval)).is_none());
    }

    #[test]
    fn an_answer_says_what_came_of_it() {
        let kept = held("vault_delete", json!({}), None);
        let said = |state, run, detail, note| outcome(Some(&kept), state, run, detail, note);
        assert_eq!(said("pending", None, None, None), None);
        assert!(
            said("engaged", None, None, None)
                .unwrap()
                .contains("Claude")
        );
        assert_eq!(
            said("engaged", Some("error"), Some("no such note"), None).as_deref(),
            Some("You allowed it, and it failed: no such note")
        );
        assert_eq!(
            said("dismissed", None, None, Some("not today")).as_deref(),
            Some("You told Claude: not today")
        );
    }
}
