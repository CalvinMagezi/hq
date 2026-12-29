//! What waits in HQ for the person, as a talk may name it, and which answer a few spoken words are.
//!
//! A question of HQ's own can be answered aloud. Everything else needs a tap, so all a talk can do
//! with it is say that it is there, or turn it down. The words that pick an answer are matched here,
//! by the talk to say back what it understood and by HQ again from the saved line, so what counts is
//! what the person said and never what a model made of it.

use crate::words::{has_words, spoken};
use serde::{Deserialize, Serialize};

/// One thing that waits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    /// What it is, in words that may be said on an open speaker: no name, amount or address.
    pub title: String,
    /// The line HQ's own card carries. Shown, never said.
    #[serde(default)]
    pub about: String,
    /// The question, when a spoken answer counts. Nothing means it needs a tap.
    #[serde(default)]
    pub question: Option<Question>,
    /// It can be turned down by voice.
    #[serde(default)]
    pub declines: bool,
    /// It came up after the talk began, so HQ mentions it by itself.
    #[serde(default)]
    pub new: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub text: String,
    pub options: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub recommended: bool,
}

/// Words that carry no choice of their own.
const FILLERS: [&str; 48] = [
    "hq", "please", "okay", "ok", "um", "uh", "er", "well", "so", "the", "a", "an", "i", "i'd",
    "i'll", "i'm", "we", "we'll", "let's", "let", "us", "go", "with", "for", "it", "it's", "is",
    "think", "say", "pick", "choose", "take", "make", "want", "thanks", "just", "do", "then",
    "sounds", "good", "fine", "works", "suits", "best", "me", "to", "be", "would",
];
/// With one of these there is more to the answer than the name of an option.
const TURNS: [&str; 26] = [
    "not", "no", "don't", "neither", "none", "nor", "but", "or", "if", "unless", "except",
    "instead", "without", "maybe", "what", "why", "how", "when", "who", "which", "where", "can",
    "could", "does", "both", "isn't",
];
const PLACES: [&str; 4] = ["first", "second", "third", "fourth"];
/// Words beside an option's name that still leave it an answer: "Thursday sounds good to me".
const MOST_BESIDE: usize = 4;

/// Figures as words and nothing but words, the way a machine heard them.
fn words(text: &str) -> Vec<String> {
    spoken(text)
        .to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| has_words(w))
        .map(str::to_string)
        .collect()
}

fn without_fillers(words: &[String]) -> Vec<&str> {
    words
        .iter()
        .map(String::as_str)
        .filter(|w| !FILLERS.contains(w))
        .collect()
}

/// Whether `text` is made of `words` and `beside` alone, with at least one of `words`.
fn only_says(text: &str, these: &[&str], beside: &[&str]) -> bool {
    let said = words(text);
    let core = without_fillers(&said);
    core.iter().any(|w| these.contains(w))
        && core.iter().all(|w| these.contains(w) || beside.contains(w))
}

/// Whether `text` says no and nothing else.
pub fn says_no(text: &str) -> bool {
    only_says(text, &["no", "nope", "don't"], &["that", "rather", "not"])
}

fn says_yes(text: &str) -> bool {
    const YES: [&str; 8] = [
        "yes",
        "yeah",
        "yep",
        "yup",
        "sure",
        "definitely",
        "absolutely",
        "correct",
    ];
    only_says(text, &YES, &["ahead", "that", "of", "course"])
}

/// The option `text` picks, when it picks one and says nothing else.
pub fn pick(text: &str, options: &[Choice]) -> Option<usize> {
    let only = |wanted: &dyn Fn(&Choice) -> bool| {
        let mut all = options.iter().enumerate().filter(|(_, o)| wanted(o));
        all.next().filter(|_| all.next().is_none()).map(|(i, _)| i)
    };
    let starts = |o: &Choice, word: &str| words(&o.label).first().is_some_and(|w| w == word);
    if says_yes(text) {
        return only(&|o| starts(o, "yes"));
    }
    if says_no(text) {
        return only(&|o| starts(o, "no"));
    }
    let said = words(text);
    if let Some(place) = place(&said, options.len()) {
        return Some(place);
    }
    let core = without_fillers(&said);
    if matches!(
        core.join(" ").as_str(),
        "recommended"
            | "recommended one"
            | "what you recommend"
            | "one you recommend"
            | "your recommendation"
            | "whatever you recommend"
    ) {
        return only(&|o| o.recommended);
    }
    // The very words of one label settle it, whatever else other labels hold.
    let label = |o: &Choice| words(&o.label);
    if let Some(at) = only(&|o| {
        let label = label(o);
        label == said || without_fillers(&label) == core && !core.is_empty()
    }) {
        return Some(at);
    }
    only(&|o| {
        let label = label(o);
        let label = without_fillers(&label);
        let more = core.iter().filter(|w| !label.contains(w));
        let turned = more.clone().any(|w| TURNS.contains(w));
        if label.is_empty() || core.is_empty() || turned {
            return false;
        }
        // The whole name among other words, or enough of it that no other option has.
        holds(&core, &label) && more.count() <= MOST_BESIDE || holds(&label, &core)
    })
}

/// "The second one", "number two", "option two", "the last one".
fn place(said: &[String], options: usize) -> Option<usize> {
    let core = without_fillers(said);
    let core: Vec<&str> = match core.as_slice() {
        [rest @ .., "one" | "option"]
            if !rest.is_empty() && rest != ["number"] && rest != ["option"] =>
        {
            rest.to_vec()
        }
        all => all.to_vec(),
    };
    let at = match core.as_slice() {
        ["last"] => options.checked_sub(1),
        [word] => PLACES.iter().position(|p| p == word),
        ["number" | "option", word] => ["one", "two", "three", "four"]
            .iter()
            .position(|p| p == word),
        _ => None,
    };
    at.filter(|at| *at < options)
}

