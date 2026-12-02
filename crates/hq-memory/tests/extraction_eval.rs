//! Does memory still work when no model writes it? `daemon.memory_extraction: local` turns each
//! chat turn into a memory on the device (the owner's first sentence, names, a base importance).
//! This scores what that costs: each fixture turn is saved the local way, and the later question
//! that should bring it back is asked against the whole vault with the same recall HQ uses.
//!
//! `model_summary` is a hand-written stand-in for what a good model would have saved from the
//! same turn. It is not a model's output, so the comparison bounds the loss rather than measuring
//! it; a real-model run needs a key and is not a CI gate.
//!
//! ```text
//! cargo test -p hq-memory --test extraction_eval -- --nocapture
//! HQ_EVAL_REPORT=/tmp/extraction.md cargo test -p hq-memory --test extraction_eval -- --nocapture
//! ```
//!
//! Fixtures: `tests/fixtures/recall/turns.jsonl`, placeholder names only.

use hq_db::Database;
use hq_memory::recall::{Audience, RecallQuery, recall};
use hq_memory::{MemoryIngester, StoreMemoryParams, Trace, store_memory};
use serde::Deserialize;
use std::collections::BTreeMap;

const TURNS: &str = include_str!("fixtures/recall/turns.jsonl");

#[derive(Debug, Deserialize)]
struct Turn {
    id: String,
    kind: String,
    user: String,
    assistant: String,
    question: String,
    model_summary: String,
}

fn turns() -> Vec<Turn> {
    TURNS
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("bad fixture {l}: {e}")))
        .collect()
}

/// Memory id to the turn it came from.
type Made = BTreeMap<i64, String>;

async fn local_world(turns: &[Turn]) -> (Database, Made) {
    let db = Database::open_memory().expect("in-memory database");
    let vault = tempfile::tempdir().expect("vault dir");
    let mut made = Made::new();
    for t in turns {
        let text = format!("user: {}\n---\nassistant: {}", t.user, t.assistant);
        let mut ingester = MemoryIngester::new_local(db.clone(), vault.path().to_path_buf());
        let id = ingester
            .ingest(&text, "chat-turn", Some("web"), None, &Trace::default())
            .await
            .expect("local ingest")
            .unwrap_or_else(|| panic!("{} was not kept", t.id));
        made.insert(id, t.id.clone());
    }
    (db, made)
}

fn model_world(turns: &[Turn]) -> (Database, Made) {
    let db = Database::open_memory().expect("in-memory database");
    let mut made = Made::new();
    for t in turns {
        let id = store_memory(
            &db,
            &StoreMemoryParams {
                source: "chat-turn",
                harness: "web",
                raw_text: "",
                summary: &t.model_summary,
                entities: &[],
                topics: &[],
                importance: 0.6,
                user_id: None,
            },
        )
        .expect("store memory");
        made.insert(id, t.id.clone());
    }
    (db, made)
}

#[derive(Default)]
struct Score {
    top1: usize,
    top3: usize,
    silent: usize,
    misses: Vec<(String, String)>,
    by_kind: BTreeMap<String, (usize, usize)>,
}

fn score(db: &Database, made: &Made, turns: &[Turn]) -> Score {
    let mut s = Score::default();
    for t in turns {
        let got = recall(
            db,
            &RecallQuery {
                message: &t.question,
                prior_message: None,
                audience: Audience::Owner,
                exclude: &[],
            },
        )
        .expect("recall");
        let ids: Vec<&str> = got.items.iter().map(|i| made[&i.id].as_str()).collect();
        let hit3 = ids.iter().take(3).any(|id| *id == t.id);
        if ids.first() == Some(&t.id.as_str()) {
            s.top1 += 1;
        }
        if ids.is_empty() {
            s.silent += 1;
        }
        let entry = s.by_kind.entry(t.kind.clone()).or_default();
        entry.1 += 1;
        if hit3 {
            s.top3 += 1;
            entry.0 += 1;
        } else {
            s.misses.push((t.id.clone(), t.question.clone()));
        }
    }
    s
}

fn report(name: &str, s: &Score, total: usize) -> String {
    let mut out = format!(
        "{name}: recall@1 {}/{total}, recall@3 {}/{total}, silent {}\n",
        s.top1, s.top3, s.silent
    );
    for (kind, (hit, n)) in &s.by_kind {
        out.push_str(&format!("  {kind}: {hit}/{n} in the top 3\n"));
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn local_extraction_keeps_memory_useful() {
    let all = turns();
    let (ldb, lmade) = local_world(&all).await;
    let (mdb, mmade) = model_world(&all);
    let lsaved: BTreeMap<String, String> = lmade
        .iter()
        .map(|(mem, turn)| {
            let summary = ldb
                .with_conn(|c| {
                    Ok(
                        c.query_row("SELECT summary FROM memories WHERE id = ?1", [mem], |r| {
                            r.get::<_, String>(0)
                        })?,
                    )
                })
                .unwrap_or_default();
            (turn.clone(), summary)
        })
        .collect();
    let local = score(&ldb, &lmade, &all);
    let model = score(&mdb, &mmade, &all);

    let mut text = String::new();
    text.push_str(&report(
        "model-written summaries (hand-written stand-in)",
        &model,
        all.len(),
    ));
    text.push_str(&report("local extraction", &local, all.len()));
    text.push_str("\nTurns local extraction does not bring back in the top 3:\n");
    for (id, q) in &local.misses {
        let turn = all.iter().find(|t| &t.id == id).unwrap();
        let saved = lsaved.get(id).cloned().unwrap_or_default();
        text.push_str(&format!(
            "- {id} [{}] asked \"{q}\"; saved \"{saved}\"\n",
            turn.kind
        ));
    }
    println!("{text}");
    if let Ok(path) = std::env::var("HQ_EVAL_REPORT") {
        std::fs::write(path, &text).expect("write the report");
    }

    // The bar for turning local extraction on: most facts still come back, and silence on a
    // question about something saved stays rare. Set from the first run, see the report above.
    assert!(
        local.top3 * 100 >= all.len() * LOCAL_MIN_TOP3_PERCENT,
        "local extraction recalls {}/{} in the top 3",
        local.top3,
        all.len()
    );
}

/// The share of turns that must come back in the top 3. Not a claim that local equals a model.
const LOCAL_MIN_TOP3_PERCENT: usize = 90;

/// Questions about nothing the vault holds. Longer saved sentences must not make recall speak up
/// on them.
const UNRELATED: &[&str] = &[
    "What is the capital of Norway?",
    "Write a poem about the sea.",
    "How do I convert a PDF to Word?",
    "Tell me a joke.",
    "What does the borrow checker do?",
];

#[tokio::test(flavor = "multi_thread")]
async fn local_extraction_stays_quiet_on_unrelated_questions() {
    let all = turns();
    let (db, made) = local_world(&all).await;
    let spoke: Vec<&str> = UNRELATED
        .iter()
        .copied()
        .filter(|q| {
            let got = recall(
                &db,
                &RecallQuery {
                    message: q,
                    prior_message: None,
                    audience: Audience::Owner,
                    exclude: &[],
                },
            )
            .expect("recall");
            if !got.items.is_empty() {
                let ids: Vec<&String> = got.items.iter().map(|i| &made[&i.id]).collect();
                println!("spoke on {q:?}: {ids:?}");
            }
            !got.items.is_empty()
        })
        .collect();
    assert!(
        spoke.is_empty(),
        "recall spoke on unrelated questions: {spoke:?}"
    );
}
