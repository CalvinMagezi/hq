//! Which catalog skills fit a message. Runs on the device: word overlap over names, descriptions
//! and hints, weighted so a word few skills use counts for more than one they all use. No model
//! call, so it costs nothing and works on a phone.

use std::collections::{BTreeMap, BTreeSet};

use crate::skill_model::hint_match::word_boundary_match;

/// Bytes of a message that are read. The ask is at the front; the rest is usually pasted text.
const MAX_SCAN_BYTES: usize = 2_000;

/// What the matcher knows about one skill.
pub(super) struct Card<'a> {
    pub(super) name: &'a str,
    pub(super) description: &'a str,
    pub(super) hints: &'a [String],
}

/// One skill that fits a message.
#[derive(Debug, Clone, Copy)]
pub(super) struct Fit {
    /// Position of the skill in the list given to [`rank`].
    pub(super) index: usize,
    /// Words in the longest hint phrase found in the message as written; 0 when none was.
    pub(super) hint_words: usize,
    score: f32,
}

const NAME_WEIGHT: f32 = 3.0;
const HINT_WEIGHT: f32 = 2.0;
const DESCRIPTION_WEIGHT: f32 = 1.0;
/// A hint phrase found as written beats any amount of loose word overlap.
const PHRASE_SCORE: f32 = 12.0;
/// Least score for a skill with no hint phrase in the message.
const MIN_SCORE: f32 = 6.0;
/// Least score for one shared word that is part of a skill's name.
const MIN_NAME_SCORE: f32 = 4.0;
/// A skill far behind the best one is noise beside it.
const BEHIND_BEST: f32 = 0.6;

/// The skills that fit `message`, best first. Empty for small talk.
pub(super) fn rank(cards: &[Card<'_>], message: &str) -> Vec<Fit> {
    let end = message.floor_char_boundary(MAX_SCAN_BYTES);
    let text = message[..end].to_lowercase();
    let asked = words(&text);
    if cards.is_empty() || asked.is_empty() {
        return Vec::new();
    }

    let weighed: Vec<BTreeMap<String, (f32, bool)>> = cards.iter().map(card_words).collect();
    let mut used_by: BTreeMap<&str, usize> = BTreeMap::new();
    for card in &weighed {
        for word in card.keys() {
            *used_by.entry(word.as_str()).or_default() += 1;
        }
    }
    let total = cards.len() as f32;

    let mut fits: Vec<Fit> = Vec::new();
    for (index, card) in cards.iter().enumerate() {
        let hint_words = card
            .hints
            .iter()
            .filter(|h| !h.is_empty() && word_boundary_match(&text, h))
            .map(|h| h.split_whitespace().count())
            .max()
            .unwrap_or(0);
        let mut score = 0.0;
        let mut shared = 0;
        let mut names_it = false;
        let mut in_name = false;
        for word in &asked {
            let Some(&(weight, strong)) = weighed[index].get(word) else {
                continue;
            };
            let rarity = (1.0 + total / used_by[word.as_str()] as f32).ln();
            score += weight * rarity;
            shared += 1;
            names_it |= strong;
            in_name |= weight >= NAME_WEIGHT;
        }
        if hint_words > 0 {
            score += PHRASE_SCORE + hint_words as f32;
        } else {
            let by_name = in_name && score >= MIN_NAME_SCORE;
            // One shared word is chance unless it is the skill's own name, and two words with
            // none in the name or hints are usually chance too.
            if !by_name && (shared < 2 || !names_it || score < MIN_SCORE) {
                continue;
            }
        }
        fits.push(Fit {
            index,
            hint_words,
            score,
        });
    }

    fits.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| cards[a.index].name.cmp(cards[b.index].name))
    });
    if let Some(best) = fits.first().map(|f| f.score) {
        fits.retain(|f| f.hint_words > 0 || f.score >= best * BEHIND_BEST);
    }
    fits
}

/// Each word of a skill with its heaviest weight, and whether it is in the name or a hint.
fn card_words(card: &Card<'_>) -> BTreeMap<String, (f32, bool)> {
    let mut out: BTreeMap<String, (f32, bool)> = BTreeMap::new();
    let mut add = |text: &str, weight: f32, strong: bool| {
        for word in words(&text.to_lowercase()) {
            let entry = out.entry(word).or_insert((weight, strong));
            entry.0 = entry.0.max(weight);
            entry.1 |= strong;
        }
    };
    add(card.name, NAME_WEIGHT, true);
    for hint in card.hints {
        // A long hint is a sentence someone once said; its filler words say nothing.
        add(hint, HINT_WEIGHT, hint.split_whitespace().count() <= 4);
    }
    add(card.description, DESCRIPTION_WEIGHT, false);
    out
}

