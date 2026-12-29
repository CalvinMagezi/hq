//! What is said aloud: which part of an answer can go to the voice now, and how written things
//! (figures, times, links, marks) are read out.

use regex::Regex;
use std::sync::LazyLock;

macro_rules! re {
    ($name:ident, $pattern:literal) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("a fixed pattern"));
    };
}

re!(LINK, r"(?:https?://|www\.)\S+");
re!(MD_LINK, r"\[([^\]\n]+)\]\([^)\s]+\)");
re!(THOUSANDS, r"(\d),(\d{3})\b");
re!(CLOCK, r"\b(\d{1,2}):(\d{2})\b");
re!(NTH, r"\b(\d{1,4})(?:st|nd|rd|th)\b");
re!(POINT, r"(\d+)\.(\d+)");
re!(DIGITS, r"\d+");
re!(SPACES, r"\s+");

const SMALL: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];
/// Longer runs of figures are a reference, not an amount: they are read one by one.
const MOST_FIGURES: usize = 12;
/// A full stop after one of these does not end a sentence.
const SHORT_FORMS: [&str; 9] = ["mr", "mrs", "ms", "dr", "vs", "no", "st", "e.g", "i.e"];

fn number(n: u64) -> String {
    let with_rest = |head: String, rest: u64, join: &str| {
        if rest == 0 {
            head
        } else {
            format!("{head}{join}{}", number(rest))
        }
    };
    match n {
        0..20 => SMALL[n as usize].into(),
        20..100 => with_rest(TENS[(n / 10) as usize].into(), n % 10, " "),
        100..1000 => with_rest(format!("{} hundred", number(n / 100)), n % 100, " and "),
        _ => {
            let (size, name) = match n {
                1_000_000_000.. => (1_000_000_000, "billion"),
                1_000_000.. => (1_000_000, "million"),
                _ => (1_000, "thousand"),
            };
            let rest = n % size;
            let join = if (1..100).contains(&rest) {
                " and "
            } else {
                " "
            };
            with_rest(format!("{} {name}", number(n / size)), rest, join)
        }
    }
}

fn one_by_one(figures: &str) -> String {
    let each: Vec<&str> = figures
        .bytes()
        .map(|b| SMALL[usize::from(b - b'0')])
        .collect();
    each.join(" ")
}

fn figures(text: &str) -> String {
    match text.parse() {
        Ok(n) if text.len() <= MOST_FIGURES && !(text.len() > 1 && text.starts_with('0')) => {
            number(n)
        }
        _ => one_by_one(text),
    }
}

fn nth(n: u64) -> String {
    let words = number(n);
    let (head, last) = match words.rsplit_once(' ') {
        Some((head, last)) => (format!("{head} "), last.to_string()),
        None => (String::new(), words),
    };
    let last = match last.as_str() {
        "one" => "first".into(),
        "two" => "second".into(),
        "three" => "third".into(),
        "five" => "fifth".into(),
        "eight" => "eighth".into(),
        "nine" => "ninth".into(),
        "twelve" => "twelfth".into(),
        w if w.ends_with('y') => format!("{}ieth", &w[..w.len() - 1]),
        w => format!("{w}th"),
    };
    head + &last
}

fn clock(hour: &str, minute: &str) -> String {
    let hour = figures(hour);
    match minute.parse::<u64>() {
        Ok(0) => format!("{hour} o'clock"),
        Ok(m @ 1..10) => format!("{hour} oh {}", number(m)),
        Ok(m) => format!("{hour} {}", number(m)),
        Err(_) => hour,
    }
}

/// `text` as it is read out: figures as words, so a voice always says them, and nothing that only
/// makes sense on a screen.
pub fn spoken(text: &str) -> String {
    let t = MD_LINK.replace_all(text, "$1");
    let t = LINK.replace_all(&t, "a link");
    let mut t: String = t
        .chars()
        .map(|c| match c {
            '*' | '_' | '#' | '`' | '|' | '~' | '<' | '>' | '\n' | '\r' | '\t' => ' ',
            '–' | '—' => ',',
            '’' => '\'',
            _ => c,
        })
        .filter(|c| c.is_alphanumeric() || c.is_ascii() || matches!(c, '£' | '€' | '…'))
        .collect();
    while THOUSANDS.is_match(&t) {
        t = THOUSANDS.replace_all(&t, "$1$2").into_owned();
    }
    let t = CLOCK.replace_all(&t, |c: &regex::Captures| clock(&c[1], &c[2]));
    let t = NTH.replace_all(&t, |c: &regex::Captures| {
        c[1].parse().map_or_else(|_| c[1].to_string(), nth)
    });
    let t = t.replace('%', " percent").replace('&', " and ");
    let t = POINT.replace_all(&t, |c: &regex::Captures| {
        format!("{} point {}", figures(&c[1]), one_by_one(&c[2]))
    });
    let t = DIGITS.replace_all(&t, |c: &regex::Captures| figures(&c[0]));
    SPACES.replace_all(t.trim(), " ").replace(" ,", ",")
}

