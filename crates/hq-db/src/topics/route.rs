//! Which topic an owner's message is about, worked out on the device with no model
//! (`docs/plans/topic-context-switching.md`).
//!
//! [`route`] is a pure function: a message, one signature per topic, the topic the owner was on a
//! moment ago, and the clock go in; a ranked guess with a confidence band comes out. The signals,
//! cheapest and most certain first:
//!
//! 1. **explicit**: the message was sent from inside a topic, answers a filed message, or names a
//!    `#tag`;
//! 2. **words**: how much of what the message says, weighted by how rare each word is among the
//!    topics, appears in a topic's signature (its name, summary line and summary, and the titles of
//!    its open tasks);
//! 3. **meaning**: the on-device embedding of the message against the topic's, when both exist;
//! 4. **carry-over**: the topic of the message before, fading with the time since;
//! 5. **work**: a short follow-up leans toward a topic with something waiting on the owner or a
//!    helper running.
//!
//! The weights and thresholds below are first guesses. They are tuned on `topic_route_log`, which
//! the shadow mode fills without ever showing the guess to a model.
//!
//! A guess is data about the owner's chat, so it is derived, device-only, and never says more than
//! topic ids, scores and counts. Scoring may read anything on the device (a tainted summary, an
//! HQ-made name) because the result is only an id; what a model may be *shown* about a topic is
//! decided where the card is written (`trust`, `summary`), never here.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};

use super::store::{self, NameSource};
use crate::search::{bytes_to_embedding, cosine_similarity, embedding_to_bytes};

/// Share of a topic's score that comes from the words.
const W_WORDS: f64 = 0.5;
/// Share that comes from the meaning, when both vectors exist. Without it the words count for
/// [`NO_MEANING_SCALE`] of the whole instead.
const W_MEANING: f64 = 0.5;
const NO_MEANING_SCALE: f64 = 0.8;
/// How much the topic of the message before adds, and how much for a short follow-up.
const W_CARRY: f64 = 0.30;
const W_CARRY_FOLLOW_UP: f64 = 0.70;
/// What a topic with something waiting on the owner adds to a short follow-up.
const W_WORK: f64 = 0.10;
/// The topic of the message before loses half its pull every this many minutes.
const CARRY_HALF_LIFE_MIN: f64 = 20.0;
/// Each message that only inherited the carry-over makes the next one's pull this much weaker.
const CARRY_CHAIN_DECAY: f64 = 0.85;
/// What a name or tag spoken in full adds to the words.
const NAME_BONUS: f64 = 0.30;
/// Words score at which a message counts as carrying its own anchors.
const ANCHORED: f64 = 0.35;
/// The informative words (their summed weight) that make a word match count in full.
const WORDS_MASS: f64 = 3.0;
/// Cosine at and above which a meaning match starts to count, and the span to a full match.
const COS_FLOOR: f64 = 0.15;
const COS_SPAN: f64 = 0.50;

/// Score a topic needs, and the lead over the next, to be `Confident`.
pub const CONFIDENT: f64 = 0.75;
pub const MARGIN: f64 = 0.15;
/// Score a topic needs to be `Maybe`.
pub const MAYBE: f64 = 0.45;
/// To leave the topic the owner was on, another topic must beat it by this much.
pub const SWITCH_MARGIN: f64 = 0.15;
/// A second topic is named when it scores at least this share of the first.
const SECOND_SHARE: f64 = 0.8;
/// Most words a message may have and still be a short follow-up.
const FOLLOW_UP_WORDS: usize = 6;
/// How long a route log row is kept.
pub const LOG_KEEP_DAYS: i64 = 90;

pub const SIG_EXPLICIT: u8 = 1;
pub const SIG_WORDS: u8 = 4;
pub const SIG_MEANING: u8 = 8;
pub const SIG_CARRY: u8 = 16;
pub const SIG_WORK: u8 = 32;

/// How sure the router is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
    /// The owner said which topic.
    Certain,
    Confident,
    Maybe,
    None,
}

impl Band {
    pub fn as_str(self) -> &'static str {
        match self {
            Band::Certain => "certain",
            Band::Confident => "confident",
            Band::Maybe => "maybe",
            Band::None => "none",
        }
    }
}

/// What the router knows about one topic.
#[derive(Debug, Clone)]
pub struct Sig {
    pub topic_id: String,
    pub tag: String,
    pub name: String,
    /// Name, tag words, summary line and summary, open task titles.
    pub text: String,
    pub hash: String,
    /// The embedding of `text`, when it is stored for this model and this text.
    pub vector: Option<Vec<f32>>,
    /// Something waits on the owner in this topic, or a helper of it is running.
    pub waiting: bool,
}

/// The topic the owner was on, from the newest route that settled on one.
#[derive(Debug, Clone, PartialEq)]
pub struct Focus {
    pub topic_id: String,
    pub at: DateTime<Utc>,
    /// Messages in a row that kept this topic on carry-over alone.
    pub chain: u32,
}

/// One message to route.
#[derive(Debug, Clone, Copy)]
pub struct Input<'a> {
    pub text: &'a str,
    /// The message's embedding, when the on-device model made one in time.
    pub vector: Option<&'a [f32]>,
    /// A topic id the message was sent from inside, or filed under by answering a filed message.
    pub explicit: Option<&'a str>,
    pub now: DateTime<Utc>,
}

