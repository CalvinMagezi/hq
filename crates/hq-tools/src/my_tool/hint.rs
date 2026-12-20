//! The one line that points a turn at a tool HQ made for itself.
//!
//! When the person's message uses words the tool was made for (the hints it was proposed with, or
//! its own name), the turn note says so, and the model calls `my_tool run` instead of redoing the
//! job by hand. Inputs are the message and the text of each tool: its name, purpose and hints.
//! Never how often a tool was used or how long ago: what the model sees cannot depend on
//! adoption data (`docs/security/ADOPTION_DATA.md`). Whether a tool is on is the only state read,
//! and a tool that is off is simply not named.

use hq_core::config::HqConfig;
use hq_db::Database;

/// Most tools named in one line.
const MAX_NAMED: usize = 2;
/// Only the start of a long message is read.
const MESSAGE_CHARS: usize = 400;
const PURPOSE_CHARS: usize = 80;

/// What a tool says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub purpose: String,
    pub hints: Vec<String>,
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether `phrase`'s words appear in `message` in a row.
fn mentions(message: &[String], phrase: &str) -> bool {
    let p = words(phrase);
    !p.is_empty() && message.windows(p.len()).any(|w| w == p.as_slice())
}

/// The tools whose hints or name the message uses, in the order given, at most [`MAX_NAMED`].
pub fn pick<'a>(candidates: &'a [Candidate], message: &str) -> Vec<&'a Candidate> {
    let message = words(&message.chars().take(MESSAGE_CHARS).collect::<String>());
    candidates
        .iter()
        .filter(|c| mentions(&message, &c.name) || c.hints.iter().any(|h| mentions(&message, h)))
        .take(MAX_NAMED)
        .collect()
}

/// The line for the turn note, or `None`, which is nearly every turn.
pub fn line(candidates: &[Candidate], message: &str) -> Option<String> {
    let named = pick(candidates, message);
    if named.is_empty() {
        return None;
    }
    let list: Vec<String> = named
        .iter()
        .map(|c| {
            let purpose: String = c.purpose.chars().take(PURPOSE_CHARS).collect();
            format!("{} ({purpose})", c.name)
        })
        .collect();
    Some(format!(
        "Tools HQ made that may fit this message (run one with my_tool, action run): {}",
        list.join("; ")
    ))
}

/// The tools that are on, with the words they were made for. Empty without a database row, so a
/// turn with no self-made tools costs one small query.
pub fn candidates(db: &Database) -> Vec<Candidate> {
    let Ok(states) = hq_db::self_tools::list_states(db) else {
        return Vec::new();
    };
    if states.iter().all(|s| s.is_off()) {
        return Vec::new();
    }
    let Ok(cfg) = HqConfig::load_cached() else {
        return Vec::new();
    };
    cfg.self_tools
        .iter()
        .filter(|t| t.enabled && states.iter().any(|s| s.name == t.name && !s.is_off()))
        .filter_map(|t| {
            let src = hq_db::self_tools::get_source(db, &t.name, &t.digest)
                .ok()
                .flatten()?;
            Some(Candidate {
                name: t.name.clone(),
                purpose: src.purpose,
                hints: src.hints,
            })
        })
        .collect()
}

/// [`line`] over [`candidates`].
pub fn hint_line(db: &Database, message: &str) -> Option<String> {
    line(&candidates(db), message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, hints: &[&str]) -> Candidate {
        Candidate {
            name: name.into(),
            purpose: "Totals the amounts in a statement".into(),
            hints: hints.iter().map(|h| h.to_string()).collect(),
        }
    }

    #[test]
    fn a_hint_or_the_name_in_the_message_names_the_tool() {
        let tools = vec![
            tool("momo-total", &["statement total", "momo sum"]),
            tool("csv-tidy", &["clean up a csv"]),
        ];
        let said = line(&tools, "Can you get the Statement total for November?").unwrap();
        assert!(said.contains("momo-total (Totals the amounts"), "{said}");
        assert!(!said.contains("csv-tidy"), "{said}");
        assert!(line(&tools, "run csv tidy on this please").is_some());
        // A word alone, or the same words apart, is not a mention.
        assert!(line_for(&tools, "what is the total of my statement").is_none());
        assert!(line_for(&tools, "write me a poem").is_none());
        assert!(line_for(&[], "statement total").is_none());
    }

    fn line_for(tools: &[Candidate], message: &str) -> Option<String> {
        line(tools, message)
    }

    #[test]
    fn at_most_two_are_named_and_a_long_message_is_read_only_at_its_start() {
        let tools: Vec<Candidate> = (0..4)
            .map(|i| tool(&format!("tool-{i}"), &["sum"]))
            .collect();
        let said = line(&tools, "sum these").unwrap();
        assert_eq!(said.matches("tool-").count(), 2, "{said}");
        let late = format!("{} sum", "word ".repeat(200));
        assert!(line_for(&tools, &late).is_none());
    }
}