/// The end of the part of `text` that can be said now, if there is one. A whole sentence always
/// can; the `first` part of an answer may also stop at a comma once it is `enough` letters long, so
/// the person hears something sooner.
pub fn ready(text: &str, first: bool, enough: usize) -> Option<usize> {
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let then_space = chars.peek().is_some_and(|(_, n)| n.is_whitespace());
        if c == '\n' && !text[..at].trim().is_empty() {
            return Some(at + 1);
        }
        if !then_space {
            continue;
        }
        let stops = match c {
            '!' | '?' => true,
            '.' => !ends_in_short_form(&text[..at]),
            ',' | ';' | ':' => first && at >= enough,
            _ => false,
        };
        if stops {
            return Some(at + c.len_utf8());
        }
    }
    None
}

fn ends_in_short_form(before: &str) -> bool {
    let last = before.rsplit(char::is_whitespace).next().unwrap_or("");
    let last = last.trim_start_matches(|c: char| !c.is_alphanumeric());
    // A list number ("1.") at the start of a line is not a sentence either.
    last.chars().count() == 1 && last != "I"
        || SHORT_FORMS.iter().any(|s| last.eq_ignore_ascii_case(s))
}

/// Whether there is anything to say or answer in `text`.
pub fn has_words(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

/// What a few words mean to the talk itself. They are matched here and never wait for a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Say no more of this.
    Quiet,
    /// The talk is over.
    Goodbye,
    /// A yes to something that waits for one. Only a tap counts, whatever a model makes of it.
    Approve,
    /// Take back the work last handed to HQ.
    Scratch,
    /// Turn down what HQ just named.
    Decline,
    /// Leave what HQ just named where it is, and go on to the next.
    Later,
    /// Say what waits for them.
    Waiting,
    /// Read the question out again.
    Again,
}

/// The order `text` is, when that is all it is. "Stop the pump" is not one.
pub fn order(text: &str) -> Option<Order> {
    let words: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty() && !matches!(*w, "hq" | "please" | "okay" | "ok" | "um" | "uh"))
        .map(str::to_string)
        .collect();
    match words.join(" ").as_str() {
        "stop" | "stop stop" | "stop talking" | "quiet" | "be quiet" | "shush" | "enough"
        | "that's enough" | "never mind" | "nevermind" => Some(Order::Quiet),
        "scratch that" | "scratch that one" | "cancel that" | "cancel that one"
        | "cancel that job" | "cancel the job" | "stop that job" | "stop the job" => {
            Some(Order::Scratch)
        }
        "goodbye"
        | "bye"
        | "bye bye"
        | "good bye"
        | "end the talk"
        | "end talk"
        | "hang up"
        | "that's all"
        | "that's all thanks"
        | "that's all thank you"
        | "that is all" => Some(Order::Goodbye),
        "decline" | "decline it" | "decline that" | "decline that one" | "no decline it"
        | "no decline that" | "turn it down" | "turn that down" | "turn that one down"
        | "say no to that" | "say no to it" | "say no" | "reject it" | "reject that"
        | "refuse it" | "refuse that" => Some(Order::Decline),
        "later" | "not now" | "maybe later" | "skip" | "skip it" | "skip that"
        | "skip that one" | "leave it" | "leave that" | "leave it for now"
        | "leave it for later" | "next" | "next one" | "the next one" => Some(Order::Later),
        all if WAITING.is_match(all) => Some(Order::Waiting),
        all if AGAIN.is_match(all) => Some(Order::Again),
        _ => approves(&words).then_some(Order::Approve),
    }
}

re!(
    WAITING,
    r"^(?:so |and )?(?:(?:what|what's|what is|what else|what else is|is anything|is there anything|anything|anything else|is something)(?: still)?(?: that's| that is| that)?(?: still)? (?:waiting|waiting for me|waiting on me|waiting in hq|needs me|needs my (?:tap|answer|attention|approval))|(?:what|what else) do you need(?: from me)?|do you need anything(?: else)?(?: from me)?|(?:what|which) (?:cards|questions|requests|approvals) are (?:there|waiting|waiting for me|open)|do you have (?:any|a) questions?(?: for me)?|any questions for me|go through (?:them|what's waiting)|read them(?: out)?(?: to me)?)$"
);

re!(
    AGAIN,
    r"^(?:(?:sorry|wait|hold on|hang on|no|what) ?)*(?:(?:can|could|would) you )?(?:say (?:that|it) again|come again|pardon(?: me)?|repeat (?:that|it|the question)|(?:tell|ask|read) me (?:that|it|the question) again|read (?:that|it|the question) (?:out )?again|(?:i )?(?:didn't|did not|couldn't) (?:quite )?(?:hear|catch|get) (?:that|it|you|the question)|what (?:was|is) the question(?: again)?|what was that(?: again)?|what did you (?:say|ask)(?: me)?)$"
);