/// The distinct words of `text` worth comparing, plural and verb endings removed.
fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3 && !STOP_WORDS.contains(w))
        .map(stem)
        .collect()
}

/// Rough, and the same on both sides of the comparison, which is all that matters.
fn stem(word: &str) -> String {
    let mut w = word;
    for ending in ["ing", "ed"] {
        if let Some(cut) = w.strip_suffix(ending)
            && cut.len() >= 3
        {
            w = cut;
            break;
        }
    }
    if let Some(cut) = w.strip_suffix('s')
        && cut.len() >= 3
        && !cut.ends_with('s')
    {
        w = cut;
    }
    if let Some(cut) = w.strip_suffix('e')
        && cut.len() >= 3
    {
        w = cut;
    }
    w.to_string()
}

/// Words that say nothing about which skill an ask needs.
const STOP_WORDS: &[&str] = &[
    "about",
    "after",
    "again",
    "all",
    "also",
    "and",
    "any",
    "are",
    "ask",
    "asked",
    "asks",
    "been",
    "before",
    "being",
    "but",
    "can",
    "client",
    "could",
    "did",
    "does",
    "doing",
    "done",
    "each",
    "for",
    "from",
    "get",
    "give",
    "going",
    "good",
    "got",
    "had",
    "has",
    "have",
    "her",
    "here",
    "him",
    "his",
    "how",
    "into",
    "its",
    "just",
    "know",
    "let",
    "lets",
    "like",
    "look",
    "make",
    "may",
    "more",
    "most",
    "need",
    "new",
    "not",
    "now",
    "off",
    "one",
    "only",
    "other",
    "our",
    "out",
    "over",
    "own",
    "owner",
    "please",
    "project",
    "really",
    "say",
    "see",
    "she",
    "should",
    "skill",
    "some",
    "something",
    "sure",
    "take",
    "than",
    "thank",
    "thanks",
    "that",
    "the",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "thing",
    "things",
    "this",
    "those",
    "thread",
    "too",
    "two",
    "use",
    "used",
    "using",
    "very",
    "want",
    "was",
    "way",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "why",
    "will",
    "with",
    "work",
    "would",
    "yes",
    "you",
    "your",
];

#[cfg(test)]
mod tests {
    use crate::skills::SkillHintIndex;

    fn shipped() -> SkillHintIndex {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/skills");
        SkillHintIndex::build(&dir)
    }

    /// Asks worded as a person would, none of them copying a hint, against the skills HQ ships.
    /// Up to three names are offered, so the right one only has to be among the first two:
    /// sibling skills (read and change a calendar event) share most of their words.
    #[test]
    fn a_typical_ask_names_the_skill_that_does_it() {
        let index = shipped();
        for (ask, skill) in [
            (
                "can you write me a report on the water project",
                "office-authoring",
            ),
            ("turn these numbers into an excel sheet", "office-authoring"),
            (
                "add a meeting to my calendar on Friday at 3",
                "calendar-creation",
            ),
            ("move the dentist event to next week", "calendar-editing"),
            ("where did my money go last month", "finance-import"),
            ("draw a flowchart of the signup steps", "canvas-design"),
            (
                "compare maize prices in two markets",
                "local-price-research",
            ),
            ("why is HQ so slow, find the root cause", "hq-diagnose"),
            ("research solar dryers for drying fruit", "research"),
            (
                "what is the plumber's phone number in my contacts",
                "contacts-lookup",
            ),
            (
                "review my changes before I open the pull request",
                "hq-review-loop",
            ),
            (
                "break this work down into tasks with acceptance lines",
                "hq-task-brief",
            ),
        ] {
            let fitting = index.fitting(ask);
            assert!(
                fitting.iter().take(2).any(|name| *name == skill),
                "{ask}: {fitting:?}"
            );
        }
    }

    /// An ask with only the subject in it names every skill about that subject.
    #[test]
    fn a_bare_subject_still_finds_the_skill() {
        let index = shipped();
        let fitting = index.fitting("what do I have on the calendar tomorrow");
        assert!(fitting.contains(&"calendar-reading"), "{fitting:?}");
        assert!(
            fitting.iter().all(|name| name.starts_with("calendar-")),
            "{fitting:?}"
        );
    }

    #[test]
    fn small_talk_names_no_skill() {
        let index = shipped();
        for ask in [
            "thanks, that looks good",
            "yes please",
            "ok",
            "good morning, how are you doing today",
            "can you do that again",
            "that worked, well done",
            "what time is it",
        ] {
            let fitting = index.fitting(ask);
            assert!(fitting.is_empty(), "{ask}: {fitting:?}");
        }
    }
}
