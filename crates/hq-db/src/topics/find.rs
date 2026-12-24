//! Which topics some words are about: what HQ looks through when it needs a topic it was not given
//! (`topic_read` with `find`, `session_search`'s `topics`), and the check that a new topic is not
//! one there already is.
//!
//! The router ([`super::route`]) answers a different question, "which one topic is this message
//! about, given the talk so far", and says nothing when it is not sure. This ranks every topic,
//! settled ones too, by four signs: the words of its name, line, summary and tasks, each weighted by
//! how rare it is among the topics; its name said in full; how close its meaning is, when the
//! on-device model made a vector; and how many of its messages hold the words. Nothing leaves the
//! device and no model is called.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use rusqlite::Connection;

use super::route::{self, Sig, terms_of};
use super::store::{self, TopicRow};
use crate::chat_search::{Filters, topic_match_counts};
use crate::search::cosine_similarity;

const W_WORDS: f64 = 0.45;
const W_NAME: f64 = 0.25;
const W_MEANING: f64 = 0.35;
const W_SAID: f64 = 0.25;
/// What a word that only starts like one of the topic's ("web" and "website") is worth.
const PREFIX: f64 = 0.7;
const PREFIX_CHARS: usize = 3;
/// Cosine at which a meaning match starts to count, and the span to a full match: as the router's.
const COS_FLOOR: f64 = 0.15;
const COS_SPAN: f64 = 0.50;
/// The score a topic needs, and the share of the best one's.
const MIN_SCORE: f64 = 0.15;
const MIN_SHARE: f64 = 0.35;

/// A topic the words are about.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub topic: TopicRow,
    /// Messages of it that hold the words.
    pub said: i64,
    pub score: f64,
}

/// The words of a search with their meaning, when the on-device model made one.
#[derive(Debug, Clone, Copy, Default)]
pub struct Meaning<'a> {
    pub vector: &'a [f32],
    pub model: &'a str,
}

/// The topics of the main chat `text` is about, best first, at most `limit`.
pub fn find(
    conn: &Connection,
    text: &str,
    meaning: Option<Meaning<'_>>,
    limit: usize,
) -> Result<Vec<Found>> {
    let Some(main) = crate::chat::find_main_thread(conn)? else {
        return Ok(Vec::new());
    };
    let sigs = route::signatures(conn, &main.thread_id, meaning.map_or("", |m| m.model))?;
    let words = terms_of(text);
    let said: HashMap<String, i64> = if words.is_empty() {
        HashMap::new()
    } else {
        topic_match_counts(
            conn,
            &words.join(" "),
            &Filters {
                limit: 100,
                ..Filters::default()
            },
        )?
        .into_iter()
        .collect()
    };
    let mut ranked = rank(&sigs, &words, &said, meaning.map(|m| m.vector));
    ranked.truncate(limit);
    let mut out = Vec::new();
    for (id, score) in ranked {
        if let Some(topic) = store::get(conn, &id)? {
            let said = said.get(&id).copied().unwrap_or(0);
            out.push(Found { topic, said, score });
        }
    }
    Ok(out)
}

fn starts_alike(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short.chars().count() >= PREFIX_CHARS && long.starts_with(short)
}

/// How well `word` matches the topic's words: in full, by its start, or not.
fn hit(word: &str, own: &HashSet<String>) -> f64 {
    if own.contains(word) {
        1.0
    } else if own.iter().any(|o| starts_alike(word, o)) {
        PREFIX
    } else {
        0.0
    }
}

fn rank(
    sigs: &[Sig],
    words: &[String],
    said: &HashMap<String, i64>,
    vector: Option<&[f32]>,
) -> Vec<(String, f64)> {
    let own: Vec<HashSet<String>> = sigs
        .iter()
        .map(|s| terms_of(&s.text).into_iter().collect())
        .collect();
    let n = sigs.len() as f64;
    // A word no topic holds says nothing about which one is meant.
    let weights: Vec<(&String, f64)> = words
        .iter()
        .filter_map(|w| {
            let df = own.iter().filter(|o| hit(w, o) > 0.0).count() as f64;
            (df > 0.0).then(|| (w, (1.0 + (n + 1.0) / (df + 0.5)).ln()))
        })
        .collect();
    let known: f64 = weights.iter().map(|(_, w)| w).sum();
    let most_said = said.values().copied().max().unwrap_or(0) as f64;
    let mut out: Vec<(String, f64)> = sigs
        .iter()
        .zip(&own)
        .map(|(sig, own)| {
            let matched: f64 = weights.iter().map(|(w, idf)| idf * hit(w, own)).sum();
            let by_words = if known > 0.0 { matched / known } else { 0.0 };
            let named = name_share(sig, words);
            let by_meaning = match (vector, sig.vector.as_deref()) {
                (Some(m), Some(v)) if m.len() == v.len() => {
                    ((f64::from(cosine_similarity(m, v)) - COS_FLOOR) / COS_SPAN).clamp(0.0, 1.0)
                }
                _ => 0.0,
            };
            let by_said = said
                .get(&sig.topic_id)
                .map_or(0.0, |c| (*c as f64 / most_said).sqrt());
            let score =
                W_WORDS * by_words + W_NAME * named + W_MEANING * by_meaning + W_SAID * by_said;
            (sig.topic_id.clone(), score)
        })
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let best = out.first().map_or(0.0, |f| f.1);
    out.retain(|(_, s)| *s >= MIN_SCORE && *s >= MIN_SHARE * best);
    out
}

