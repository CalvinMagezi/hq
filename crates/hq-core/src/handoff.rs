//! Handoffs: finished work that waits for the owner's one tap (`docs/HANDOFFS.md`).
//!
//! HQ gets a code change to the owner through a branch and a pull request: it iterates freely in
//! the branch and the owner decides once. A handoff is the same two steps for work that is not
//! code. HQ builds the thing in a staging place (a vault note, a draft, a shadow ledger), notes
//! the choices it made on its own, and leaves one decision. Nothing outside HQ changes until the
//! owner taps.
//!
//! This module holds only the words and the rules every layer shares: the kinds, the source name
//! of the inbox item, the limits on what a model may write, and the "Assumptions made" block that
//! sits at the top of a deliverable. It reads no store.

use std::fmt;

/// Inbox source of the item a staged handoff raises. Shown on the owner's own devices only (it is
/// in `DEVICE_ONLY_SOURCES`, so no push service carries a title or a draft), and never held back
/// by the nudge budget because the owner has to decide it (it is a proposal, owner only).
pub const SOURCE: &str = "handoff";

/// Every handoff's inbox item has the dedup key `handoff:<id>`.
pub const DEDUP_PREFIX: &str = "handoff:";

/// How long a staged handoff waits before the inbox item lapses. The staged note stays.
pub const WAIT_DAYS: i64 = 30;

/// Longest title, in characters.
pub const MAX_TITLE: usize = 120;
/// Longest summary, in characters. It is the first thing the owner reads.
pub const MAX_SUMMARY: usize = 600;
/// Most assumptions one handoff lists.
pub const MAX_ASSUMPTIONS: usize = 8;
/// Longest single assumption, in characters.
pub const MAX_ASSUMPTION: usize = 240;
/// Longest project or client tag.
pub const MAX_PROJECT: usize = 60;

/// What kind of work is waiting. Each kind says what the owner's tap does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A document, sheet or deck made as a vault note. The tap files it, or replaces the note it
    /// was made to update (the old one goes to the trash).
    Document,
    /// A research brief with its citations, as a vault note. The tap files it.
    Research,
}

impl Kind {
    pub const ALL: &'static [Kind] = &[Kind::Document, Kind::Research];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Document => "document",
            Kind::Research => "research",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| k.as_str() == text)
    }

    /// Whether the staged thing is a vault note the tap can move.
    pub fn is_note(self) -> bool {
        matches!(self, Kind::Document | Kind::Research)
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where a handoff stands. `Staged` is the only state the owner can still decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Staged,
    /// The owner tapped, and what the tap does was done.
    Applied,
    /// The owner said no. The staged note stays where it is.
    Discarded,
    /// HQ staged a newer version under the same key, so this one is no longer the thing to decide.
    Superseded,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Staged => "staged",
            State::Applied => "applied",
            State::Discarded => "discarded",
            State::Superseded => "superseded",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "staged" => State::Staged,
            "applied" => State::Applied,
            "discarded" => State::Discarded,
            "superseded" => State::Superseded,
            _ => return None,
        })
    }
}

/// The marks around the assumptions block, so a second staging replaces it instead of adding one.
pub const BLOCK_OPEN: &str = "<!-- hq:assumptions -->";
pub const BLOCK_CLOSE: &str = "<!-- /hq:assumptions -->";

/// Checks and tidies what a model gave as assumptions: each one a single plain line, none empty,
/// not too long, not too many. The words are the model's, so they stay data (shown, never run).
pub fn clean_assumptions<'a>(
    raw: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for line in raw {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            continue;
        }
        if line.chars().count() > MAX_ASSUMPTION {
            return Err(format!(
                "an assumption is longer than {MAX_ASSUMPTION} characters; say it in one short line"
            ));
        }
        if out.iter().any(|a| a.eq_ignore_ascii_case(&line)) {
            continue;
        }
        out.push(line);
    }
    if out.len() > MAX_ASSUMPTIONS {
        return Err(format!(
            "more than {MAX_ASSUMPTIONS} assumptions; keep the ones the owner would want to correct"
        ));
    }
    Ok(out)
}

