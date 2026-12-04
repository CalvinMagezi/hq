//! Quick replies: the two or three answers a question card offers as buttons, so the owner taps
//! instead of typing.
//!
//! A reply is a saved message with `meta.quick_replies`, a list of short strings. A tap sends that
//! exact string as the owner's next message, bound to the card (`reply_to`), through the normal
//! chat path. Nothing here approves anything: a tap is only words the owner could have typed.
//!
//! Where the options come from, in order:
//! 1. The writer of the reply ends it with one line, `Quick replies: Yes, restart it | No, leave it`
//!    (HQ's chat turns and the helper-driving turns are told to; a helper's own suggestions reach
//!    the driver through `report_blocked`). [`split_trailer`] takes that line off the text.
//! 2. When there is none, a plain yes/no question gets `Yes` and `No` ([`yes_no`]).
//!
//! Anything that touches approvals, credentials, money or something that cannot be undone gets no
//! buttons at all ([`is_sensitive`]): those go through the approval card, never a bare reply. This
//! is a safety net for the plain case, like `sensitive`, not a classifier.

use std::collections::HashSet;

/// Most options on one card. The apps add "Something else" themselves.
pub const MAX_REPLIES: usize = 3;
/// Longest option kept. A longer one is dropped whole: cutting a reply short changes what it says.
pub const MAX_REPLY_CHARS: usize = 60;

const TRAILER: &str = "quick replies:";

/// The options one saved reply carries, and the text it shows without the trailer line.
pub fn for_reply(content: &str) -> (String, Vec<String>) {
    let (text, offered, had_trailer) = split_trailer_inner(content);
    let options = if had_trailer {
        offered
    } else {
        yes_no(&text).unwrap_or_default()
    };
    if options.is_empty()
        || is_sensitive(&ask_clause(&text))
        || options.iter().any(|o| is_sensitive(o))
    {
        return (text, Vec::new());
    }
    (text, options)
}

/// `content` without a final `Quick replies: a | b` line, and the sanitized options on it.
pub fn split_trailer(content: &str) -> (String, Vec<String>) {
    let (text, options, _) = split_trailer_inner(content);
    (text, options)
}

fn split_trailer_inner(content: &str) -> (String, Vec<String>, bool) {
    let trimmed = content.trim_end();
    let (head, last) = match trimmed.rfind('\n') {
        Some(i) => (&trimmed[..i], &trimmed[i + 1..]),
        None => ("", trimmed),
    };
    let line = last.trim().trim_start_matches(['*', '_', '>', ' ']);
    let is_trailer = line
        .get(..TRAILER.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(TRAILER));
    if !is_trailer {
        return (content.to_string(), Vec::new(), false);
    }
    let options = sanitize(line[TRAILER.len()..].split('|').map(str::to_string));
    (head.trim_end().to_string(), options, true)
}

/// One line each, no markup around it, nothing empty, over-long or repeated, at most
/// [`MAX_REPLIES`].
pub fn sanitize(options: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    options
        .into_iter()
        .filter_map(|o| {
            let flat = o.split_whitespace().collect::<Vec<_>>().join(" ");
            let flat = flat
                .trim_matches(|c: char| {
                    c.is_whitespace() || matches!(c, '*' | '_' | '`' | '"' | '\'' | '[' | ']')
                })
                .to_string();
            let fits = !flat.is_empty()
                && flat.chars().count() <= MAX_REPLY_CHARS
                && !flat.chars().any(char::is_control);
            (fits && seen.insert(flat.to_lowercase())).then_some(flat)
        })
        .take(MAX_REPLIES)
        .collect()
}

/// The text of the question the reply ends with: its last paragraph, from the last sentence or
/// clause break. A card that names a login in passing ("`gh` login is unreadable; should I
/// restart?") is judged by what it asks, not by what it mentions.
fn ask_clause(text: &str) -> String {
    let last = text.trim_end().rsplit("\n\n").next().unwrap_or("").trim();
    let cut = [". ", "; ", ": ", "\n", "! "]
        .iter()
        .filter_map(|b| last.rfind(b).map(|i| i + b.len()))
        .max()
        .unwrap_or(0);
    last[cut..].trim().to_string()
}

const YES_NO_OPENERS: &[&str] = &[
    "should i ",
    "should we ",
    "shall i ",
    "shall we ",
    "do you want ",
    "would you like ",
    "want me to ",
    "may i ",
    "can i go ahead",
    "is it ok ",
    "is it okay ",
    "ok to ",
    "okay to ",
];

/// `Yes` and `No` when the reply ends in one plain yes/no question and nothing else is asked in
/// its last paragraph.
pub fn yes_no(text: &str) -> Option<Vec<String>> {
    let trimmed = text.trim_end().trim_end_matches(['*', '_', '`', ')', '"']);
    if !trimmed.ends_with('?') {
        return None;
    }
    let last = trimmed.rsplit("\n\n").next().unwrap_or("");
    if last.matches('?').count() != 1 {
        return None;
    }
    let clause = ask_clause(trimmed).to_lowercase();
    let clause = clause
        .trim_start_matches(['*', '_', '`', ' '])
        .trim_start_matches("and ")
        .trim_start_matches("so ")
        .trim_start_matches("also ")
        .trim_start_matches("then ")
        .trim_start_matches("but ");
    YES_NO_OPENERS
        .iter()
        .any(|o| clause.starts_with(o))
        .then(|| vec!["Yes".to_string(), "No".to_string()])
}

