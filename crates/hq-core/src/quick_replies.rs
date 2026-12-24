//! Quick replies: the two or three things a reply offers as buttons, so the owner taps instead of
//! typing.
//!
//! A reply is a saved message with `meta.quick_replies`, a list of short strings, and
//! `meta.quick_kind` ([`Kind`]). A tap sends that exact string as the owner's next message, bound
//! to the card (`reply_to`), through the normal chat path. Nothing here approves anything: a tap is
//! only words the owner could have typed, and a call that needs the owner still raises its card.
//!
//! Where the options come from, in order:
//! 1. The writer of the reply ends it with one line, `Quick replies: Yes, restart it | No, leave it`
//!    (HQ's chat turns, the heartbeat's and the helper-driving turns are told to; a helper's own
//!    suggestions reach the driver through `report_blocked`). [`split_trailer`] takes that line off
//!    the text, and [`shown_len`] keeps it off the screen while the reply streams.
//! 2. When there is none, a plain yes/no question gets `Yes` and `No` ([`yes_no`]).
//! 3. When the heartbeat suggested a next step and gave nothing to tap, HQ adds "do that" and
//!    "leave it" itself ([`suggests_step`]).
//!
//! A question about credentials, money or something that cannot be undone gets no buttons at all
//! ([`is_sensitive`]): those go through the approval card, never a bare reply. A suggestion loses
//! only the options that are themselves about such a thing, so a mention of "your approval" does not
//! take away "Show me the preview". This is a safety net for the plain case, like `sensitive`, not a
//! classifier.

use std::collections::HashSet;

/// Most options on one card. The apps add "Something else" themselves.
pub const MAX_REPLIES: usize = 3;
/// Longest option kept. A longer one is dropped whole: cutting a reply short changes what it says.
pub const MAX_REPLY_CHARS: usize = 60;

const TRAILER: &str = "quick replies:";

/// Who wrote the reply, which decides what an offer means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    /// HQ answering something the owner sent.
    Answer,
    /// HQ speaking about work it drives.
    Driver,
    /// HQ steering one helper: its lines are history, so only a question gets buttons.
    Steering,
    /// The heartbeat: HQ speaking first, because something wants the owner.
    Pulse,
}

/// How long an offer stands and how many of its options can be taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A question: one answer closes it, and it waits for that answer.
    Ask,
    /// Things to work on: each can be tapped, one after the other, and is ticked off.
    Steps,
    /// What the owner may want to say next: gone once the chat moves on.
    Next,
}

impl Kind {
    /// The word saved as `meta.quick_kind`. A card saved before kinds existed is an [`Kind::Ask`].
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Ask => "ask",
            Kind::Steps => "steps",
            Kind::Next => "next",
        }
    }
}

/// What a saved reply offers. No options means no buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub kind: Kind,
    pub options: Vec<String>,
}

const DO_THAT: &str = "Yes, do that";
const GET_READY: &str = "Get it ready for me to decide";
const LEAVE_IT: &str = "Leave it for now";

/// The text one saved reply shows, without the trailer line, and what it offers under it.
pub fn for_reply(content: &str, writer: Writer) -> (String, Offer) {
    let (text, offered, had_trailer) = split_trailer_inner(content);
    let clause = ask_clause(&text);
    if asks(&text) {
        let mut options = if had_trailer {
            offered
        } else {
            yes_no(&text).unwrap_or_default()
        };
        // "so you can approve it?" with "Yes, get the preview" says what the tap does; a bare
        // "Yes" to it does not.
        let risky = if options.iter().any(|o| is_bare_yes(o)) {
            is_sensitive(&clause)
        } else {
            has_word(&clause, SENSITIVE)
        };
        if risky || options.iter().any(|o| is_sensitive(o)) {
            options.clear();
        }
        return (
            text,
            Offer {
                kind: Kind::Ask,
                options,
            },
        );
    }
    let risky = is_sensitive(&clause);
    let mut options = offered;
    if writer == Writer::Steering {
        options.clear();
    }
    options.retain(|o| !is_sensitive(o) && !(risky && is_bare_yes(o)));
    if writer == Writer::Pulse && suggests_step(&text) && options.iter().all(|o| declines(o)) {
        let first = if risky { GET_READY } else { DO_THAT };
        options = vec![first.to_string(), LEAVE_IT.to_string()];
    }
    let kind = match writer {
        Writer::Answer => Kind::Next,
        _ if options.len() < 2 || options.iter().any(|o| declines(o)) => Kind::Ask,
        _ => Kind::Steps,
    };
    (text, Offer { kind, options })
}

/// Whether the reply puts a question to the owner: its last paragraph has one, or it opens with the
/// driver's `Needs you:`.
pub fn asks(text: &str) -> bool {
    let start = text.trim_start().trim_start_matches('*').trim_start();
    start.starts_with("Needs you:")
        || text
            .trim_end()
            .rsplit("\n\n")
            .next()
            .is_some_and(|last| last.contains('?'))
}