/// The block, as markdown. Empty when there is nothing to say: a deliverable that made no choice
/// on its own does not get a heading that claims it did.
pub fn assumptions_block(assumptions: &[String]) -> String {
    if assumptions.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    out.push_str(BLOCK_OPEN);
    out.push_str("\n> **Assumptions made**\n");
    for a in assumptions {
        out.push_str("> - ");
        out.push_str(a);
        out.push('\n');
    }
    out.push_str(BLOCK_CLOSE);
    out.push('\n');
    out
}

/// `note` with its assumptions block set to `assumptions`: put at the top of the body (under any
/// frontmatter) when there is none, replaced in place when there is, and removed when
/// `assumptions` is empty.
pub fn with_assumptions(note: &str, assumptions: &[String]) -> String {
    let block = assumptions_block(assumptions);
    if let (Some(start), Some(end)) = (note.find(BLOCK_OPEN), note.find(BLOCK_CLOSE))
        && start < end
    {
        let after = end + BLOCK_CLOSE.len();
        let rest = note[after..].strip_prefix('\n').unwrap_or(&note[after..]);
        let head = &note[..start];
        if block.is_empty() {
            // Also drop the blank line that separated the block from the body.
            let rest = rest.strip_prefix('\n').unwrap_or(rest);
            return format!("{head}{rest}");
        }
        return format!("{head}{block}{}", spaced(rest));
    }
    if block.is_empty() {
        return note.to_string();
    }
    let (front, body) = split_frontmatter(note);
    format!("{front}{block}{}", spaced(body))
}