/// "Yes, go ahead and approve it", but not "Did they approve the budget?".
fn approves(words: &[String]) -> bool {
    const BEFORE: [&str; 11] = [
        "yes", "yeah", "yep", "sure", "go", "ahead", "and", "just", "i", "you", "can",
    ];
    let mut rest = words
        .iter()
        .map(String::as_str)
        .skip_while(|w| BEFORE.contains(w));
    matches!(rest.next(), Some("approve" | "approved" | "allow")) && rest.count() <= 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_are_read_as_words() {
        for (written, read) in [
            (
                "It is 6.2 million, or 5,600,000.",
                "It is six point two million, or five million six hundred thousand.",
            ),
            (
                "At 14:30 or 15:00 or 9:05.",
                "At fourteen thirty or fifteen o'clock or nine oh five.",
            ),
            (
                "On the 31st, 22nd, 20th, 3rd and 12th.",
                "On the thirty first, twenty second, twentieth, third and twelfth.",
            ),
            (
                "45% of 120.",
                "forty five percent of one hundred and twenty.",
            ),
            ("In 2026", "In two thousand and twenty six"),
            (
                "Call 0700123456",
                "Call zero seven zero zero one two three four five six",
            ),
        ] {
            assert_eq!(spoken(written), read);
        }
        let none = spoken("1 22 333 4,444 5:55 6th 7.89 100000000000000 12:345");
        assert!(!none.contains(|c: char| c.is_ascii_digit()), "{none}");
    }

    #[test]
    fn marks_for_a_screen_are_not_read_out() {
        assert_eq!(
            spoken(
                "**Two** things: see [the note](https://example.com/x) or https://example.com/y 🙂"
            ),
            "Two things: see the note or a link"
        );
        assert_eq!(spoken("Pumps — and tanks"), "Pumps, and tanks");
    }

    #[test]
    fn a_part_is_ready_at_the_end_of_a_sentence() {
        assert_eq!(ready("It closes at five", true, 24), None);
        assert_eq!(
            ready("It closes at five.", true, 24),
            None,
            "more may follow, as in 5.30"
        );
        assert_eq!(ready("It closes at five. And", true, 24), Some(18));
        assert_eq!(ready("It is 6.2 million", true, 24), None);
        assert_eq!(ready("Ask Dr. Okello about it. Then", false, 24), Some(24));
        assert_eq!(ready("First line\nsecond", false, 24), Some(11));
    }

    #[test]
    fn only_the_first_part_stops_at_a_comma_and_only_when_long_enough() {
        let text = "The second one is cheaper over time, because its battery";
        assert_eq!(ready(text, true, 24), Some(36));
        assert_eq!(ready(text, false, 24), None);
        assert_eq!(ready("Yes, it is", true, 24), None);
    }

    #[test]
    fn a_word_that_is_only_an_order_is_taken_as_one() {
        for stop in ["Stop.", "HQ, stop", "okay be quiet please", "Never mind."] {
            assert_eq!(order(stop), Some(Order::Quiet), "{stop}");
        }
        for bye in ["Goodbye!", "That's all, thanks.", "Bye bye"] {
            assert_eq!(order(bye), Some(Order::Goodbye), "{bye}");
        }
        for scratch in ["Scratch that.", "HQ, cancel that please", "Stop the job"] {
            assert_eq!(order(scratch), Some(Order::Scratch), "{scratch}");
        }
        for yes in [
            "Approve it.",
            "Yes, go ahead and approve that one",
            "Allow it",
        ] {
            assert_eq!(order(yes), Some(Order::Approve), "{yes}");
        }
        for no in ["Decline that.", "No, decline it", "Turn that one down"] {
            assert_eq!(order(no), Some(Order::Decline), "{no}");
        }
        for later in ["Not now.", "Skip that one", "Next one please"] {
            assert_eq!(order(later), Some(Order::Later), "{later}");
        }
        for waiting in [
            "What's waiting for me?",
            "HQ, is there anything that needs my tap?",
            "What else is waiting?",
            "Do you need anything from me?",
            "Anything else that needs me?",
        ] {
            assert_eq!(order(waiting), Some(Order::Waiting), "{waiting}");
        }
        for again in [
            "Say that again?",
            "Hold on, I didn't hear that.",
            "Sorry, what was the question?",
            "Can you repeat the question please",
            "I didn't catch that",
            "Pardon?",
        ] {
            assert_eq!(order(again), Some(Order::Again), "{again}");
        }
        for not in [
            "What's waiting for me at the office on Monday?",
            "Repeat the order from last week",
            "I didn't hear from him",
            "Do you need anything from the shop?",
            "Decline the invitation from the school.",
            "Did John approve the budget?",
            "Approve of the plan or not, we go on Friday",
            "Yes, go ahead.",
            "Stop the pump.",
            "Is that all?",
            "",
            "Don't stop",
            "Cancel that meeting on Friday.",
            "Never mind the pump, what about Friday?",
        ] {
            assert_eq!(order(not), None, "{not}");
        }
    }
}
