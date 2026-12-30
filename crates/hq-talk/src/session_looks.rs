//! Looking things up without the person having to wait for it: a question about their own things is
//! looked up while they finish saying it, and only an answer that takes long gets a word in between.

use super::*;
use regex::Regex;
use std::sync::LazyLock;

/// Said while an answer takes long, in turn. None of it is part of the record.
const MEANWHILE: [&str; 4] = [
    "One moment.",
    "Give me a second.",
    "Still with you.",
    "Nearly there.",
];
/// Fewer words than this say too little to look for.
const FEWEST_WORDS: usize = 3;
/// Words that may still come after the look began: the last one is often heard only at the end.
const MAY_FOLLOW: usize = 1;

/// How a question starts, or a wish to talk something over.
static ASKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)
        ^(?:(?:ok|okay|so|and|but|well|hey|hi|hq|yes|no|now|alright|right|then|also|um|uh)\ )*
        (?:what|what's|whats|when|when's|where|where's|who|who's|whose|which|why|how|how's
          |did|do|does|have|has|had|is|are|was|were|am
          |tell\ me|remind\ me\ (?:what|when|where|who|which|why|how|about)|give\ me|show\ me|read\ me
          |(?:let's|let\ us|i\ want\ to|i'd\ like\ to|i\ wanna|can\ we|could\ we|we\ need\ to|i\ need\ to)
           \ (?:\w+\ ){0,2}?(?:talk|brainstorm|discuss|think|go\ over|go\ through|look\ at|figure)
        )\b",
    )
    .expect("a fixed pattern")
});

/// Words for what is theirs, or for where it is kept.
static THEIRS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)\b(?:my|mine|our|ours|we|we've|we're|us|did\ i|do\ i|have\ i|had\ i|am\ i|was\ i|i\ have|i\ had
          |notes?|projects?|plans?|tasks?|meetings?|clients?|documents?|docs?|files?|folders?|e?-?mails?|messages?
          |invoices?|calendar|topics?|proposals?|reports?|contracts?|yesterday|last\ (?:time|week|month))\b",
    )
    .expect("a fixed pattern")
});

/// `text` in small letters with single spaces and no marks between the words.
fn plain(text: &str) -> String {
    let text = text.to_lowercase().replace('’', "'");
    let words = text.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-');
    let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
    words.join(" ")
}

/// Whether `words`, as [`plain`] gives them, ask about something of the person's own. Orders and
/// small talk do not: what HQ holds has nothing to add to them, and it would only leave this
/// machine for nothing when a provider's model answers.
fn asks_about_theirs(words: &str) -> bool {
    words.split(' ').count() >= FEWEST_WORDS && ASKS.is_match(words) && THEIRS.is_match(words)
}

/// A look begun on the person's own words, before the front voice asked for one.
pub(super) struct Ahead {
    pub(super) words: String,
    plain: String,
    look: JoinHandle<Option<String>>,
}

impl Drop for Ahead {
    fn drop(&mut self) {
        self.look.abort();
    }
}

impl Ahead {
    fn begin(desk: Arc<dyn Desk>, words: &str, plain: String, after: Duration) -> Self {
        let text = words.trim().to_string();
        Self {
            words: text.clone(),
            plain,
            look: tokio::spawn(async move {
                tokio::time::sleep(after).await;
                let looked = timeout(LOOK_WITHIN, desk.look(&text)).await;
                let what = looked.ok()?.ok()?;
                has_words(&what).then_some(what)
            }),
        }
    }