/// The router's answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub primary: Option<(String, f64)>,
    pub secondary: Option<(String, f64)>,
    pub band: Band,
    /// What the router would have chosen without the explicit signal.
    pub blind: Option<(String, f64)>,
    pub explicit: Option<String>,
    pub carry: Option<String>,
    pub signals: u8,
    pub gap_minutes: Option<i64>,
    pub words: usize,
    pub topics_seen: usize,
}

impl Route {
    fn empty(words: usize, topics_seen: usize) -> Self {
        Route {
            primary: None,
            secondary: None,
            band: Band::None,
            blind: None,
            explicit: None,
            carry: None,
            signals: 0,
            gap_minutes: None,
            words,
            topics_seen,
        }
    }
}

// ─── Words ──────────────────────────────────────────────────────────────────

const STOP: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "from", "into", "are", "was", "were", "will",
    "would", "could", "should", "can", "not", "but", "you", "your", "our", "his", "her", "its",
    "they", "them", "their", "have", "has", "had", "does", "did", "doing", "done", "what", "when",
    "where", "which", "who", "whom", "how", "why", "all", "any", "some", "more", "most", "much",
    "many", "also", "just", "like", "need", "want", "let", "get", "got", "make", "see", "say",
    "tell", "give", "please", "thanks", "thank", "okay", "yes", "now", "then", "than", "about",
    "there", "here", "out", "off", "one", "two", "use", "using", "tomorrow", "today", "again",
    "still", "really", "very", "too", "own", "same", "other", "another",
];

/// Words that open a message leaning on the one before it.
const CONTINUES: &[&str] = &[
    "and", "also", "ok", "okay", "yes", "yeah", "no", "then", "so", "but", "that", "those", "it",
    "same", "again", "what", "how", "why", "when", "do", "does", "did", "can", "could", "go",
    "sure", "fine", "great", "good", "thanks",
];

fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// A cheap reduction so "fees" meets "fee". English only, applied to both sides.
fn stem(word: &str) -> String {
    let n = word.chars().count();
    if n > 4 {
        if let Some(b) = word.strip_suffix("ies") {
            return format!("{b}y");
        }
        if let Some(b) = word.strip_suffix('s')
            && !b.ends_with('s')
        {
            return b.to_string();
        }
    }
    word.to_string()
}