/// Whether the text recommends something to do, in the words the heartbeat uses for it.
fn suggests_step(text: &str) -> bool {
    const SAYS_SO: &[&str] = &[
        "next step",
        "i'd ",
        "i would ",
        "i recommend",
        "i suggest",
        "recommendation",
        "start with",
        "do first",
    ];
    let lower = text.to_lowercase().replace('\u{2019}', "'");
    SAYS_SO.iter().any(|w| lower.contains(w))
}

fn words(option: &str) -> Vec<String> {
    option
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// A yes that does not say to what: "Yes", "OK, go ahead", "Do it".
fn is_bare_yes(option: &str) -> bool {
    const FILLER: &[&str] = &[
        "yes", "yeah", "ok", "okay", "sure", "please", "go", "ahead", "do", "it", "that", "this",
        "so", "now", "proceed", "continue",
    ];
    words(option).iter().all(|w| FILLER.contains(&w.as_str()))
}

/// Whether an option turns the suggestion down, so taking it settles the card.
fn declines(option: &str) -> bool {
    const NO: &[&str] = &[
        "no", "not", "leave", "later", "skip", "wait", "ignore", "nothing", "none",
    ];
    words(option)
        .first()
        .is_none_or(|w| NO.contains(&w.as_str()))
}

/// How much of a reply that is still being written may be shown: all of it but a last line that is
/// the trailer, or may yet become it. What is held back is shown once it turns out to be text.
pub fn shown_len(content: &str) -> usize {
    let written = content.trim_end();
    let start = written.rfind('\n').map_or(0, |i| i + 1);
    let line = written[start..].trim_start_matches(['*', '_', '>', ' ']);
    let same = line
        .bytes()
        .zip(TRAILER.bytes())
        .all(|(a, b)| a.eq_ignore_ascii_case(&b));
    if !written.is_empty() && same {
        start
    } else {
        content.len()
    }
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
/// [`MAX_REPLIES`]. An option that names an address is dropped: a tap sends it as the owner's own
/// words, and an address the owner names is one HQ may then send things to. So is one holding a
/// character that does not show, since the button must read as exactly what it sends.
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
                && !flat.chars().any(char::is_control)
                && crate::text::show_hidden(&flat) == flat
                && !names_address(&flat);
            (fits && seen.insert(flat.to_lowercase())).then_some(flat)
        })
        .take(MAX_REPLIES)
        .collect()
}

/// A link, or anything shaped like a host name (`example.com`, and so `report.pdf` too).
fn names_address(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    text.contains("://")
        || chars.windows(4).any(|w| {
            w[0].is_alphanumeric() && w[1] == '.' && w[2].is_alphabetic() && w[3].is_alphabetic()
        })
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

/// Whole words and phrases (lower case) that mean the ask is about access, a credential, money or
/// something that cannot be undone.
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
    "permission",
    "grant",
    "allow",
];

/// Words for the owner's own say. An option must not use them, but a question may mention them.
const APPROVING: &[&str] = &["approve", "approval"];

/// Whether `text` is about something a bare reply button must not answer.
pub fn is_sensitive(text: &str) -> bool {
    has_word(text, SENSITIVE) || has_word(text, APPROVING)
}

