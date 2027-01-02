use std::collections::{BTreeMap, BTreeSet};

use hq_agent::tool_hint::MAX_HINTED;
use hq_db::search::cosine_similarity;
use serde::Serialize;

use super::turns::Turn;

/// Which of a turn's tool records a series is scored against.
pub(super) type Labels = fn(&Turn) -> &BTreeMap<String, i64>;

const NEIGHBOURS: usize = 5;
const SIMILARITY_THRESHOLDS: [f32; 3] = [0.40, 0.60, 0.80];

#[derive(Default, Debug, PartialEq, Eq, Serialize)]
pub(super) struct Score {
    turns_named_anything: usize,
    correct_names: usize,
    wrong_names: usize,
    missed_names: usize,
}

impl Score {
    pub fn add(
        &mut self,
        predicted: impl IntoIterator<Item = impl AsRef<str>>,
        used: &BTreeMap<String, i64>,
    ) {
        let mut predicted = predicted.into_iter();
        let Some(first) = predicted.next() else {
            self.missed_names += used.len();
            return;
        };
        self.turns_named_anything += 1;
        let mut correct = 0;
        for name in std::iter::once(first).chain(predicted) {
            if used.contains_key(name.as_ref()) {
                correct += 1;
            } else {
                self.wrong_names += 1;
            }
        }
        self.correct_names += correct;
        self.missed_names += used.len() - correct;
    }
}

#[derive(Serialize)]
pub(super) struct ThresholdScore {
    min_similarity: f32,
    #[serde(flatten)]
    score: Score,
}

pub(super) fn evaluate(
    turns: &[Turn],
    embeddings: &[Vec<f32>],
    labels: Labels,
) -> Vec<ThresholdScore> {
    let mut scores = SIMILARITY_THRESHOLDS.map(|min_similarity| ThresholdScore {
        min_similarity,
        score: Score::default(),
    });
    for (index, (turn, vector)) in turns.iter().zip(embeddings).enumerate() {
        let mut near: Vec<_> = turns[..index]
            .iter()
            .zip(&embeddings[..index])
            .filter(|(earlier, _)| earlier.at < turn.at)
            .filter(|(_, prior)| vector.len() == prior.len())
            .map(|(earlier, prior)| (cosine_similarity(vector, prior), earlier))
            .filter(|(similarity, _)| *similarity >= SIMILARITY_THRESHOLDS[0])
            .collect();
        near.sort_by(|a, b| b.0.total_cmp(&a.0));
        near.truncate(NEIGHBOURS);
        for threshold in &mut scores {
            threshold.score.add(
                predict(&near, threshold.min_similarity, turn.at, labels),
                labels(turn),
            );
        }
    }
    scores.into()
}

fn predict<'a>(
    near: &[(f32, &'a Turn)],
    threshold: f32,
    at: i64,
    labels: Labels,
) -> BTreeSet<&'a str> {
    let mut votes = BTreeMap::<&str, f32>::new();
    for (similarity, earlier) in near.iter().take_while(|(sim, _)| *sim >= threshold) {
        for (name, _) in labels(earlier)
            .iter()
            .filter(|(_, known_at)| **known_at < at)
        {
            *votes.entry(name).or_default() += similarity;
        }
    }
    let mut names: Vec<_> = votes.into_iter().collect();
    names.sort_by(|a, b| b.1.total_cmp(&a.1));
    names
        .into_iter()
        .take(MAX_HINTED)
        .map(|(name, _)| name)
        .collect()
}
