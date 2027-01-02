//! Whether two remembered sentences say the same thing, or one may have changed the other.
//!
//! No model: words and values only. Two sentences are one fact only when the later one says
//! everything the earlier one said, so nothing true is ever hidden for looking alike. A pair that
//! may be a change ("delivers on Thursdays", then "delivery day is Friday") is only ever asked
//! about. Nothing here retires a memory: the owner does.

use std::collections::HashSet;

use anyhow::Result;
use hq_db::Database;
use hq_db::memories_search::{View, search_any};

use crate::recall::{is_stopword, stem};

/// A sentence longer than this holds more than one fact, so its values cannot be told apart.
const MAX_CHARS: usize = 200;
/// Older memories read when a new one is compared.
const CANDIDATES: i64 = 30;
/// The most questions one new memory raises.
const MAX_ASKED: usize = 2;

const WEEKDAYS: &[&str] = &[
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// "may" is left out: it is a verb far more often than a month.
const MONTHS: &[&str] = &[
    "january",
    "february",
    "march",
    "april",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// Words that say something changed. They are not what the sentence is about.
const CHANGE_WORDS: &[&str] = &[
    "since", "changed", "moved", "switched", "instead", "new", "today", "longer", "actually",
];

/// One sentence reduced to what is compared. Read once and compared many times: recall judges
/// every candidate against every other.
#[derive(Debug, Default)]
pub(crate) struct Sentence {
    /// Characters in the sentence as written.
    chars: usize,
    /// Every meaningful word and value, reduced.
    all: HashSet<String>,
    /// The words that say what it is about: no values, no words about changing.
    subject: HashSet<String>,
    numbers: HashSet<String>,
    weekdays: HashSet<String>,
    months: HashSet<String>,
    /// Whose it is: the words written with a possessive ("Amina's").
    owners: HashSet<String>,
    /// Subject words written with a capital that is not just the start of the sentence.
    names: HashSet<String>,
}

/// Words and numbers, keeping "500,000" and "7:30" each as one value.
fn tokens(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut word = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let between_digits = i > 0
            && chars[i - 1].is_ascii_digit()
            && chars.get(i + 1).is_some_and(char::is_ascii_digit);
        if c.is_alphanumeric() {
            word.push(c);
        } else if between_digits && c == ',' {
            // A thousands separator: the digits stay one number.
        } else if between_digits && (c == '.' || c == ':') {
            word.push(c);
        } else if !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

pub(crate) fn read(text: &str) -> Sentence {
    let mut s = Sentence {
        chars: text.chars().count(),
        ..Sentence::default()
    };
    let written = tokens(text);
    for (i, raw) in written.iter().enumerate() {
        let lower = raw.to_lowercase();
        let possessive = written.get(i + 1).is_some_and(|n| n == "s")
            && (text.contains(&format!("{raw}'s")) || text.contains(&format!("{raw}’s")));
        if lower.chars().any(|c| c.is_ascii_digit()) {
            s.numbers.insert(lower.clone());
            s.all.insert(lower);
            continue;
        }
        if lower.chars().count() < 2 || is_stopword(&lower) {
            continue;
        }
        let word = stem(&lower);
        s.all.insert(word.clone());
        if WEEKDAYS.contains(&word.as_str()) {
            s.weekdays.insert(word);
        } else if MONTHS.contains(&lower.as_str()) {
            s.months.insert(lower);
        } else if !CHANGE_WORDS.contains(&lower.as_str()) {
            if possessive {
                s.owners.insert(word.clone());
            }
            if i > 0 && raw.starts_with(char::is_uppercase) {
                s.names.insert(word.clone());
            }
            s.subject.insert(word);
        }
    }
    s
}

/// Whether `newer` says everything `older` said, so showing only `newer` loses nothing.
pub fn covers(newer: &str, older: &str) -> bool {
    read_covers(&read(newer), &read(older))
}

/// [`covers`] for sentences already read.
pub(crate) fn read_covers(newer: &Sentence, older: &Sentence) -> bool {
    !older.all.is_empty() && older.all.is_subset(&newer.all)
}

/// Two words that are the same subject: equal, or one long stem shared ("deliver", "delivery").
fn same_word(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let shared = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    shared >= 5
}

/// Whether `newer` may have changed what `older` said. A guess to put to the owner, never to act
/// on: it asks when both speak of the same things and hold a different number, day, month or name.
pub fn may_replace(newer: &str, older: &str) -> bool {
    read_may_replace(&read(newer), &read(older))
}

/// [`may_replace`] for sentences already read.
pub(crate) fn read_may_replace(b: &Sentence, a: &Sentence) -> bool {
    if b.chars > MAX_CHARS || a.chars > MAX_CHARS {
        return false;
    }
    if a.all.is_empty() || a.all.is_subset(&b.all) {
        return false;
    }
    // Amina's and Brian's are two facts, however alike they read.
    if !a.owners.is_empty() && !b.owners.is_empty() && a.owners.is_disjoint(&b.owners) {
        return false;
    }
    let only = |x: &Sentence, y: &Sentence| -> Vec<String> {
        x.subject
            .iter()
            .filter(|w| !y.subject.iter().any(|v| same_word(w, v)))
            .cloned()
            .collect()
    };
    let (only_a, only_b) = (only(a, b), only(b, a));
    let shared = a.subject.len() - only_a.len();
    let smaller = a.subject.len().min(b.subject.len());
    if shared < 2 || shared * 2 < smaller {
        return false;
    }
    let differs =
        |x: &HashSet<String>, y: &HashSet<String>| !x.is_empty() && !y.is_empty() && x != y;
    let value_changed = differs(&a.numbers, &b.numbers)
        || differs(&a.weekdays, &b.weekdays)
        || differs(&a.months, &b.months);
    // One name swapped for another in an otherwise matching sentence ("our supplier is ...").
    let name_swapped = shared + 1 >= smaller
        && !only_a.is_empty()
        && !only_b.is_empty()
        && only_a.iter().all(|w| a.names.contains(w))
        && only_b.iter().all(|w| b.names.contains(w));
    value_changed || name_swapped
}

/// Writes down which of the owner's older memories the new one may replace, so the owner can be
/// asked. Returns how many questions were raised.
pub fn note_changes(db: &Database, new_id: i64, summary: &str) -> Result<usize> {
    db.with_conn(|conn| {
        // A note held for review, or not the owner's own, has no say over an older one.
        if hq_db::memory_changes::active_summary(conn, new_id)?.is_none() {
            return Ok(0);
        }
        let mut asked = 0;
        for hit in search_any(conn, summary, View::Recall, CANDIDATES)? {
            if hit.id >= new_id || asked >= MAX_ASKED {
                continue;
            }
            let Some(older) = hq_db::memory_changes::active_summary(conn, hit.id)? else {
                continue;
            };
            if may_replace(summary, &older) {
                hq_db::memory_changes::ask(conn, new_id, hit.id)?;
                asked += 1;
            }
        }
        Ok(asked)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_sentence_that_says_everything_the_earlier_one_did_covers_it() {
        assert!(covers(
            "Sam is paid 200,000 shillings on Friday",
            "Sam is paid on Friday"
        ));
        assert!(covers(
            "Acme delivers on Thursdays.",
            "acme delivers on Thursday"
        ));
        // The shorter one would lose the amount.
        assert!(!covers(
            "Sam is paid on Friday",
            "Sam is paid 200,000 shillings on Friday"
        ));
    }

    /// Pairs that look alike and are both true. None may be hidden.
    #[test]
    fn look_alike_facts_never_cover_each_other() {
        for (a, b) in [
            (
                "Amina's school fees are due on 5 January",
                "Brian's school fees are due on 5 January",
            ),
            ("Sam is paid on Friday", "Sam is paid 200000 shillings"),
            (
                "A crate of eggs from the north farm sells at 12000",
                "A crate of eggs from the south farm sells at 14000",
            ),
        ] {
            assert!(!covers(a, b) && !covers(b, a), "{a} / {b}");
        }
    }

    #[test]
    fn a_changed_value_is_asked_about_even_in_other_words() {
        for (older, newer) in [
            ("The staging port is 7443", "The staging port is 8000"),
            (
                "Acme Feeds delivers on Thursdays",
                "Since March the Acme delivery day is Friday",
            ),
            (
                "The shop rent is 500,000 shillings a month",
                "Landlord raised it: we now pay 650,000 monthly for the shop",
            ),
            (
                "Our feed supplier is Acme",
                "Our feed supplier is Northwind",
            ),
            (
                "Northwind gives a 3% discount on orders above 100 units",
                "Northwind gives a 5% discount on orders above 200 units",
            ),
        ] {
            assert!(may_replace(newer, older), "{older} -> {newer}");
        }
    }

    #[test]
    fn a_new_note_raises_a_question_and_leaves_the_older_note_in_use() {
        let db = Database::open_memory().unwrap();
        let add = |text: &str, status: &str| -> i64 {
            db.with_conn(|c| {
                c.execute(
                    "INSERT INTO memories (content, summary, source, created_at, origin, status)
                     VALUES (?1, ?1, 'chat-turn', '2026-12-01T00:00:00+00:00', 'owner', ?2)",
                    [text, status],
                )?;
                Ok(c.last_insert_rowid())
            })
            .unwrap()
        };
        let old = add("Acme Feeds delivers on Thursdays", "active");
        add("The loan repayment is due on the 15th", "active");
        let held = add("Acme Feeds delivery day is Monday", "review");
        assert_eq!(
            note_changes(&db, held, "Acme Feeds delivery day is Monday").unwrap(),
            0
        );

        let new_text = "Since March the Acme delivery day is Friday";
        let new = add(new_text, "active");
        assert_eq!(note_changes(&db, new, new_text).unwrap(), 1);

        let open = db
            .with_conn(|c| hq_db::memory_changes::recent(c, 0, 10))
            .unwrap();
        assert_eq!((open[0].new_id, open[0].old_id), (new, old));
        let still = db
            .with_conn(|c| hq_db::memory_changes::active_summary(c, old))
            .unwrap();
        assert!(still.is_some(), "only the owner retires a note");
    }

    #[test]
    fn two_separate_facts_are_not_asked_about() {
        for (older, newer) in [
            (
                "Amina's school fees are 300000",
                "Brian's school fees are 400000",
            ),
            ("Sam is paid on Friday", "Sam is paid 200000 shillings"),
            (
                "Amina's school fees are due on 5 January",
                "Brian's school fees are due on 5 January",
            ),
            (
                "Acme Feeds delivers on Thursdays",
                "The loan repayment is due on the 15th",
            ),
            (
                "We buy eggs from the north farm",
                "We buy feed from the town shop",
            ),
            // Said again with more in it: recall shows the fuller one, nothing to ask.
            (
                "Sam is paid on Friday",
                "Sam is paid 200000 shillings on Friday",
            ),
        ] {
            assert!(!may_replace(newer, older), "{older} -> {newer}");
        }
    }
}