/// The meaningful words of a text, reduced and without repeats.
pub fn terms_of(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in words_of(text) {
        let digit = w.chars().all(|c| c.is_ascii_digit());
        if (w.chars().count() < 3 && !(digit && w.len() >= 2)) || STOP.contains(&w.as_str()) {
            continue;
        }
        let s = stem(&w);
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// A short message that leans on the one before it: few words, or one that opens like a reply.
pub fn is_follow_up(text: &str) -> bool {
    let words = words_of(text);
    words.len() <= FOLLOW_UP_WORDS
        || words
            .first()
            .is_some_and(|w| CONTINUES.contains(&w.as_str()) && words.len() <= FOLLOW_UP_WORDS * 2)
}

/// Stable across Rust versions, unlike `DefaultHasher`.
pub fn fnv1a(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

// ─── Scoring ────────────────────────────────────────────────────────────────

struct Scored {
    idx: usize,
    words: f64,
    meaning: Option<f64>,
    carry: f64,
    work: f64,
    score: f64,
}

/// Routes one message. Pure: the same inputs give the same answer.
pub fn route(sigs: &[Sig], focus: Option<&Focus>, input: &Input<'_>) -> Route {
    let words = words_of(input.text).len();
    if sigs.is_empty() {
        return Route::empty(words, 0);
    }
    let query = terms_of(input.text);
    let sig_terms: Vec<HashSet<String>> = sigs
        .iter()
        .map(|s| terms_of(&s.text).into_iter().collect())
        .collect();
    // How rare each query word is among the topics. A word in no topic says nothing about which.
    let n = sigs.len() as f64;
    let idf: HashMap<&str, f64> = query
        .iter()
        .filter_map(|t| {
            let df = sig_terms.iter().filter(|s| s.contains(t)).count();
            (df > 0).then(|| (t.as_str(), (1.0 + (n + 1.0) / (df as f64 + 0.5)).ln()))
        })
        .collect();
    let known: f64 = idf.values().sum();
    let follow_up = is_follow_up(input.text);
    let gap_minutes = focus.map(|f| (input.now - f.at).num_minutes().max(0));

    // Pass one: the words and the meaning, which need nothing but the message.
    let mut scored: Vec<Scored> = sigs
        .iter()
        .enumerate()
        .map(|(idx, sig)| {
            let matched: f64 = query
                .iter()
                .filter(|t| sig_terms[idx].contains(*t))
                .filter_map(|t| idf.get(t.as_str()))
                .sum();
            let mut words_score = if known > 0.0 {
                (matched / known) * (matched / WORDS_MASS).min(1.0)
            } else {
                0.0
            };
            if names_spoken(sig, &query) {
                words_score = (words_score + NAME_BONUS).min(1.0);
            }
            let meaning = match (input.vector, sig.vector.as_deref()) {
                (Some(m), Some(v)) if m.len() == v.len() => Some(
                    ((f64::from(cosine_similarity(m, v)) - COS_FLOOR) / COS_SPAN).clamp(0.0, 1.0),
                ),
                _ => None,
            };
            Scored {
                idx,
                words: words_score,
                meaning,
                carry: 0.0,
                work: 0.0,
                score: 0.0,
            }
        })
        .collect();
    // A short message that carries its own anchors is not leaning on the one before it.
    let anchored = scored.iter().any(|s| s.words >= ANCHORED);
    let follow_up = follow_up && !anchored;
    let carry_w = if follow_up {
        W_CARRY_FOLLOW_UP
    } else {
        W_CARRY
    };
    // Pass two: what the conversation so far adds.
    for s in &mut scored {
        let sig = &sigs[s.idx];
        s.carry = match (focus, gap_minutes) {
            (Some(f), Some(gap)) if f.topic_id == sig.topic_id => {
                0.5_f64.powf(gap as f64 / CARRY_HALF_LIFE_MIN)
                    * CARRY_CHAIN_DECAY.powi(f.chain as i32)
            }
            _ => 0.0,
        };
        s.work = if follow_up && sig.waiting {
            W_WORK
        } else {
            0.0
        };
        let base = match s.meaning {
            Some(m) => W_WORDS * s.words + W_MEANING * m,
            None => NO_MEANING_SCALE * s.words,
        };
        s.score = (base + carry_w * s.carry + s.work).min(1.0);
    }
    scored.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| sigs[a.idx].topic_id.cmp(&sigs[b.idx].topic_id))
    });
    let blind = scored
        .first()
        .filter(|s| s.score >= MAYBE)
        .map(|s| (sigs[s.idx].topic_id.clone(), s.score));

    let explicit = explicit_topic(sigs, input);
    let carry = focus
        .filter(|f| sigs.iter().any(|s| s.topic_id == f.topic_id))
        .map(|f| f.topic_id.clone());

    let mut route = Route {
        blind,
        explicit: explicit.clone(),
        carry: carry.clone(),
        gap_minutes,
        words,
        topics_seen: sigs.len(),
        ..Route::empty(words, sigs.len())
    };
    if let Some(topic) = explicit {
        route.signals |= SIG_EXPLICIT;
        route.primary = Some((topic.clone(), 1.0));
        route.band = Band::Certain;
        route.secondary = scored
            .iter()
            .find(|s| sigs[s.idx].topic_id != topic && s.score >= MAYBE)
            .map(|s| (sigs[s.idx].topic_id.clone(), s.score));
        return route;
    }

    // Hysteresis: leaving the topic the owner was on takes a clear lead over it.
    let mut top = 0;
    let mut forced_maybe = false;
    if let Some(f) = focus
        && let Some(held) = scored
            .iter()
            .position(|s| sigs[s.idx].topic_id == f.topic_id)
        && held != 0
        && scored[0].score < scored[held].score + SWITCH_MARGIN
        && scored[held].score >= MAYBE
    {
        top = held;
        forced_maybe = true;
    }
    let first = &scored[top];
    let rest: Vec<&Scored> = scored
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != top)
        .map(|(_, s)| s)
        .collect();
    let lead = first.score - rest.first().map_or(0.0, |s| s.score);
    let band = if first.score >= CONFIDENT && lead >= MARGIN && !forced_maybe {
        Band::Confident
    } else if first.score >= MAYBE {
        Band::Maybe
    } else {
        Band::None
    };
    if band == Band::None {
        return route;
    }
    route.band = band;
    route.primary = Some((sigs[first.idx].topic_id.clone(), first.score));
    route.secondary = rest
        .first()
        .filter(|s| s.score >= MAYBE && s.score >= SECOND_SHARE * first.score)
        .map(|s| (sigs[s.idx].topic_id.clone(), s.score));
    if first.words > 0.0 {
        route.signals |= SIG_WORDS;
    }
    if first.meaning.is_some_and(|m| m > 0.0) {
        route.signals |= SIG_MEANING;
    }
    if first.carry > 0.05 {
        route.signals |= SIG_CARRY;
    }
    if first.work > 0.0 {
        route.signals |= SIG_WORK;
    }
    route
}

/// Whether every meaningful word of the topic's name (or of its tag) is in the message: "the
/// shop website" names *Shop website*. A name with no meaningful word never counts.
fn names_spoken(sig: &Sig, query: &[String]) -> bool {
    [sig.name.as_str(), sig.tag.as_str()].iter().any(|label| {
        let t = terms_of(label);
        !t.is_empty() && t.iter().all(|w| query.contains(w))
    })
}

/// The topic the owner named: the one the message was sent from inside, or a `#tag` in the text.
fn explicit_topic(sigs: &[Sig], input: &Input<'_>) -> Option<String> {
    if let Some(id) = input.explicit
        && sigs.iter().any(|s| s.topic_id == id)
    {
        return Some(id.to_string());
    }
    let text = input.text.to_lowercase();
    sigs.iter()
        .find(|s| {
            text.match_indices(&format!("#{}", s.tag)).any(|(i, m)| {
                text[i + m.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| !(c.is_alphanumeric() || c == '-' || c == '_'))
            })
        })
        .map(|s| s.topic_id.clone())
}