/// How much of the topic's name was said.
fn name_share(sig: &Sig, words: &[String]) -> f64 {
    let name = terms_of(&sig.name);
    if name.is_empty() {
        return 0.0;
    }
    let spoken: HashSet<String> = words.iter().cloned().collect();
    name.iter().map(|w| hit(w, &spoken)).sum::<f64>() / name.len() as f64
}

/// The live topic a new name would only repeat: the same tag (or one it once had), or the same
/// meaningful words in any order.
pub fn same_name(conn: &Connection, name: &str) -> Result<Option<TopicRow>> {
    let tag = store::slug(name);
    if !tag.is_empty()
        && let Some(t) = store::resolve(conn, &tag)?
    {
        return Ok(Some(t));
    }
    let words = |n: &str| terms_of(n).into_iter().collect::<HashSet<_>>();
    let wanted = words(name);
    if wanted.is_empty() {
        return Ok(None);
    }
    Ok(store::list(conn, None, None, 500)?
        .into_iter()
        .find(|t| words(&t.name) == wanted))
}

#[cfg(test)]
mod tests {
    use super::super::filing;
    use super::super::store::NameSource;
    use super::super::testkit::migrated;
    use super::*;
    use rusqlite::params;

    /// Topics as a real chat leaves them: some with a summary, some with only messages, one settled.
    fn chat() -> Connection {
        let conn = migrated();
        let main = crate::chat::main_thread(&conn).unwrap().thread_id;
        let topics: &[(&str, &[&str], Option<&str>)] = &[
            (
                "Shop website",
                &["The staging link works", "Which hosting plan is cheaper?"],
                Some("Launch waits on a hosting plan. The designer sent two invoices."),
            ),
            (
                "School fees",
                &[
                    "Term two is due on 12 January",
                    "The bursar wants a receipt",
                ],
                Some("Second instalment is due in January."),
            ),
            (
                "Water tank repair",
                &[
                    "The plumber comes on Tuesday",
                    "The pump leaks near the valve",
                ],
                None,
            ),
            (
                "Coffee suppliers",
                &["Two of three quotes are in", "The Mbale beans are cheaper"],
                None,
            ),
        ];
        for (name, said, summary) in topics {
            let t = store::create(&conn, &main, name, NameSource::Owner, None).unwrap();
            let mut last = String::new();
            for text in *said {
                last = crate::chat::add_message(&conn, &main, "user", text)
                    .unwrap()
                    .message_id;
                filing::file(&conn, &last, &t.id, filing::Source::Composer).unwrap();
            }
            if let Some(s) = summary {
                super::super::summary::save(&conn, &t.id, s, s, &last, false, "m").unwrap();
            }
        }
        conn.execute(
            "UPDATE topics SET state = 'settled' WHERE tag = 'school-fees'",
            params![],
        )
        .unwrap();
        conn
    }

    fn tags(conn: &Connection, text: &str) -> Vec<String> {
        find(conn, text, None, 5)
            .unwrap()
            .into_iter()
            .map(|f| f.topic.tag)
            .collect()
    }

    #[test]
    fn everyday_words_find_the_topic_they_are_about() {
        let conn = chat();
        for (asked, wanted) in [
            ("the website", "shop-website"),
            (
                "where are we with the shop site and its hosting",
                "shop-website",
            ),
            ("did the designer invoice us", "shop-website"),
            // Settled, and never named in full.
            ("when is the second instalment due", "school-fees"),
            ("what did the bursar say", "school-fees"),
            // Known only from what was said in it: no summary was ever written.
            ("is the plumber still coming", "water-tank-repair"),
            ("the pump", "water-tank-repair"),
            ("how much were the beans from Mbale", "coffee-suppliers"),
        ] {
            assert_eq!(
                tags(&conn, asked).first().map(String::as_str),
                Some(wanted),
                "{asked}: {:?}",
                find(&conn, asked, None, 5).unwrap()
            );
        }
    }

    #[test]
    fn words_about_nothing_here_find_nothing() {
        let conn = chat();
        for asked in ["helicopter lessons", "what is it", "", "thanks"] {
            assert!(tags(&conn, asked).is_empty(), "{asked}");
        }
    }

    #[test]
    fn meaning_alone_finds_a_topic_that_shares_no_word() {
        let conn = chat();
        let sigs = route::signatures(
            &conn,
            &crate::chat::main_thread(&conn).unwrap().thread_id,
            "m",
        )
        .unwrap();
        for s in &sigs {
            let v = if s.tag == "coffee-suppliers" {
                [1.0, 0.0]
            } else {
                [0.0, 1.0]
            };
            route::save_vector(&conn, &s.topic_id, "m", &s.hash, &v).unwrap();
        }
        let meaning = Meaning {
            vector: &[0.9, 0.1],
            model: "m",
        };
        let got = find(&conn, "espresso", Some(meaning), 5).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].topic.tag, "coffee-suppliers");
    }

    #[test]
    fn a_new_name_that_only_repeats_a_topic_is_that_topic() {
        let conn = chat();
        for name in ["Shop Website", "website for the shop", "#school-fees"] {
            assert!(same_name(&conn, name).unwrap().is_some(), "{name}");
        }
        for name in ["Shop", "Garden", "???"] {
            assert!(same_name(&conn, name).unwrap().is_none(), "{name}");
        }
    }
}
