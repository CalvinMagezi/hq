//! The head: a nearest-neighbour vote over what the reference call said about earlier inputs.
//! No training step and no file to ship, so it can start the day the first answers arrive. It
//! is scored on each input before that input joins the examples, so the score is what a head
//! would have managed on a call it had not seen.

use hq_db::tiny_shadow::Example;

/// Examples needed before the head answers at all.
pub const MIN_EXAMPLES: usize = 20;
/// Examples loaded per prediction (the newest).
pub const MAX_EXAMPLES: usize = 400;
const K: usize = 5;
/// A neighbour less similar than this casts no vote.
const MIN_SIMILARITY: f32 = 0.2;

#[derive(Debug, Clone, PartialEq)]
pub struct Prediction {
    pub label: String,
    /// The share of the vote the label got, 0 to 1.
    pub confidence: f64,
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

/// The label of the `K` nearest examples, each weighted by its similarity. `None` (an
/// abstention) with too few examples or nothing similar enough.
pub fn predict(query: &[f32], examples: &[Example]) -> Option<Prediction> {
    if examples.len() < MIN_EXAMPLES {
        return None;
    }
    let mut near: Vec<(f32, &str)> = examples
        .iter()
        .map(|e| (cosine(query, &e.embedding), e.label.as_str()))
        .filter(|(s, _)| *s >= MIN_SIMILARITY)
        .collect();
    near.sort_by(|a, b| b.0.total_cmp(&a.0));
    near.truncate(K);
    let total: f32 = near.iter().map(|(s, _)| s).sum();
    if near.is_empty() || total <= 0.0 {
        return None;
    }
    let mut votes: Vec<(&str, f32)> = Vec::new();
    for (s, label) in &near {
        match votes.iter_mut().find(|(l, _)| l == label) {
            Some(v) => v.1 += s,
            None => votes.push((label, *s)),
        }
    }
    // Ties go to the label met first, which is the more similar neighbour's.
    let (label, weight) = votes
        .iter()
        .copied()
        .reduce(|best, v| if v.1 > best.1 { v } else { best })?;
    Some(Prediction {
        label: label.to_string(),
        confidence: f64::from(weight / total),
    })
}

/// A rule head for a summary of a log: its last `n` lines that say something.
pub fn closing_lines(text: &str, n: usize) -> String {
    let mut lines: Vec<&str> = text
        .lines()
        .rev()
        .map(str::trim)
        .filter(|l| l.chars().any(char::is_alphanumeric))
        .take(n)
        .collect();
    lines.reverse();
    lines.join("\n")
}

/// A rule head for a summary of a page: its first `n` words.
pub fn opening_words(text: &str, n: usize) -> String {
    text.split_whitespace()
        .take(n)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Word overlap of two texts, as the F1 of their word sets (lowercase letters and digits).
pub fn word_overlap(a: &str, b: &str) -> f64 {
    let words = |t: &str| -> std::collections::BTreeSet<String> {
        t.split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 1)
            .map(str::to_lowercase)
            .collect()
    };
    let (wa, wb) = (words(a), words(b));
    if wa.is_empty() || wb.is_empty() {
        return 0.0;
    }
    let both = wa.intersection(&wb).count() as f64;
    if both == 0.0 {
        return 0.0;
    }
    let (p, r) = (both / wa.len() as f64, both / wb.len() as f64);
    2.0 * p * r / (p + r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(label: &str, v: [f32; 2]) -> Example {
        Example {
            label: label.into(),
            embedding: v.to_vec(),
        }
    }

    fn pool() -> Vec<Example> {
        let mut v = Vec::new();
        for i in 0..12 {
            v.push(ex("keep", [1.0, 0.1 * i as f32 / 12.0]));
            v.push(ex("skip", [0.1 * i as f32 / 12.0, 1.0]));
        }
        v
    }

    #[test]
    fn it_abstains_until_it_has_enough_examples() {
        assert_eq!(predict(&[1.0, 0.0], &pool()[..10]), None);
    }

    #[test]
    fn it_votes_with_the_nearest_examples() {
        let p = predict(&[1.0, 0.05], &pool()).unwrap();
        assert_eq!(p.label, "keep");
        assert!(p.confidence > 0.9, "{p:?}");
        assert_eq!(predict(&[0.05, 1.0], &pool()).unwrap().label, "skip");
    }

    #[test]
    fn it_abstains_when_nothing_is_near() {
        // Opposite direction: every cosine is negative.
        assert_eq!(predict(&[-1.0, -1.0], &pool()), None);
        // A different length never matches.
        assert_eq!(predict(&[1.0, 0.0, 0.0], &pool()), None);
    }

    #[test]
    fn a_split_vote_is_less_confident() {
        let mut p = pool();
        // A query between the two groups pulls both kinds of neighbour.
        let q = predict(&[1.0, 1.0], &p).unwrap();
        assert!(q.confidence < 0.9, "{q:?}");
        p.clear();
        assert_eq!(predict(&[1.0, 1.0], &p), None);
    }

    #[test]
    fn the_rule_heads_take_the_end_of_a_log_and_the_start_of_a_page() {
        assert_eq!(
            closing_lines("built\ntests pass\n\n ---- \nPR opened\n> \n", 2),
            "tests pass\nPR opened"
        );
        assert_eq!(
            opening_words("  Matooke prices\n rose this week ", 3),
            "Matooke prices rose"
        );
    }

    #[test]
    fn overlap_is_word_based_and_symmetric() {
        assert!((word_overlap("Stock count week 46", "week 46 stock count") - 1.0).abs() < 1e-9);
        assert_eq!(word_overlap("alpha beta", "gamma delta"), 0.0);
        assert_eq!(word_overlap("", "x y"), 0.0);
        let ab = word_overlap("stock count for week", "stock count");
        assert!((ab - word_overlap("stock count", "stock count for week")).abs() < 1e-9);
        assert!(ab > 0.5 && ab < 1.0);
    }
}
