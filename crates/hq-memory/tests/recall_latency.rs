//! What one recall costs on a large invented memory: p50 and p95 per message, and the ids it
//! returns, so a change to how recall reads can be compared with the build before it.
//!
//! ```text
//! cargo test --release -p hq-memory --test recall_latency -- --ignored --nocapture
//! ```

use hq_db::Database;
use hq_memory::recall::{Audience, Meaning, RecallQuery, recall_preferring};
use hq_memory::{StoreMemoryParams, store_memory};
use std::time::Instant;

const ROWS: usize = 5_000;
const RUNS: usize = 300;
const DIMS: usize = 256;
const MODEL: &str = "latency-fixture";

const NAMES: &[&str] = &[
    "acme", "bluefin", "cobalt", "dunmore", "elmgrove", "foxglove", "granite", "harbor",
];
const GOODS: &[&str] = &[
    "feed", "paper", "timber", "fuel", "seed", "cement", "fabric", "sugar", "glass", "wire",
];
const DAYS: &[&str] = &[
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
];

/// A vector that depends only on `seed`, so every build sees the same neighbours.
fn vector(seed: usize) -> Vec<f32> {
    let mut x = seed as u64 * 2_654_435_761 + 1;
    let v: Vec<f32> = (0..DIMS)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % 1000) as f32 / 1000.0
        })
        .collect();
    let norm = v.iter().map(|a| a * a).sum::<f32>().sqrt();
    v.into_iter().map(|a| a / norm).collect()
}

fn world() -> Database {
    let dir = tempfile::tempdir().expect("temp dir").keep();
    let db = Database::open(&dir.join("vault.db")).expect("db");
    for i in 0..ROWS {
        let name = NAMES[i % NAMES.len()];
        let good = GOODS[(i / 3) % GOODS.len()];
        let summary = format!(
            "{name} supplier {i} delivers {good} on {} for order {}",
            DAYS[(i / 7) % DAYS.len()],
            i * 13 % 9973,
        );
        let id = store_memory(
            &db,
            &StoreMemoryParams {
                source: "chat-turn",
                harness: "web",
                raw_text: "",
                summary: &summary,
                entities: &[name.to_string()],
                topics: &[good.to_string()],
                importance: (i % 10) as f64 / 10.0,
                user_id: None,
            },
        )
        .expect("store");
        db.with_conn(|c| hq_db::memory_embeddings::store(c, id, MODEL, &vector(i)))
            .expect("vector");
    }
    db
}

const QUESTIONS: &[&str] = &[
    "When does the acme supplier deliver feed?",
    "Which supplier delivers timber on friday?",
    "cobalt fuel order",
    "What about the harbor cement delivery on monday?",
    "Explain how compound interest works",
    "Hi",
];

#[test]
#[ignore = "benchmark; run with --release -- --ignored --nocapture"]
fn report_recall_latency() {
    let db = world();
    for (label, with_meaning) in [("words only", false), ("words and meaning", true)] {
        for (n, question) in QUESTIONS.iter().enumerate() {
            // Close to row 40n, so the meaning arm has a few neighbours to add.
            let near = vector(n * 40);
            let preferred = [1_i64, 2, 3];
            let mut micros: Vec<u128> = Vec::with_capacity(RUNS);
            let mut ids = Vec::new();
            for _ in 0..RUNS {
                let started = Instant::now();
                let got = recall_preferring(
                    &db,
                    &RecallQuery {
                        message: question,
                        prior_message: None,
                        audience: Audience::Owner,
                        exclude: &[],
                    },
                    with_meaning.then_some(Meaning {
                        vector: &near,
                        model: MODEL,
                    }),
                    &preferred,
                )
                .expect("recall");
                micros.push(started.elapsed().as_micros());
                ids = got.items.iter().map(|i| i.id).collect();
            }
            micros.sort_unstable();
            println!(
                "{label:<18} p50 {:>6}us p95 {:>6}us  ids {ids:?}  {question}",
                micros[RUNS / 2],
                micros[RUNS * 95 / 100],
            );
        }
    }
}