/// Whether `part` stands in `whole` as it is, word after word.
fn holds(whole: &[&str], part: &[&str]) -> bool {
    whole.windows(part.len()).any(|w| w == part)
}

fn small_first(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        // "HQ needs" keeps its capitals.
        Some(first) if !letters.as_str().starts_with(char::is_uppercase) => {
            first.to_lowercase().chain(letters).collect()
        }
        _ => text.to_string(),
    }
}

fn listed(all: &[String], last: &str) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., end] => format!("{} {last} {end}", most.join(", ")),
    }
}

/// How HQ begins to read a question out.
pub const QUESTION_OPENS: &str = "I have a question for you.";

/// How a question is read out.
pub fn question_aloud(question: &Question) -> String {
    let labels: Vec<String> = question
        .options
        .iter()
        .map(|o| o.label.trim_end_matches(['.', '?', '!']).to_string())
        .collect();
    let text = question.text.trim();
    let stop = if text.ends_with(['.', '?', '!']) {
        ""
    } else {
        "."
    };
    let yes_or_no = labels.len() == 2
        && labels.iter().any(|l| l.eq_ignore_ascii_case("yes"))
        && labels.iter().any(|l| l.eq_ignore_ascii_case("no"));
    if yes_or_no {
        return format!("{QUESTION_OPENS} {text}{stop}");
    }
    format!("{QUESTION_OPENS} {text}{stop} {}?", listed(&labels, "or"))
}

/// How things that need a tap are named.
pub fn taps_aloud(titles: &[&str]) -> String {
    const NAMED: usize = 3;
    let mut named: Vec<String> = titles.iter().take(NAMED).map(|t| small_first(t)).collect();
    if titles.len() > NAMED {
        named.push(format!("{} more", titles.len() - NAMED));
    }
    let named = listed(&named, "and");
    match titles.len() {
        1 => format!("One thing needs your tap: {named}. It's on your screen."),
        n => format!("{n} things need your tap: {named}. They're on your screen."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices(labels: &[&str]) -> Vec<Choice> {
        labels
            .iter()
            .enumerate()
            .map(|(i, label)| Choice {
                id: format!("o{i}"),
                label: label.to_string(),
                recommended: i == 1,
            })
            .collect()
    }

    #[test]
    fn an_option_is_picked_by_its_name_its_place_or_what_hq_recommends() {
        let days = choices(&["Thursday morning", "Friday at 2", "Leave it for next week"]);
        for (said, at) in [
            ("Thursday morning.", 0),
            ("Thursday", 0),
            ("Let's go with Thursday, please.", 0),
            ("Friday at two", 1),
            ("Friday sounds good to me", 1),
            ("The second one.", 1),
            ("Option two", 1),
            ("Number one", 0),
            ("The last one", 2),
            ("Next week", 2),
            ("Leave it for next week, thanks", 2),
            ("The one you recommend", 1),
        ] {
            assert_eq!(pick(said, &days), Some(at), "{said}");
        }
    }

    #[test]
    fn words_that_say_more_than_an_option_pick_none() {
        let days = choices(&["Thursday morning", "Friday at 2"]);
        for said in [
            "Not Thursday",
            "Thursday or Friday, I don't mind",
            "Thursday, but only after lunch",
            "What was the first one again?",
            "Which one is cheaper?",
            "Both",
            "Yes",
            "No",
            "The third one",
            "What is on in the morning on Friday that week over there?",
            "",
        ] {
            assert_eq!(pick(said, &days), None, "{said}");
        }
        // The same words in two names settle nothing.
        let alike = choices(&["The small pump", "The large pump"]);
        assert_eq!(pick("The pump", &alike), None);
        assert_eq!(pick("Small", &alike), Some(0));
    }

    #[test]
    fn yes_and_no_pick_only_an_option_that_says_so() {
        let plain = choices(&["Yes", "No"]);
        assert_eq!(pick("Yes, please.", &plain), Some(0));
        assert_eq!(pick("Yeah, go ahead", &plain), Some(0));
        assert_eq!(pick("No, don't do that", &plain), Some(1));
        let wordy = choices(&["Yes, archive it", "No, keep it"]);
        assert_eq!(pick("Yes", &wordy), Some(0));
        assert_eq!(pick("Keep it", &wordy), Some(1));
        let two = choices(&["Yes, today", "Yes, tomorrow"]);
        assert_eq!(pick("Yes", &two), None);
        assert_eq!(pick("Tomorrow", &two), Some(1));
    }

    #[test]
    fn what_waits_is_said_in_plain_words() {
        let question = Question {
            text: "Which day suits you".into(),
            options: choices(&["Thursday", "Friday", "Neither."]),
        };
        assert_eq!(
            question_aloud(&question),
            "I have a question for you. Which day suits you. Thursday, Friday or Neither?"
        );
        let plain = Question {
            text: "Shall I archive the old list?".into(),
            options: choices(&["Yes", "No"]),
        };
        assert_eq!(
            question_aloud(&plain),
            "I have a question for you. Shall I archive the old list?"
        );
        assert_eq!(
            taps_aloud(&["Merge pull requests"]),
            "One thing needs your tap: merge pull requests. It's on your screen."
        );
        assert_eq!(
            taps_aloud(&["Delete a note", "HQ update"]),
            "2 things need your tap: delete a note and HQ update. They're on your screen."
        );
        assert!(taps_aloud(&["A", "b", "c", "d", "e"]).contains("c and 2 more"));
    }
}