/// Whole words and phrases (lower case) that mean the ask is about an approval, a credential,
/// money or something that cannot be undone.
const SENSITIVE: &[&str] = &[
    "delete",
    "deleting",
    "remove",
    "removing",
    "wipe",
    "erase",
    "purge",
    "drop",
    "destroy",
    "overwrite",
    "force",
    "force-push",
    "revoke",
    "rm -rf",
    "password",
    "passphrase",
    "token",
    "secret",
    "secrets",
    "credential",
    "credentials",
    "api key",
    "private key",
    "ssh",
    "sign in",
    "log in",
    "pay",
    "payment",
    "purchase",
    "buy",
    "spend",
    "charge",
    "billing",
    "refund",
    "transfer",
    "production",
    "prod",
    "deploy",
    "approve",
    "approval",
    "permission",
    "grant",
    "allow",
];

/// Whether `text` is about something a bare reply button must not answer.
pub fn is_sensitive(text: &str) -> bool {
    let lower = text.to_lowercase();
    SENSITIVE.iter().any(|w| contains_word(&lower, w))
}

fn contains_word(haystack: &str, word: &str) -> bool {
    let mut from = 0;
    while let Some(i) = haystack[from..].find(word) {
        let start = from + i;
        let end = start + word.len();
        let before = haystack[..start].chars().next_back();
        let after = haystack[end..].chars().next();
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        if edge(before) && edge(after) {
            return true;
        }
        from = start + haystack[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCKED: &str = "Needs you: `hs-github-copilot` committed 3 blog posts on `feat/hq-blogposts`, but `bun install` failed with 403 to registry.npmjs.org (the approved egress needs a session restart to apply) and `gh` login is unreadable; should I restart the session on `feat/hq-blogposts` so it can run `bun install`, lint, build, and open the PR?";

    #[test]
    fn the_trailer_line_becomes_the_options_and_leaves_the_text() {
        let text = format!("{BLOCKED}\n\nQuick replies: Yes, restart it | No, leave it as it is");
        let (shown, options) = for_reply(&text);
        assert_eq!(shown, BLOCKED);
        assert_eq!(options, ["Yes, restart it", "No, leave it as it is"]);
    }

    #[test]
    fn markup_around_the_trailer_and_the_options_is_ignored() {
        let (shown, options) =
            split_trailer("Which one?\n**Quick replies:** `Staging` | \"Neither\" | Staging");
        assert_eq!(shown, "Which one?");
        assert_eq!(options, ["Staging", "Neither"]);
    }

    #[test]
    fn at_most_three_short_options_are_kept() {
        let long = "x".repeat(MAX_REPLY_CHARS + 1);
        let (_, options) = split_trailer(&format!("Pick.\nQuick replies: A | B | {long} | C | D"));
        assert_eq!(options, ["A", "B", "C"]);
    }

    #[test]
    fn a_trailer_in_the_middle_of_a_reply_is_text() {
        let text = "Quick replies: are nice.\nBut this is the end.";
        assert_eq!(split_trailer(text), (text.to_string(), Vec::new()));
    }

    #[test]
    fn a_plain_yes_no_question_gets_yes_and_no() {
        let (shown, options) = for_reply(BLOCKED);
        assert_eq!(shown, BLOCKED);
        assert_eq!(options, ["Yes", "No"]);
        assert_eq!(
            for_reply("Done. Want me to add a test too?").1,
            ["Yes", "No"]
        );
    }

    #[test]
    fn a_question_that_is_not_yes_no_or_asks_twice_gets_none() {
        assert!(
            for_reply("Needs you: which repo should it use?")
                .1
                .is_empty()
        );
        assert!(for_reply("Should I do A? Should I do B?").1.is_empty());
        assert!(for_reply("Should I do A? Here is the plan.").1.is_empty());
        assert!(for_reply("All done.").1.is_empty());
    }

    #[test]
    fn nothing_sensitive_ever_gets_a_button() {
        for ask in [
            "Should I delete the old branch?",
            "Needs you: should I force-push to main?",
            "Should I use your GitHub token for this?",
            "Should I pay the invoice now?",
            "Should I deploy to production?",
            "Should I allow the helper to read ~/.azure?",
        ] {
            assert!(for_reply(ask).1.is_empty(), "{ask}");
            let with_options = format!("{ask}\nQuick replies: Yes | No");
            assert!(for_reply(&with_options).1.is_empty(), "{with_options}");
        }
        let risky_option = "Which?\nQuick replies: Keep it | Delete it";
        assert!(for_reply(risky_option).1.is_empty());
        // The trailer is still taken off the text.
        assert_eq!(for_reply(risky_option).0, "Which?");
    }

    #[test]
    fn a_word_inside_another_word_is_not_a_match() {
        assert!(!is_sensitive("Should I pass the product tour?"));
        assert!(!is_sensitive("Should I restart the session?"));
        assert!(is_sensitive("Should I buy it?"));
    }
}