// ─── Reading the topics ─────────────────────────────────────────────────────

/// Most open task titles in a signature.
const SIG_TASKS: i64 = 8;
/// Most characters of a summary in a signature.
const SIG_SUMMARY_CHARS: usize = 700;

/// One signature per live topic of the thread, with the stored vector when it is current for
/// `model`.
pub fn signatures(conn: &Connection, thread_id: &str, model: &str) -> Result<Vec<Sig>> {
    let topics = store::list_live(conn, thread_id)?;
    let mut stored: HashMap<String, (String, String, Vec<u8>)> = HashMap::new();
    let mut stmt = conn.prepare("SELECT topic_id, model, sig_hash, vector FROM topic_vectors")?;
    for row in stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?)))
    })? {
        let (id, v) = row?;
        stored.insert(id, v);
    }
    let mut out = Vec::new();
    for topic in topics {
        let mut text = format!("{} {}", topic.name, topic.tag.replace(['-', '_'], " "));
        if let Some(s) = super::summary::valid(conn, &topic.id)? {
            text.push(' ');
            text.push_str(&s.line);
            text.push(' ');
            text.extend(s.summary.chars().take(SIG_SUMMARY_CHARS));
        }
        if let Some(initiative) = topic.initiative_id.as_deref() {
            let mut stmt = conn.prepare(
                "SELECT title FROM tasks WHERE initiative_id = ?1 AND archived_at IS NULL
                   AND status IN ('to_do', 'in_progress', 'blocked', 'ready_for_review')
                 ORDER BY updated_at DESC LIMIT ?2",
            )?;
            for title in
                stmt.query_map(params![initiative, SIG_TASKS], |r| r.get::<_, String>(0))?
            {
                text.push(' ');
                text.push_str(&title?);
            }
        }
        let hash = fnv1a(&text);
        let vector = stored
            .get(&topic.id)
            .filter(|(m, h, _)| m == model && *h == hash)
            .map(|(_, _, v)| bytes_to_embedding(v));
        // Waiting and running are only worth their queries for a topic with work behind it.
        let has_work = topic.initiative_id.is_some() || topic.name_source == NameSource::Initiative;
        let waiting = has_work
            && (store::has_open_work(conn, &topic).unwrap_or(false)
                || store::running(conn, &topic).unwrap_or(false));
        out.push(Sig {
            topic_id: topic.id,
            tag: topic.tag,
            name: topic.name,
            text,
            hash,
            vector,
            waiting,
        });
    }
    Ok(out)
}

/// Keeps the vector made from `hash` for a topic.
pub fn save_vector(
    conn: &Connection,
    topic_id: &str,
    model: &str,
    hash: &str,
    vector: &[f32],
) -> Result<()> {
    conn.execute(
        "INSERT INTO topic_vectors (topic_id, model, sig_hash, vector, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(topic_id) DO UPDATE SET model = ?2, sig_hash = ?3, vector = ?4, updated_at = ?5",
        params![
            topic_id,
            model,
            hash,
            embedding_to_bytes(vector),
            Utc::now().to_rfc3339()
        ],
    )?;
    Ok(())
}

// ─── The log, and the topic the owner was on ───────────────────────────────

/// The topic the owner was on at the end of the thread's routed messages: the newest route that
/// settled on a topic, and how many messages in a row kept it on carry-over alone.
pub fn focus(conn: &Connection, thread_id: &str) -> Result<Option<Focus>> {
    let mut stmt = conn.prepare(
        "SELECT primary_topic, created_at, signals FROM topic_route_log
          WHERE thread_id = ?1 AND band != 'none' AND primary_topic IS NOT NULL
          ORDER BY id DESC LIMIT 8",
    )?;
    let rows: Vec<(String, String, i64)> = stmt
        .query_map(params![thread_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let Some((topic_id, at, _)) = rows.first().cloned() else {
        return Ok(None);
    };
    let Ok(at) = DateTime::parse_from_rfc3339(&at) else {
        return Ok(None);
    };
    let own_evidence = i64::from(SIG_EXPLICIT | SIG_WORDS | SIG_MEANING);
    let chain = rows
        .iter()
        .take_while(|(t, _, s)| {
            *t == topic_id && s & i64::from(SIG_CARRY) != 0 && s & own_evidence == 0
        })
        .count() as u32;
    Ok(Some(Focus {
        topic_id,
        at: at.with_timezone(&Utc),
        chain,
    }))
}

/// What the router did with one message, for the log.
pub struct Logged<'a> {
    pub thread_id: &'a str,
    pub message_id: &'a str,
    pub mode: &'a str,
    pub route: &'a Route,
    pub embedded: bool,
    pub latency_ms: u64,
}

/// Writes one row and drops rows older than [`LOG_KEEP_DAYS`].
pub fn log(conn: &Connection, row: &Logged<'_>) -> Result<()> {
    let r = row.route;
    let now = Utc::now();
    conn.execute(
        "INSERT INTO topic_route_log (thread_id, message_id, created_at, mode, band, primary_topic,
            primary_score, secondary_topic, secondary_score, blind_topic, blind_score,
            explicit_topic, carry_topic, signals, topics_seen, words, gap_minutes, embedded,
            latency_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
        params![
            row.thread_id,
            row.message_id,
            now.to_rfc3339(),
            row.mode,
            r.band.as_str(),
            r.primary.as_ref().map(|p| &p.0),
            r.primary.as_ref().map(|p| p.1),
            r.secondary.as_ref().map(|p| &p.0),
            r.secondary.as_ref().map(|p| p.1),
            r.blind.as_ref().map(|p| &p.0),
            r.blind.as_ref().map(|p| p.1),
            r.explicit,
            r.carry,
            i64::from(r.signals),
            r.topics_seen as i64,
            r.words as i64,
            r.gap_minutes,
            i64::from(row.embedded),
            row.latency_ms as i64,
        ],
    )?;
    conn.execute(
        "DELETE FROM topic_route_log WHERE created_at < ?1",
        params![(now - chrono::Duration::days(LOG_KEEP_DAYS)).to_rfc3339()],
    )?;
    Ok(())
}

/// What the log says about how the router is doing, for `hq scorecard`. Counts only.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    pub routed: i64,
    pub certain: i64,
    pub confident: i64,
    pub maybe: i64,
    pub none: i64,
    /// Messages sent from inside a topic where the router, blind, had a guess.
    pub labelled: i64,
    /// Of those, how many guessed the topic the owner actually sent from.
    pub labelled_right: i64,
    pub embedded: i64,
    pub p50_ms: u64,
    pub p95_ms: u64,
}

