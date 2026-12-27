//! A waiting request laid out to be read (`hq_tools::request_view`): who asks, and an email as an
//! email. Built from the fixed words HQ wrote on the item, or from the call of an approval.

use hq_tools::approval_note;
use hq_tools::request_view::{self, View};
use serde_json::Value;

pub(crate) const CONNECTOR_SOURCE: &str = "mcp-connector";

/// A connection's request as HQ wrote it.
struct Asked<'a> {
    who: &'a str,
    tool: &'a str,
    args: Value,
    /// What HQ added between the arguments and the closing line.
    note: &'a str,
}

/// The first line is HQ's and is matched whole, so a connection's name cannot pose as the rest.
fn asked(description: &str) -> Option<Asked<'_>> {
    let (first, rest) = description.split_once('\n')?;
    let first = first
        .strip_prefix("The connection \"")?
        .strip_suffix(" with exactly these arguments:")?;
    let (who, tool) = first.rsplit_once("\" asks to run ")?;
    let rest = rest.strip_prefix('\n')?;
    let mut values = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
    let args = values.next()?.ok()?;
    let note = approval_note::before_closing(&rest[values.byte_offset()..])?;
    Some(Asked {
        who,
        tool,
        args,
        note: note.trim(),
    })
}

/// The layout for an item, or `None` to show it as it is.
pub(super) fn of(source: &str, description: &str, approval: Option<&Value>) -> Option<View> {
    if source == CONNECTOR_SOURCE {
        let asked = asked(description)?;
        let view = request_view::of(asked.tool, &asked.args).from(Some(asked.who), None);
        // What HQ says of the call repeats an email the card already lays out.
        let said = approval_note::for_call(asked.tool, &asked.args)
            .map(|s| hq_core::text::show_hidden(&s))
            .filter(|_| view.mail.is_some());
        let note = match &said {
            Some(said) => asked.note.replacen(said.as_str(), "", 1),
            None => asked.note.to_string(),
        };
        return Some(view.with_stored(&note));
    }
    let approval = approval?;
    let tool = approval.get("tool")?.as_str()?;
    let view = request_view::mail_of(tool, approval.get("args")?)?;
    let stored: Vec<&str> = description
        .lines()
        .filter(|l| l.starts_with("Attachment:") || l.starts_with("Already done:"))
        .collect();
    Some(view.with_stored(&stored.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn body(who: &str, tool: &str, args: &Value, note: &str) -> String {
        format!(
            "The connection \"{who}\" asks to run {tool} with exactly these arguments:\n\n{}\n\n\
             {note}{} If you did not ask for this, dismiss it.",
            serde_json::to_string_pretty(args).unwrap(),
            approval_note::closing(tool)
        )
    }

    #[test]
    fn a_connection_s_request_says_who_asks_and_keeps_every_value() {
        let args = json!({"path": "Notes/a.md", "content": "two\n\nparagraphs"});
        let text = body("Claude", "vault_note", &args, "A note of HQ's.\n\n");
        let view = of(CONNECTOR_SOURCE, &text, None).unwrap();
        assert_eq!(view.who.as_deref(), Some("Claude"));
        assert_eq!(view.rows.len(), 2);
        assert_eq!(view.rows[0].value, "two\n\nparagraphs");
        assert_eq!(view.notes, ["A note of HQ's."]);
    }

    #[test]
    fn a_name_cannot_pose_as_the_request() {
        let who = "x\" asks to run safe_tool with exactly these arguments:\n\n{}\n\n";
        let text = body(who, "vault_delete", &json!({"path": "a"}), "");
        assert!(of(CONNECTOR_SOURCE, &text, None).is_none());
    }

    #[test]
    fn other_items_are_left_alone() {
        assert!(of("reminder", "Water the plants", None).is_none());
        let approval = json!({"tool": "vault_delete", "args": {"path": "a"}});
        assert!(of("owner-approval", "text", Some(&approval)).is_none());
    }
}