    /// Whether it looks for what they turned out to say: `plain`, or all of it but the end.
    fn covers(&self, plain: &str) -> bool {
        plain
            .strip_prefix(self.plain.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
            && plain.split(' ').count() - self.plain.split(' ').count() <= MAY_FOLLOW
    }

    /// What it found, if that comes within `wait`.
    pub(super) async fn found(&mut self, wait: Duration) -> Option<String> {
        timeout(wait, &mut self.look).await.ok()?.ok()?
    }
}

/// The looks begun ahead, and what was last said while an answer took long.
#[derive(Default)]
pub(super) struct Looks {
    ahead: Option<Ahead>,
    /// Words are coming in and the turn is not over.
    pub(super) speaking: bool,
    next_word: usize,
    /// The last answer already had a word in between.
    had_one: bool,
}

/// What was heard of an answer, without the word said in between or the half of it.
pub(super) fn without(meanwhile: Option<&str>, heard: &str) -> String {
    let heard = heard.trim();
    match meanwhile {
        Some(word) if word.starts_with(heard) => String::new(),
        Some(word) => heard.strip_prefix(word).unwrap_or(heard).trim().to_string(),
        None => heard.to_string(),
    }
}

impl Talk {
    /// The words so far. Once they stand still for a moment, what they ask about is looked up.
    pub(super) fn hear_ahead(&mut self, so_far: &str) {
        let words = plain(so_far);
        if !(self.looks.speaking || words.is_empty()) {
            self.looks.speaking = true;
            let model = self.model.clone();
            tokio::spawn(async move { model.soon().await });
        }
        if self.looks.ahead.as_ref().is_some_and(|a| a.plain == words) {
            return;
        }
        let after = Duration::from_millis(self.setup.timing.ahead_ms);
        self.looks.ahead = asks_about_theirs(&words)
            .then(|| Ahead::begin(self.desk.clone(), so_far, words, after));
    }

    /// The look that goes with what they said in the end.
    pub(super) fn looked_ahead(&mut self, text: &str) -> Option<Ahead> {
        let words = plain(text);
        let ahead = self.looks.ahead.take();
        if !asks_about_theirs(&words) {
            return None;
        }
        ahead
            .filter(|a| a.covers(&words))
            .or_else(|| Some(Ahead::begin(self.desk.clone(), text, words, Duration::ZERO)))
    }

    /// When the answer under way has taken so long that a word in between is due.
    pub(super) fn meanwhile_at(&self) -> Option<Instant> {
        let answer = self.answer.as_ref()?;
        let waits = answer.asked.is_some()
            && answer.written.is_empty()
            && answer.meanwhile.is_none()
            && !(answer.over || answer.silent || self.looks.had_one);
        waits.then(|| answer.began + Duration::from_millis(self.setup.timing.meanwhile_ms))
    }

    /// Says a word in between. It is no part of the answer: neither shown as one nor saved.
    pub(super) fn meanwhile(&mut self) {
        let Some(answer) = &mut self.answer else {
            return;
        };
        let line = MEANWHILE[self.looks.next_word % MEANWHILE.len()];
        self.looks.next_word += 1;
        answer.meanwhile = Some(line);
        let _ = self.voice.send(Command::Say {
            reply: answer.reply,
            text: line.to_string(),
        });
    }

    /// Never in two answers one after the other: then it is a habit and no longer a courtesy.
    pub(super) fn had_a_word(&mut self, answer: &Answer) {
        if answer.asked.is_some() {
            self.looks.had_one = answer.meanwhile.is_some();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_question_about_their_own_things_is_looked_up_ahead() {
        for ask in [
            "What did I write about the water tank in my notes?",
            "And when is our next meeting?",
            "So, let's brainstorm about the greenhouse project.",
            "I want to talk through the greenhouse plan",
            "Which documents does it still need?",
            "Remind me what we said about the fence.",
        ] {
            assert!(asks_about_theirs(&plain(ask)), "{ask}");
        }
        for no in [
            "Send my notes to the plumber.",
            "Can you write up our meeting?",
            "I told my sister about it.",
            "What is the capital of Peru?",
            "Remind me to call my sister.",
            "My notes?",
            "Thanks, that helps.",
        ] {
            assert!(!asks_about_theirs(&plain(no)), "{no}");
        }
    }
}