pub fn stats(conn: &Connection, since: DateTime<Utc>) -> Result<Stats> {
    let since = since.to_rfc3339();
    let mut s = Stats {
        routed: conn.query_row(
            "SELECT COUNT(*) FROM topic_route_log WHERE created_at >= ?1",
            params![since],
            |r| r.get(0),
        )?,
        ..Stats::default()
    };
    for (band, slot) in [
        ("certain", &mut s.certain),
        ("confident", &mut s.confident),
        ("maybe", &mut s.maybe),
        ("none", &mut s.none),
    ] {
        *slot = conn.query_row(
            "SELECT COUNT(*) FROM topic_route_log WHERE created_at >= ?1 AND band = ?2",
            params![since, band],
            |r| r.get(0),
        )?;
    }
    (s.labelled, s.labelled_right) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(blind_topic = explicit_topic), 0) FROM topic_route_log
          WHERE created_at >= ?1 AND explicit_topic IS NOT NULL AND blind_topic IS NOT NULL",
        params![since],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    s.embedded = conn.query_row(
        "SELECT COALESCE(SUM(embedded), 0) FROM topic_route_log WHERE created_at >= ?1",
        params![since],
        |r| r.get(0),
    )?;
    let mut stmt = conn.prepare(
        "SELECT latency_ms FROM topic_route_log WHERE created_at >= ?1 ORDER BY latency_ms",
    )?;
    let ms: Vec<u64> = stmt
        .query_map(params![since], |r| r.get::<_, i64>(0))?
        .map(|v| v.map(|v| v.max(0) as u64))
        .collect::<rusqlite::Result<_>>()?;
    let at = |p: f64| {
        ms.get(((ms.len() as f64 - 1.0) * p).round() as usize)
            .copied()
            .unwrap_or(0)
    };
    s.p50_ms = at(0.5);
    s.p95_ms = at(0.95);
    Ok(s)
}