/// The assumptions a note carries, in order. Empty when it has no block.
pub fn assumptions_in(note: &str) -> Vec<String> {
    let (Some(start), Some(end)) = (note.find(BLOCK_OPEN), note.find(BLOCK_CLOSE)) else {
        return Vec::new();
    };
    if start >= end {
        return Vec::new();
    }
    note[start + BLOCK_OPEN.len()..end]
        .lines()
        .filter_map(|l| l.trim().strip_prefix(">"))
        .filter_map(|l| l.trim().strip_prefix("- "))
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// A blank line between the block and what follows, unless the body is empty.
fn spaced(body: &str) -> String {
    if body.trim().is_empty() {
        String::new()
    } else {
        format!("\n{}", body.trim_start_matches('\n'))
    }
}

/// Splits a note into its frontmatter (with its closing fence and newline, or empty) and the rest.
fn split_frontmatter(note: &str) -> (&str, &str) {
    let Some(rest) = note.strip_prefix("---\n") else {
        return ("", note);
    };
    let Some(close) = rest.find("\n---") else {
        return ("", note);
    };
    let mut end = 4 + close + 4;
    // Take the newline after the closing fence, if there is one.
    if note[end..].starts_with('\n') {
        end += 1;
    }
    note.split_at(end)
}

/// What the owner's tap does, in one sentence, for a note kind. It is part of the card, so the
/// owner is told what Approve means before pressing it.
pub fn tap_line(target: Option<&str>, replace: bool, staged: Option<&str>) -> String {
    match (target, replace) {
        (Some(t), true) => {
            format!("Approve replaces {t} with this note. The old one goes to the trash.")
        }
        (Some(t), false) => format!("Approve files this note at {t}."),
        (None, _) => match staged {
            Some(s) => format!("Approve marks this as reviewed. The note stays at {s}."),
            None => "Approve marks this as reviewed.".to_string(),
        },
    }
}

/// Said on the card when the session that staged the work had read outside text.
pub const TAINTED_LINE: &str = "Made after HQ read outside text (a web page, an email or a document). Read it before you keep it.";

/// The inbox item's body: the summary, then the assumptions, then what the tap does, so the card
/// reads the same as the top of the note.
pub fn card_body(summary: &str, assumptions: &[String], tap: &str, tainted: bool) -> String {
    let mut out = summary.trim().to_string();
    if !assumptions.is_empty() {
        out.push_str("\n\nAssumptions made:");
        for a in assumptions {
            out.push_str("\n- ");
            out.push_str(a);
        }
    }
    out.push_str("\n\n");
    out.push_str(tap);
    if tainted {
        out.push('\n');
        out.push_str(TAINTED_LINE);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn kinds_and_states_round_trip() {
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.as_str()), Some(*k));
        }
        assert_eq!(Kind::parse("nope"), None);
        for s in [
            State::Staged,
            State::Applied,
            State::Discarded,
            State::Superseded,
        ] {
            assert_eq!(State::parse(s.as_str()), Some(s));
        }
    }

    #[test]
    fn assumptions_are_tidied_and_capped() {
        let cleaned = clean_assumptions(["  Used UGX \n throughout ", "", "used ugx throughout"]);
        assert_eq!(cleaned.unwrap(), lines(&["Used UGX throughout"]));
        let long = "x".repeat(MAX_ASSUMPTION + 1);
        assert!(clean_assumptions([long.as_str()]).is_err());
        let many: Vec<String> = (0..=MAX_ASSUMPTIONS)
            .map(|i| format!("choice {i}"))
            .collect();
        assert!(clean_assumptions(many.iter().map(String::as_str)).is_err());
    }

    #[test]
    fn the_block_goes_under_frontmatter_and_reads_back() {
        let note = "---\ntitle: Q4\n---\n# Q4 plan\n\nBody.\n";
        let out = with_assumptions(note, &lines(&["Used UGX", "Left out Airtel"]));
        assert!(out.starts_with(
            "---\ntitle: Q4\n---\n<!-- hq:assumptions -->\n> **Assumptions made**\n> - Used UGX\n"
        ));
        assert!(out.contains("<!-- /hq:assumptions -->\n\n# Q4 plan"));
        assert_eq!(
            assumptions_in(&out),
            lines(&["Used UGX", "Left out Airtel"])
        );
    }

    #[test]
    fn a_second_staging_replaces_the_block_instead_of_adding_one() {
        let first = with_assumptions("# Plan\n", &lines(&["A"]));
        let second = with_assumptions(&first, &lines(&["B", "C"]));
        assert_eq!(second.matches(BLOCK_OPEN).count(), 1);
        assert_eq!(assumptions_in(&second), lines(&["B", "C"]));
        assert!(second.ends_with("# Plan\n"));
    }

    #[test]
    fn no_assumptions_means_no_block_and_removes_an_old_one() {
        assert_eq!(with_assumptions("# Plan\n", &[]), "# Plan\n");
        let with = with_assumptions("# Plan\n", &lines(&["A"]));
        assert_eq!(with_assumptions(&with, &[]), "# Plan\n");
    }

    #[test]
    fn a_note_without_frontmatter_gets_the_block_first() {
        let out = with_assumptions("Just text\n", &lines(&["A"]));
        assert!(out.starts_with(BLOCK_OPEN));
        assert!(out.ends_with("\nJust text\n"));
    }

    #[test]
    fn the_card_repeats_the_summary_then_the_assumptions_then_the_tap() {
        let tap = tap_line(Some("Notebooks/Plans/q4.md"), false, None);
        let body = card_body("Draft is ready.", &lines(&["Used UGX"]), &tap, false);
        assert_eq!(
            body,
            "Draft is ready.\n\nAssumptions made:\n- Used UGX\n\nApprove files this note at Notebooks/Plans/q4.md."
        );
        let plain = card_body(
            "Draft is ready.",
            &[],
            "Approve marks this as reviewed.",
            true,
        );
        assert!(plain.starts_with("Draft is ready.\n\nApprove"));
        assert!(plain.ends_with(TAINTED_LINE));
    }

    #[test]
    fn the_tap_line_says_when_the_old_note_goes_to_the_trash() {
        let line = tap_line(Some("Notebooks/a.md"), true, Some("Notebooks/s.md"));
        assert!(line.contains("replaces Notebooks/a.md"));
        assert!(line.contains("trash"));
        assert!(tap_line(None, false, Some("Notebooks/s.md")).contains("stays at Notebooks/s.md"));
    }
}