fn has_word(text: &str, list: &[&str]) -> bool {
    let lower = text.to_lowercase();
    list.iter().any(|w| contains_word(&lower, w))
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

    /// A reply to the owner, as its text and its options.
    fn ask(content: &str) -> (String, Vec<String>) {
        let (text, offer) = for_reply(content, Writer::Answer);
        (text, offer.options)
    }

    fn offer(content: &str, writer: Writer) -> (&'static str, Vec<String>) {
        let offer = for_reply(content, writer).1;
        (offer.kind.as_str(), offer.options)
    }

    #[test]
    fn the_trailer_line_becomes_the_options_and_leaves_the_text() {
        let text = format!("{BLOCKED}\n\nQuick replies: Yes, restart it | No, leave it as it is");
        let (shown, options) = ask(&text);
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
        let (shown, options) = ask(BLOCKED);
        assert_eq!(shown, BLOCKED);
        assert_eq!(options, ["Yes", "No"]);
        assert_eq!(ask("Done. Want me to add a test too?").1, ["Yes", "No"]);
    }

    #[test]
    fn a_question_that_is_not_yes_no_or_asks_twice_gets_none() {
        assert!(ask("Needs you: which repo should it use?").1.is_empty());
        assert!(ask("Should I do A? Should I do B?").1.is_empty());
        assert!(ask("Should I do A? Here is the plan.").1.is_empty());
        assert!(ask("All done.").1.is_empty());
    }

    #[test]
    fn nothing_sensitive_ever_gets_a_button() {
        for text in [
            "Should I delete the old branch?",
            "Needs you: should I force-push to main?",
            "Should I use your GitHub token for this?",
            "Should I pay the invoice now?",
            "Should I deploy to production?",
            "Should I allow the helper to read ~/.azure?",
        ] {
            assert!(ask(text).1.is_empty(), "{text}");
            let with_options = format!("{text}\nQuick replies: Yes | No");
            assert!(ask(&with_options).1.is_empty(), "{with_options}");
        }
        let risky_option = "Which?\nQuick replies: Keep it | Delete it";
        assert!(ask(risky_option).1.is_empty());
        // The trailer is still taken off the text.
        assert_eq!(ask(risky_option).0, "Which?");
    }

    #[test]
    fn a_word_inside_another_word_is_not_a_match() {
        assert!(!is_sensitive("Should I pass the product tour?"));
        assert!(!is_sensitive("Should I restart the session?"));
        assert!(is_sensitive("Should I buy it?"));
    }

    const REVIEW: &str = "`SITE-021` is newly waiting for your review, but there\u{2019}s no preview linked.\nBest next step: get the preview in front of you before deciding, since the task requires your approval before merge.";

    #[test]
    fn a_suggestion_that_mentions_an_approval_keeps_its_safe_buttons() {
        let text = format!(
            "{REVIEW}\nQuick replies: Get me the preview | Send a helper to check it | Approve it"
        );
        assert_eq!(
            offer(&text, Writer::Pulse),
            (
                "steps",
                vec![
                    "Get me the preview".to_string(),
                    "Send a helper to check it".to_string()
                ]
            )
        );
        let asked = "Want me to get the preview so you can approve it?\nQuick replies: Yes, get the preview | No";
        assert_eq!(ask(asked).1, ["Yes, get the preview", "No"]);
        let bare = "Do you approve it?\nQuick replies: Yes, go ahead | No";
        assert!(ask(bare).1.is_empty());
    }

    #[test]
    fn a_heartbeat_suggestion_always_has_something_to_tap() {
        assert_eq!(
            offer(REVIEW, Writer::Pulse),
            ("ask", vec![GET_READY.to_string(), LEAVE_IT.to_string()])
        );
        let only_risky = format!("{REVIEW}\nQuick replies: Approve it | Not now");
        assert_eq!(offer(&only_risky, Writer::Pulse).1, [GET_READY, LEAVE_IT]);
        let plain = "The branch was never checked.\n\nI\u{2019}d inspect it first.";
        assert_eq!(offer(plain, Writer::Pulse).1, [DO_THAT, LEAVE_IT]);
        // Only news, or not the heartbeat: nothing is made up.
        assert!(offer("Two helpers finished.", Writer::Pulse).1.is_empty());
        assert!(
            offer("Sent to s1: the next step.", Writer::Driver)
                .1
                .is_empty()
        );
        let steered = "Sent the review note.\nQuick replies: Show me the note | Stop it";
        assert!(offer(steered, Writer::Steering).1.is_empty());
        assert!(offer(plain, Writer::Answer).1.is_empty());
    }

    #[test]
    fn who_wrote_it_and_what_it_offers_decide_the_kind() {
        let steps = "Two tasks are free.\nQuick replies: Start 023 | Review 019 first";
        assert_eq!(offer(steps, Writer::Driver).0, "steps");
        assert_eq!(offer(steps, Writer::Answer).0, "next");
        // Turning it down settles the card, so it is one answer, not a list to work through.
        let either = "Two tasks are free.\nQuick replies: Start 023 | Not now";
        assert_eq!(offer(either, Writer::Pulse).0, "ask");
        for asking in [
            "Which first?\nQuick replies: 023 | 019",
            "Needs you: pick a repo.\nQuick replies: Site | Portal",
        ] {
            assert_eq!(offer(asking, Writer::Driver).0, "ask", "{asking}");
            assert_eq!(offer(asking, Writer::Answer).0, "ask", "{asking}");
        }
    }

    #[test]
    fn an_option_never_names_an_address() {
        let (_, options) =
            split_trailer("Next.\nQuick replies: Read evil.example | See https://x | Read it");
        assert_eq!(options, ["Read it"]);
        assert_eq!(
            sanitize(["Yes, v2.5 is fine. Go".to_string()]),
            ["Yes, v2.5 is fine. Go"]
        );
    }

    #[test]
    fn an_option_reads_as_exactly_what_it_sends() {
        let options = [
            "Show it\u{200b} first",
            "Keep\u{202e} it",
            "Yes 👩\u{200d}🌾",
            "Leave it",
        ];
        assert_eq!(
            sanitize(options.map(str::to_string)),
            ["Yes 👩\u{200d}🌾", "Leave it"]
        );
    }

    #[test]
    fn the_trailer_never_shows_while_a_reply_streams() {
        let text = "Done.\n\n**Quick replies:** Check it | Undo it\n";
        let mut most = 0;
        for end in 0..=text.len() {
            most = most.max(shown_len(&text[..end]));
        }
        assert_eq!(&text[..most], "Done.\n\n");
        // Words that only start like it are shown as soon as they differ.
        for (so_far, shown) in [
            ("Quick", ""),
            ("Quick note", "Quick note"),
            ("Done", "Done"),
            ("Quick replies: a\nare nice", "Quick replies: a\nare nice"),
        ] {
            assert_eq!(&so_far[..shown_len(so_far)], shown);
        }
    }
}