/// The topic id behind a tag or an alias, for a caller that holds only a tag.
pub fn resolve_tag(conn: &Connection, tag: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT id FROM topics WHERE tag = ?1 AND merged_into IS NULL AND removed_at IS NULL",
            params![tag],
            |r| r.get(0),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::super::filing;
    use super::super::store::NameSource;
    use super::super::testkit;
    use super::*;

    fn at(minute: u32) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(&format!("2026-12-05T10:{minute:02}:00+00:00"))
            .unwrap()
            .with_timezone(&Utc)
    }

    fn sig(id: &str, tag: &str, name: &str, text: &str) -> Sig {
        Sig {
            topic_id: id.into(),
            tag: tag.into(),
            name: name.into(),
            text: format!("{name} {text}"),
            hash: fnv1a(text),
            vector: None,
            waiting: false,
        }
    }

    fn sigs() -> Vec<Sig> {
        vec![
            sig(
                "t-school",
                "school-fees",
                "School fees",
                "term two bursar receipt deposit payment due",
            ),
            sig(
                "t-site",
                "shop-site",
                "Shop website for a client",
                "launch hosting designer invoice staging link checkout",
            ),
            sig(
                "t-laptop",
                "laptop-host",
                "Laptop as a home server",
                "router port SSD wipe reinstall backup drive fan",
            ),
        ]
    }

    fn go(text: &str, focus: Option<&Focus>) -> Route {
        route(
            &sigs(),
            focus,
            &Input {
                text,
                vector: None,
                explicit: None,
                now: at(30),
            },
        )
    }

    fn on(topic: &str, minute: u32) -> Focus {
        Focus {
            topic_id: topic.into(),
            at: at(minute),
            chain: 0,
        }
    }

    #[test]
    fn a_message_with_its_own_anchors_is_confident_with_no_history() {
        let r = go(
            "When does the shop website launch and who is hosting it?",
            None,
        );
        assert_eq!(r.band, Band::Confident, "{r:?}");
        assert_eq!(r.primary.as_ref().unwrap().0, "t-site");
        assert!(r.signals & SIG_WORDS != 0 && r.signals & SIG_CARRY == 0);
        assert_eq!(r.topics_seen, 3);
    }

    #[test]
    fn small_talk_and_words_no_topic_uses_route_nowhere() {
        for text in [
            "What is a good name for a pet goat?",
            "Is it too early for tea?",
            "ok",
        ] {
            let r = go(text, None);
            assert_eq!(r.band, Band::None, "{text}: {r:?}");
            assert!(r.primary.is_none() && r.blind.is_none());
        }
    }

    #[test]
    fn a_short_follow_up_stays_on_the_topic_and_fades_with_the_gap() {
        let near = go("ok and the price?", Some(&on("t-laptop", 28)));
        assert_eq!(near.band, Band::Maybe, "{near:?}");
        assert_eq!(near.primary.as_ref().unwrap().0, "t-laptop");
        assert!(near.signals & SIG_CARRY != 0);
        assert_eq!(near.gap_minutes, Some(2));
        // The same words three hours later lean on nothing.
        let mut late = on("t-laptop", 0);
        late.at = at(30) - chrono::Duration::hours(3);
        let far = go("ok and the price?", Some(&late));
        assert_eq!(far.band, Band::None, "{far:?}");
    }

    #[test]
    fn a_long_unanchored_message_does_not_lean_much_on_the_last_topic() {
        let r = go(
            "I was thinking about what to cook for the visitors who arrive on Friday evening",
            Some(&on("t-laptop", 29)),
        );
        assert_eq!(r.band, Band::None, "{r:?}");
    }

    #[test]
    fn an_abrupt_switch_beats_the_carry_over() {
        let r = go(
            "When does the shop website launch and who is hosting it?",
            Some(&on("t-laptop", 29)),
        );
        assert_eq!(r.primary.as_ref().unwrap().0, "t-site", "{r:?}");
        assert_eq!(r.band, Band::Confident);
        assert_eq!(r.carry.as_deref(), Some("t-laptop"));
    }

    #[test]
    fn a_weak_hint_toward_another_topic_does_not_pull_the_owner_off_the_one_they_are_on() {
        // "invoice" is in the site's signature only, but a bare word is too little to leave the
        // laptop topic the owner was on a minute ago.
        let r = go("what about the invoice", Some(&on("t-laptop", 29)));
        assert_ne!(r.band, Band::Confident, "{r:?}");
        if let Some((id, _)) = &r.primary {
            assert_eq!(id, "t-laptop", "{r:?}");
        }
    }

    #[test]
    fn the_topic_sent_from_inside_is_certain_and_the_blind_guess_is_kept() {
        let r = route(
            &sigs(),
            None,
            &Input {
                text: "When does the shop website launch?",
                vector: None,
                explicit: Some("t-laptop"),
                now: at(30),
            },
        );
        assert_eq!(r.band, Band::Certain);
        assert_eq!(r.primary, Some(("t-laptop".into(), 1.0)));
        assert_eq!(r.explicit.as_deref(), Some("t-laptop"));
        assert_eq!(r.blind.as_ref().unwrap().0, "t-site", "{r:?}");
        assert_eq!(r.secondary.as_ref().unwrap().0, "t-site");
        assert!(r.signals & SIG_EXPLICIT != 0);
    }

    #[test]
    fn a_tag_in_the_text_is_explicit_only_as_a_whole_tag() {
        let said = |text: &str| {
            route(
                &sigs(),
                None,
                &Input {
                    text,
                    vector: None,
                    explicit: None,
                    now: at(30),
                },
            )
        };
        assert_eq!(
            said("move that to #shop-site please").explicit.as_deref(),
            Some("t-site")
        );
        assert_eq!(said("see #shop-site.").explicit.as_deref(), Some("t-site"));
        assert_eq!(said("see #shop-sites").explicit, None);
        assert_eq!(said("shop-site without the hash").explicit, None);
    }

    #[test]
    fn meaning_alone_can_find_a_topic_when_no_word_is_shared() {
        let mut s = sigs();
        s[0].vector = Some(vec![1.0, 0.0, 0.0]);
        s[1].vector = Some(vec![0.0, 1.0, 0.0]);
        s[2].vector = Some(vec![0.0, 0.0, 1.0]);
        let msg = [0.1_f32, 0.95, 0.05];
        let r = route(
            &s,
            None,
            &Input {
                text: "sorting out the thing for the people who pay",
                vector: Some(&msg),
                explicit: None,
                now: at(30),
            },
        );
        assert_eq!(r.primary.as_ref().unwrap().0, "t-site", "{r:?}");
        assert!(r.signals & SIG_MEANING != 0 && r.signals & SIG_WORDS == 0);
        assert!(r.band != Band::None);
        // The wrong-length vector of an old model is ignored, not compared.
        let old = [1.0_f32; 5];
        let r = route(
            &s,
            None,
            &Input {
                text: "sorting out the thing for the people who pay",
                vector: Some(&old),
                explicit: None,
                now: at(30),
            },
        );
        assert_eq!(r.band, Band::None);
    }

    #[test]
    fn a_topic_waiting_on_the_owner_gets_the_short_answer() {
        let mut s = sigs();
        s[1].waiting = true;
        let say = |waiting: &[Sig]| {
            route(
                waiting,
                Some(&on("t-laptop", 29)),
                &Input {
                    text: "yes do that",
                    vector: None,
                    explicit: None,
                    now: at(30),
                },
            )
        };
        let with = say(&s);
        let without = say(&sigs());
        // Both stay with the topic the owner is on; the waiting one only adds to its own score.
        assert_eq!(with.primary.as_ref().unwrap().0, "t-laptop");
        assert_eq!(without.primary.as_ref().unwrap().0, "t-laptop");
        let mut s = sigs();
        s[0].waiting = true;
        let r = route(
            &s,
            None,
            &Input {
                text: "yes do that",
                vector: None,
                explicit: None,
                now: at(30),
            },
        );
        assert_eq!(r.band, Band::None, "work alone is not a guess");
    }

    #[test]
    fn a_name_spoken_in_full_counts_even_with_one_word() {
        let r = go("School fees", None);
        assert_eq!(r.primary.as_ref().unwrap().0, "t-school", "{r:?}");
        assert!(r.band != Band::None);
    }

    #[test]
    fn no_topics_means_no_route() {
        let r = route(
            &[],
            None,
            &Input {
                text: "anything",
                vector: None,
                explicit: None,
                now: at(1),
            },
        );
        assert_eq!((r.band, r.primary), (Band::None, None));
        assert_eq!(r.words, 1);
    }

    #[test]
    fn follow_up_detection() {
        assert!(is_follow_up("ok and the price?"));
        assert!(is_follow_up("yes do that"));
        assert!(!is_follow_up(
            "I want to rework the whole landing page before the launch next month"
        ));
    }

    // ─── Database ───────────────────────────────────────────────────────────

    fn topic(conn: &Connection, thread: &str, msg: &str, name: &str) -> String {
        let t = store::create(conn, thread, name, NameSource::Owner, None).unwrap();
        filing::file(conn, msg, &t.id, filing::Source::Composer).unwrap();
        t.id
    }

    #[test]
    fn signatures_carry_the_name_the_summary_and_the_open_tasks_and_a_stale_vector_is_dropped() {
        let conn = testkit::migrated();
        let (thread, m) = testkit::main_with_messages(&conn, 3);
        let site = topic(&conn, &thread, &m[0], "Shop website");
        super::super::summary::save(
            &conn,
            &site,
            "Hosting decided: Kampala host",
            "waiting on the quote",
            &m[0],
            false,
            "t",
        )
        .unwrap();
        crate::tasks::create_initiative(&conn, "in-1", "personal", None, "Shop", "shop", "SHOP")
            .unwrap();
        crate::tasks::create_task(
            &conn,
            "tk-1",
            "in-1",
            &crate::tasks::NewTask {
                title: "Fix checkout page",
                created_by: "test",
                ..Default::default()
            },
        )
        .unwrap();
        let t = store::create(
            &conn,
            &thread,
            "Shop tasks",
            NameSource::Initiative,
            Some("in-1"),
        )
        .unwrap();
        // A topic with nothing in it and no initiative is not a topic to route to.
        store::create(&conn, &thread, "Empty", NameSource::Owner, None).unwrap();
        let sigs = signatures(&conn, &thread, "m1").unwrap();
        assert_eq!(sigs.len(), 2);
        let s = sigs.iter().find(|s| s.topic_id == site).unwrap();
        assert!(s.text.contains("Shop website") && s.text.contains("waiting on the quote"));
        assert!(s.text.contains("Kampala host"));
        let tasks = sigs.iter().find(|s| s.topic_id == t.id).unwrap();
        assert!(tasks.text.contains("Fix checkout page"));
        assert!(tasks.vector.is_none());

        save_vector(&conn, &site, "m1", &s.hash, &[0.5, 0.25]).unwrap();
        let v = signatures(&conn, &thread, "m1").unwrap();
        assert_eq!(
            v.iter()
                .find(|x| x.topic_id == site)
                .unwrap()
                .vector
                .as_deref(),
            Some(&[0.5, 0.25][..])
        );
        // Another model, or a changed text, makes it not current.
        let v = signatures(&conn, &thread, "m2").unwrap();
        assert!(v.iter().all(|x| x.vector.is_none()));
        super::super::summary::save(
            &conn,
            &site,
            "Hosting changed",
            "now waiting on DNS",
            &m[0],
            false,
            "t",
        )
        .unwrap();
        let v = signatures(&conn, &thread, "m1").unwrap();
        assert!(
            v.iter()
                .find(|x| x.topic_id == site)
                .unwrap()
                .vector
                .is_none()
        );
    }

    fn routed(
        conn: &Connection,
        thread: &str,
        msg: &str,
        topic: Option<&str>,
        band: Band,
        signals: u8,
        explicit: Option<&str>,
    ) {
        let mut r = Route::empty(4, 3);
        r.band = band;
        r.primary = topic.map(|t| (t.to_string(), 0.8));
        r.blind = topic.map(|t| (t.to_string(), 0.8));
        r.explicit = explicit.map(str::to_string);
        r.signals = signals;
        log(
            conn,
            &Logged {
                thread_id: thread,
                message_id: msg,
                mode: "shadow",
                route: &r,
                embedded: true,
                latency_ms: 7,
            },
        )
        .unwrap();
    }

    #[test]
    fn focus_is_the_newest_settled_route_and_counts_a_chain_of_carry_overs() {
        let conn = testkit::migrated();
        let (thread, m) = testkit::main_with_messages(&conn, 6);
        assert_eq!(focus(&conn, &thread).unwrap(), None);
        routed(
            &conn,
            &thread,
            &m[0],
            Some("a"),
            Band::Confident,
            SIG_WORDS,
            None,
        );
        routed(
            &conn,
            &thread,
            &m[2],
            Some("a"),
            Band::Maybe,
            SIG_CARRY,
            None,
        );
        routed(
            &conn,
            &thread,
            &m[4],
            Some("a"),
            Band::Maybe,
            SIG_CARRY,
            None,
        );
        let f = focus(&conn, &thread).unwrap().unwrap();
        assert_eq!((f.topic_id.as_str(), f.chain), ("a", 2));
        // A message that found nothing leaves the focus where it was.
        routed(&conn, &thread, &m[5], None, Band::None, 0, None);
        assert_eq!(focus(&conn, &thread).unwrap().unwrap().chain, 2);
        // A switch starts a new chain.
        conn.execute("DELETE FROM topic_route_log", []).unwrap();
        routed(
            &conn,
            &thread,
            &m[0],
            Some("a"),
            Band::Confident,
            SIG_WORDS,
            None,
        );
        routed(
            &conn,
            &thread,
            &m[2],
            Some("b"),
            Band::Confident,
            SIG_MEANING,
            None,
        );
        let f = focus(&conn, &thread).unwrap().unwrap();
        assert_eq!((f.topic_id.as_str(), f.chain), ("b", 0));
    }

    #[test]
    fn deleting_a_message_takes_its_route_and_the_focus_falls_back() {
        let conn = testkit::migrated();
        let (thread, m) = testkit::main_with_messages(&conn, 4);
        routed(
            &conn,
            &thread,
            &m[0],
            Some("a"),
            Band::Confident,
            SIG_WORDS,
            None,
        );
        routed(
            &conn,
            &thread,
            &m[2],
            Some("b"),
            Band::Confident,
            SIG_WORDS,
            None,
        );
        assert_eq!(focus(&conn, &thread).unwrap().unwrap().topic_id, "b");
        conn.execute(
            "DELETE FROM chat_messages WHERE message_id = ?1",
            params![m[2]],
        )
        .unwrap();
        assert_eq!(focus(&conn, &thread).unwrap().unwrap().topic_id, "a");
    }

    #[test]
    fn stats_count_bands_and_how_often_the_blind_guess_matched_the_topic_sent_from() {
        let conn = testkit::migrated();
        let (thread, m) = testkit::main_with_messages(&conn, 8);
        routed(
            &conn,
            &thread,
            &m[0],
            Some("a"),
            Band::Certain,
            SIG_EXPLICIT,
            Some("a"),
        );
        let mut wrong = Route::empty(4, 3);
        wrong.band = Band::Certain;
        wrong.primary = Some(("b".into(), 1.0));
        wrong.explicit = Some("b".into());
        wrong.blind = Some(("a".into(), 0.9));
        wrong.signals = SIG_EXPLICIT;
        log(
            &conn,
            &Logged {
                thread_id: &thread,
                message_id: &m[2],
                mode: "shadow",
                route: &wrong,
                embedded: false,
                latency_ms: 40,
            },
        )
        .unwrap();
        routed(
            &conn,
            &thread,
            &m[4],
            Some("a"),
            Band::Confident,
            SIG_WORDS,
            None,
        );
        routed(&conn, &thread, &m[6], None, Band::None, 0, None);
        let s = stats(&conn, at(0) - chrono::Duration::days(3650)).unwrap();
        assert_eq!(
            (s.routed, s.certain, s.confident, s.maybe, s.none),
            (4, 2, 1, 0, 1)
        );
        assert_eq!((s.labelled, s.labelled_right), (2, 1));
        assert_eq!(s.embedded, 3);
        assert_eq!((s.p50_ms, s.p95_ms), (7, 40));
    }

    #[test]
    fn old_rows_are_pruned_when_a_new_one_is_written() {
        let conn = testkit::migrated();
        let (thread, m) = testkit::main_with_messages(&conn, 4);
        routed(
            &conn,
            &thread,
            &m[0],
            Some("a"),
            Band::Confident,
            SIG_WORDS,
            None,
        );
        conn.execute(
            "UPDATE topic_route_log SET created_at = '2020-01-01T00:00:00+00:00'",
            [],
        )
        .unwrap();
        routed(
            &conn,
            &thread,
            &m[2],
            Some("a"),
            Band::Confident,
            SIG_WORDS,
            None,
        );
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM topic_route_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }
}
