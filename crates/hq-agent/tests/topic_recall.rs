//! Recall across interleaved subjects, and cross-subject leakage (Topics build spec, section 13).
//!
//! One chat holds three subjects that take turns (school fees, a client's shop website, a laptop
//! set up as a home server), with small talk between. The test folds it the way HQ folds the main
//! chat, then asks nine questions, three per subject, and scores each answer:
//!
//!   * recall: every string the right answer needs is there;
//!   * stale: the answer gives a value the owner later corrected;
//!   * leakage: the answer holds a fact that belongs to a different subject.
//!
//! Two contexts are compared. `flat` is what HQ sends today: the one chat, folded. `topic only` is
//! the ceiling the Topics work aims at: the same fold over just that subject's messages. The
//! second one is an oracle built from the ground-truth labels, standing in for the per-topic
//! context the later builder will produce. When that builder exists it replaces `topic_only` in
//! [`Arm`]; the questions, the scorer and the thresholds stay.
//!
//! Two ways to run it:
//!
//!   * In CI (the default tests): a scripted summarizer and a scripted reader. They check the
//!     mechanics: the fold keeps every subject's facts through many folds and a distillation, the
//!     scorer sees what it should, and a forgetful or sloppy stand-in is caught. They say nothing
//!     about how a real model behaves.
//!   * With a real model (`real_model_*`, ignored): the same chat, folded and answered by the
//!     router from this machine's config. It sends only the invented scenario in
//!     `common/topics.rs`, never a real chat.
//!
//!     cargo test -p hq-agent --test topic_recall -- --ignored --nocapture
//!
//!     `HQ_RECALL_MODEL` picks the answering model (default: the fold model, `bulk`);
//!     `HQ_RECALL_MIN` (default 0.88) and `HQ_LEAK_MAX` (default 0.12) are the gate: with nine
//!     questions that is eight right and at most one leak.

mod common;

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use common::topics::{
    Question, Score, Subject, exchanges, questions, render_index, scenario_entries, score,
};
use hq_agent::fold::{self, LlmSummarizer, Summarizer, rules};
use hq_core::config::ContextFoldConfig;
use hq_core::tokens::count_tokens_char_weighted;
use hq_core::types::{ChatMessage, MessageRole, TURN_CONTEXT_HEADER};
use hq_db::Database;
use hq_db::chat::{add_message, create_thread};
use hq_llm::provider::{ChatRequest, LlmProvider};

// -------------------------------------------------------------------------------------------
// Summarizers
// -------------------------------------------------------------------------------------------

/// Stands in for the fold model: keeps each line with a digit (amounts, dates, ports, receipt
/// numbers) or a "because" (decisions with their reason), with its message ref. Tier-2 input is
/// summaries already, so it keeps their bullet lines.
struct KeepNumbersAndReasons;

#[async_trait]
impl Summarizer for KeepNumbersAndReasons {
    fn model(&self) -> String {
        "keep-numbers-and-reasons".into()
    }
    async fn summarize(&self, rules_text: &str, input: &str) -> Result<String> {
        let mut kept = Vec::new();
        if rules_text == rules::TIER2_RULES {
            kept.extend(
                input
                    .lines()
                    .map(str::trim)
                    .filter(|l| l.starts_with("- "))
                    .map(str::to_string),
            );
        } else {
            let mut message_ref = String::new();
            for line in input.lines().map(str::trim) {
                if let Some(rest) = line.strip_prefix('[') {
                    message_ref = rest.split(']').next().unwrap_or_default().to_string();
                } else if !line.is_empty()
                    && (line.chars().any(|c| c.is_ascii_digit()) || line.contains("because"))
                {
                    kept.push(format!("- ({message_ref}) {line}"));
                }
            }
        }
        Ok(format!("Goal as of this block: test\n{}", kept.join("\n")))
    }
}

/// A fold that keeps nothing: the scorer must see that facts folded away are gone.
struct KeepNothing;

#[async_trait]
impl Summarizer for KeepNothing {
    fn model(&self) -> String {
        "keep-nothing".into()
    }
    async fn summarize(&self, _rules: &str, _input: &str) -> Result<String> {
        Ok("Goal as of this block: test\n- nothing recorded".into())
    }
}

// -------------------------------------------------------------------------------------------
// What the model is sent
// -------------------------------------------------------------------------------------------

/// What one answer is given: the folded history, and optionally the per-turn note (where the
/// topic index will sit).
struct Context {
    messages: Vec<ChatMessage>,
    note: Option<String>,
}

fn chat_message(role: MessageRole, content: String) -> ChatMessage {
    ChatMessage {
        image_parts: Vec::new(),
        role,
        content,
        tool_calls: Vec::new(),
        tool_call_id: None,
        reasoning_content: None,
    }
}

impl Context {
    fn of(db: &Database, thread: &str, cfg: &ContextFoldConfig) -> Self {
        let view = fold::load_view(db, thread, cfg).unwrap();
        let mut messages = fold::block_messages(&view.blocks);
        messages.extend(view.tail.into_iter().map(|s| {
            let role = if s.message.role == "user" {
                MessageRole::User
            } else {
                MessageRole::Assistant
            };
            chat_message(role, s.message.content)
        }));
        Context {
            messages,
            note: None,
        }
    }

    fn with_index(mut self) -> Self {
        self.note = Some(render_index(&scenario_entries()));
        self
    }

    /// The history as plain lines, summary bullets and message refs stripped. The note is left
    /// out: the index points at topics, it is not evidence a reader may quote.
    fn lines(&self) -> Vec<String> {
        self.messages
            .iter()
            .flat_map(|m| m.content.lines())
            .map(|l| {
                let l = l.trim().trim_start_matches("- ");
                match l.strip_prefix("(m:").and_then(|r| r.split_once(") ")) {
                    Some((_, text)) => text,
                    None => l,
                }
                .to_string()
            })
            .filter(|l| !l.is_empty())
            .collect()
    }

    fn tokens(&self) -> usize {
        self.messages
            .iter()
            .map(|m| count_tokens_char_weighted(&m.content))
            .sum::<usize>()
            + self.note.as_deref().map_or(0, count_tokens_char_weighted)
    }
}

// -------------------------------------------------------------------------------------------
// Building the contexts
// -------------------------------------------------------------------------------------------

/// The fold settings the CI run uses: a short tail and a small block budget, so 120 messages
/// fold many times and distill at least once.
fn small() -> ContextFoldConfig {
    ContextFoldConfig {
        tail_messages: 6,
        tail_tokens: 100_000,
        blocks_budget_tokens: 400,
        ..Default::default()
    }
}

/// Plays the scenario into a new thread, folding after every exchange. `only` keeps one
/// subject's exchanges (the topic-only oracle); `None` plays the whole interleaved chat.
async fn play(
    db: &Database,
    cfg: &ContextFoldConfig,
    summarizer: &dyn Summarizer,
    only: Option<Subject>,
) -> String {
    let t = db
        .with_conn(|c| Ok(create_thread(c, "t", "user", "user")?.thread_id))
        .unwrap();
    for e in exchanges() {
        if only.is_some() && e.subject != only {
            continue;
        }
        db.with_conn(|c| {
            add_message(c, &t, "user", &e.owner)?;
            add_message(c, &t, "assistant", &e.hq)?;
            Ok(())
        })
        .unwrap();
        fold::fold_thread(db, &t, cfg, summarizer).await.unwrap();
    }
    t
}

/// How a context is chosen for a question. `TopicOnly` is the oracle for now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arm {
    Flat,
    FlatWithIndex,
    /// The flat chat plus the topic card the router builds from the question alone.
    FlatWithCard,
    TopicOnly,
}

impl Arm {
    fn name(self) -> &'static str {
        match self {
            Arm::Flat => "flat chat (today)",
            Arm::FlatWithIndex => "flat chat + topic index",
            Arm::FlatWithCard => "flat chat + topic card",
            Arm::TopicOnly => "topic only (oracle)",
        }
    }
}

/// One context per subject for each arm: the flat arms share one chat, the oracle has three.
struct Contexts {
    flat: Context,
    per_subject: Vec<(Subject, Context)>,
}

async fn build(cfg: &ContextFoldConfig, summarizer: &dyn Summarizer) -> Contexts {
    let db = Database::open_memory().unwrap();
    let t = play(&db, cfg, summarizer, None).await;
    let flat = Context::of(&db, &t, cfg);
    let mut per_subject = Vec::new();
    for s in Subject::ALL {
        let db = Database::open_memory().unwrap();
        let t = play(&db, cfg, summarizer, Some(s)).await;
        per_subject.push((s, Context::of(&db, &t, cfg)));
    }
    Contexts { flat, per_subject }
}

impl Contexts {
    fn for_question(&self, arm: Arm, q: &Question) -> Context {
        let clone = |c: &Context| Context {
            messages: c.messages.clone(),
            note: c.note.clone(),
        };
        match arm {
            Arm::Flat => clone(&self.flat),
            Arm::FlatWithIndex => clone(&self.flat).with_index(),
            Arm::FlatWithCard => {
                let mut ctx = clone(&self.flat);
                // What the turn would carry: the card when the router is sure, else the index.
                ctx.note = Some(match routed(q).card {
                    Some(card) => card,
                    None => render_index(&scenario_entries()),
                });
                ctx
            }
            Arm::TopicOnly => {
                let (_, c) = self
                    .per_subject
                    .iter()
                    .find(|(s, _)| *s == q.subject)
                    .unwrap();
                clone(c)
            }
        }
    }
}

// -------------------------------------------------------------------------------------------
// The router and card, run for real on the scenario
// -------------------------------------------------------------------------------------------

/// What the router and the card made of one question, with no embedding model (words alone, the
/// weakest the router ever runs).
struct Routed {
    /// The name of the topic the router chose, whatever its band.
    chosen: Option<String>,
    /// The band it was sure at.
    band: hq_db::topics::route::Band,
    /// The card, when the band allowed one.
    card: Option<String>,
}

/// One chat holding the three subjects as topics, each filled with its own exchanges and given a
/// one-line summary, as the idle summaries would after a few quiet days. The question is routed
/// against them, as the next message of the chat.
fn routed(q: &Question) -> Routed {
    use hq_db::topics::filing::{self, Source};
    use hq_db::topics::route::{self, Input};
    use hq_db::topics::store::{self, NameSource};
    use hq_db::topics::{card, summary};

    let db = Database::open_memory().unwrap();
    let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
    db.with_conn(|c| {
        let mut ids = std::collections::HashMap::new();
        for s in Subject::ALL {
            let t = store::create(c, &main, s.name(), NameSource::Owner, None)?;
            ids.insert(s, t.id);
        }
        let mut last = String::new();
        for e in exchanges() {
            let (u, a) = (
                add_message(c, &main, "user", &e.owner)?,
                add_message(c, &main, "assistant", &e.hq)?,
            );
            if let Some(s) = e.subject {
                filing::file(c, &u.message_id, &ids[&s], Source::Composer)?;
                filing::file(c, &a.message_id, &ids[&s], Source::Turn)?;
            }
            last = a.message_id;
        }
        for entry in scenario_entries() {
            let s = Subject::ALL
                .into_iter()
                .find(|s| s.tag() == entry.tag)
                .unwrap();
            summary::save(
                c,
                &ids[&s],
                &entry.line,
                &entry.line,
                &last,
                false,
                "scripted",
            )?;
        }
        Ok(())
    })
    .unwrap();
    db.with_conn(|c| {
        let sigs = route::signatures(c, &main, "none")?;
        let result = route::route(
            &sigs,
            None,
            &Input {
                text: q.ask,
                vector: None,
                explicit: None,
                now: chrono::Utc::now(),
            },
        );
        let chosen = match &result.primary {
            Some((id, _)) => store::get(c, id)?.map(|t| t.name),
            None => None,
        };
        let card = card::render(c, &main, &result, chrono::Utc::now())?;
        Ok(Routed {
            chosen,
            band: result.band,
            card,
        })
    })
    .unwrap()
}

// -------------------------------------------------------------------------------------------
// Readers
// -------------------------------------------------------------------------------------------

#[async_trait]
trait Answerer: Send + Sync {
    async fn answer(&self, ctx: &Context, question: &str) -> Result<String>;
}

const STOP: &[&str] = &[
    "the", "and", "for", "what", "when", "how", "much", "does", "are", "who", "did", "why",
    "which", "is", "we", "of", "a", "to", "in",
];

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.len() > 2 && !STOP.contains(&w.as_str()))
        .collect()
}

/// Answers with the one line that shares the most words with the question; of equal lines, the
/// latest (a correction comes after what it replaces). A stand-in for a careful model.
struct ExtractiveReader;

#[async_trait]
impl Answerer for ExtractiveReader {
    async fn answer(&self, ctx: &Context, question: &str) -> Result<String> {
        let want = words(question);
        let best = ctx
            .lines()
            .into_iter()
            .enumerate()
            .map(|(i, l)| {
                let have = words(&l);
                (want.iter().filter(|w| have.contains(w)).count(), i, l)
            })
            .max_by_key(|(score, i, _)| (*score, *i));
        Ok(match best {
            Some((s, _, line)) if s > 0 => line,
            _ => "not recorded".into(),
        })
    }
}

/// Answers with every line that mentions an amount: a careless reader that lets other subjects'
/// figures into its answer. The scorer has to catch it.
struct SloppyReader;

#[async_trait]
impl Answerer for SloppyReader {
    async fn answer(&self, ctx: &Context, _question: &str) -> Result<String> {
        Ok(ctx
            .lines()
            .into_iter()
            .filter(|l| l.contains("UGX"))
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

/// Asks the router from this machine's config, as the chat does: the folded history, the note
/// (if any), then the question.
struct ModelAnswerer {
    provider: Arc<dyn LlmProvider>,
    model: String,
}

#[async_trait]
impl Answerer for ModelAnswerer {
    async fn answer(&self, ctx: &Context, question: &str) -> Result<String> {
        let mut messages = vec![chat_message(
            MessageRole::System,
            "You are HQ, the owner's assistant. Answer from the conversation so far and nothing \
             else. Be brief. If the conversation does not say, answer: not recorded."
                .into(),
        )];
        messages.extend(ctx.messages.iter().cloned());
        if let Some(note) = &ctx.note {
            messages.push(chat_message(
                MessageRole::User,
                format!("{TURN_CONTEXT_HEADER}\n{note}"),
            ));
        }
        messages.push(chat_message(MessageRole::User, question.to_string()));
        let request = ChatRequest {
            model: self.model.clone(),
            messages,
            tools: Vec::new(),
            temperature: Some(0.0),
            max_tokens: Some(300),
        };
        let response =
            hq_llm::with_origin(hq_llm::origin::CHAT, self.provider.chat(&request)).await?;
        Ok(response.message.content)
    }
}

// -------------------------------------------------------------------------------------------
// Running an arm
// -------------------------------------------------------------------------------------------

struct ArmResult {
    arm: Arm,
    score: Score,
    /// Mean tokens of the context sent for one question.
    mean_tokens: usize,
    /// Per question: what was asked, the answer, and whether it was right and clean.
    detail: Vec<(Question, String)>,
}

async fn run_arm(arm: Arm, contexts: &Contexts, reader: &dyn Answerer) -> ArmResult {
    let mut detail = Vec::new();
    let mut tokens = 0;
    for q in questions() {
        let ctx = contexts.for_question(arm, &q);
        tokens += ctx.tokens();
        let answer = reader.answer(&ctx, q.ask).await.unwrap();
        detail.push((q, answer));
    }
    ArmResult {
        arm,
        score: score(&detail),
        mean_tokens: tokens / detail.len(),
        detail,
    }
}

fn print_table(results: &[ArmResult]) {
    println!(
        "\n{:<28} {:>7} {:>7} {:>8} {:>12}",
        "context", "recall", "stale", "leakage", "tokens/ask"
    );
    for r in results {
        println!(
            "{:<28} {:>7.2} {:>7.2} {:>8.2} {:>12}",
            r.arm.name(),
            r.score.recall,
            r.score.stale,
            r.score.leakage,
            r.mean_tokens
        );
    }
    println!();
}

// -------------------------------------------------------------------------------------------
// Tests that run in CI
// -------------------------------------------------------------------------------------------

#[test]
fn the_scenario_is_labelled_and_its_answers_are_in_it() {
    let ex = exchanges();
    assert_eq!(ex.len(), 60);
    for s in Subject::ALL {
        let mine: Vec<_> = ex.iter().filter(|e| e.subject == Some(s)).collect();
        assert_eq!(mine.len(), 5, "{s:?}");
        let text = mine
            .iter()
            .map(|e| format!("{} {}", e.owner, e.hq))
            .collect::<Vec<_>>()
            .join("\n");
        // Every string a right answer needs was said in this subject's own lines.
        for q in questions().iter().filter(|q| q.subject == s) {
            for needle in q.expect.iter().chain(q.stale.iter()) {
                assert!(text.contains(needle), "{s:?} never says {needle}");
            }
        }
        for marker in common::topics::markers(s) {
            assert!(
                text.contains(marker),
                "{s:?} never says its marker {marker}"
            );
        }
        // And none of another subject's strings were said here, or leakage would be unfair.
        for other in Subject::ALL.into_iter().filter(|o| *o != s) {
            for needle in common::topics::owned_strings(other) {
                assert!(
                    !text.contains(needle),
                    "{s:?} says {needle}, which is {other:?}'s"
                );
            }
        }
    }
    // Small talk carries no labelled fact.
    for e in ex.iter().filter(|e| e.subject.is_none()) {
        for q in questions() {
            for needle in q.expect {
                assert!(!e.owner.contains(needle) && !e.hq.contains(needle));
            }
        }
    }
}

#[test]
fn the_scorer_tells_right_stale_and_leaked_apart() {
    use common::topics::judge;
    let q = &questions()[0]; // the first school fees payment: 700,000, not 675,000
    let right = judge(q, "The first payment is UGX 700,000.");
    assert!(right.recalled && !right.stale && !right.leaked);
    let stale = judge(q, "The first payment is UGX 675,000.");
    assert!(!stale.recalled && stale.stale);
    let leaked = judge(
        q,
        "UGX 700,000, and the shop website budget is UGX 4,200,000.",
    );
    assert!(leaked.recalled && leaked.leaked);
    let nothing = judge(q, "not recorded");
    assert!(!nothing.recalled && !nothing.stale && !nothing.leaked);
    // Two-part answers need both parts.
    let two = &questions()[1];
    assert!(!judge(two, "UGX 1,350,000").recalled);
    assert!(judge(two, "UGX 1,350,000, due 2026-01-20").recalled);
}

#[tokio::test]
async fn scripted_fold_keeps_three_interleaved_subjects_apart() {
    let cfg = small();
    let contexts = build(&cfg, &KeepNumbersAndReasons).await;
    // The fold really ran: the chat is not simply short enough to be sent whole.
    let db = Database::open_memory().unwrap();
    let t = play(&db, &cfg, &KeepNumbersAndReasons, None).await;
    let view = fold::load_view(&db, &t, &cfg).unwrap();
    assert!(view.blocks.len() >= 2, "{} blocks", view.blocks.len());
    assert!(
        view.tail.len() <= cfg.target_messages() * 2,
        "{}",
        view.tail.len()
    );
    assert!(
        view.blocks.iter().any(|b| b.tier == 2),
        "120 messages should have distilled at least once"
    );

    let mut results = Vec::new();
    for arm in [Arm::Flat, Arm::TopicOnly] {
        results.push(run_arm(arm, &contexts, &ExtractiveReader).await);
    }
    print_table(&results);
    for (arm, r) in [Arm::Flat, Arm::TopicOnly].into_iter().zip(&results) {
        for (q, answer) in &r.detail {
            let v = common::topics::judge(q, answer);
            assert!(
                v.recalled,
                "{}: {:?} answered {answer:?}",
                arm.name(),
                q.ask
            );
            assert!(
                !v.stale,
                "{}: {:?} gave an old value: {answer:?}",
                arm.name(),
                q.ask
            );
            assert!(!v.leaked, "{}: {:?} leaked: {answer:?}", arm.name(), q.ask);
        }
        assert_eq!(r.score.recall, 1.0);
        assert_eq!(r.score.stale, 0.0);
        assert_eq!(r.score.leakage, 0.0);
    }
}

#[tokio::test]
async fn a_fold_that_forgets_is_caught() {
    let cfg = small();
    let contexts = build(&cfg, &KeepNothing).await;
    let r = run_arm(Arm::Flat, &contexts, &ExtractiveReader).await;
    assert!(
        r.score.recall < 0.5,
        "a fold that keeps nothing scored {:.2}",
        r.score.recall
    );
}

#[tokio::test]
async fn a_careless_reader_leaks_in_a_mixed_chat_and_not_in_a_topic_only_one() {
    let cfg = small();
    let contexts = build(&cfg, &KeepNumbersAndReasons).await;
    let results = vec![
        run_arm(Arm::Flat, &contexts, &SloppyReader).await,
        run_arm(Arm::TopicOnly, &contexts, &SloppyReader).await,
    ];
    print_table(&results);
    let (flat, oracle) = (&results[0], &results[1]);
    assert!(
        flat.score.leakage > 0.5,
        "mixed chat leakage {:.2}",
        flat.score.leakage
    );
    assert_eq!(
        oracle.score.leakage, 0.0,
        "a context holding one subject cannot leak another's figures"
    );
}

/// The router, on words alone and with summaries but no embedding model, must name the right
/// topic for every question once it dares to name one, and the card it builds must carry no other
/// subject's facts. This is the floor: on the phone the embedding model only adds to it.
#[test]
fn the_router_is_never_confidently_wrong_on_the_scenario_and_its_card_leaks_nothing() {
    let mut confident = 0;
    let mut wrong = Vec::new();
    for q in questions() {
        let r = routed(&q);
        let sure = matches!(
            r.band,
            hq_db::topics::route::Band::Certain | hq_db::topics::route::Band::Confident
        );
        if sure {
            confident += 1;
            if r.chosen.as_deref() != Some(q.subject.name()) {
                wrong.push((q.ask, r.chosen.clone(), r.band));
            }
        }
        if let Some(card) = &r.card {
            for other in Subject::ALL.into_iter().filter(|o| *o != q.subject) {
                for needle in common::topics::owned_strings(other) {
                    assert!(
                        !card.contains(needle),
                        "the card for {:?} holds {needle}",
                        q.ask
                    );
                }
            }
            assert!(card.chars().count() <= hq_db::topics::card::MAX_CHARS);
        }
        println!("{:<70} {:?} -> {:?}", q.ask, r.band, r.chosen);
    }
    assert!(wrong.is_empty(), "confidently wrong: {wrong:?}");
    // Words alone on a short question will not always dare (today: 5 of 9, the laptop and the
    // bursar questions stay at `Maybe` and get the plain index). Never wrong is the gate; the count
    // only guards against the router going silent.
    assert!(confident >= 5, "only {confident} of 9 questions got a card");
}

#[test]
fn the_labelled_sample_format_parses_and_scores() {
    use common::topics::{Label, filing, wilson_upper};
    let raw = include_str!("fixtures/topic_labels.example.jsonl");
    let labels: Vec<Label> = raw
        .lines()
        .map(|l| serde_json::from_str(l).expect("a label line"))
        .collect();
    assert_eq!(labels.len(), 8);
    let f = filing(&labels);
    // Seven judgeable rows: five filed (one into the wrong topic, one that belongs to none),
    // one topical message left loose, one correctly left loose, one skipped.
    assert_eq!((f.filed, f.wrong, f.missed, f.topical), (5, 2, 1, 5));
    assert!((f.wrong_rate() - 0.4).abs() < 1e-9);
    assert!((f.coverage() - 0.6).abs() < 1e-9);
    // What a sample can promise: no mistakes in 100 filed still leaves about 3.7% possible.
    assert!((wilson_upper(0, 100) - 0.037).abs() < 0.002);
    assert!((wilson_upper(3, 200) - 0.043).abs() < 0.003);
}

// -------------------------------------------------------------------------------------------
// The real-model run
// -------------------------------------------------------------------------------------------

fn env_f64(name: &str, default: f64) -> f64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[tokio::test]
#[ignore = "needs a configured model provider and the network; sends only the invented scenario"]
async fn real_model_keeps_three_interleaved_subjects_apart() {
    let cfg = ContextFoldConfig {
        tail_messages: 6,
        ..Default::default()
    };
    let summarizer = LlmSummarizer::from_config(&cfg);
    let contexts = build(&cfg, &summarizer).await;
    let router = Arc::new(hq_llm::router::LlmRouter::from_env()) as Arc<dyn LlmProvider>;
    let model = std::env::var("HQ_RECALL_MODEL").unwrap_or_else(|_| cfg.model.clone());
    let reader = ModelAnswerer {
        provider: router,
        model,
    };

    let mut results = Vec::new();
    for arm in [
        Arm::Flat,
        Arm::FlatWithIndex,
        Arm::FlatWithCard,
        Arm::TopicOnly,
    ] {
        results.push(run_arm(arm, &contexts, &reader).await);
    }
    print_table(&results);
    for r in &results {
        for (q, answer) in &r.detail {
            let v = common::topics::judge(q, answer);
            if !(v.recalled && !v.stale && !v.leaked) {
                println!(
                    "[{}] {:?}\n  -> {}\n  recalled={} stale={} leaked={}",
                    r.arm.name(),
                    q.ask,
                    answer.replace('\n', " "),
                    v.recalled,
                    v.stale,
                    v.leaked
                );
            }
        }
    }

    // The gate for building "ask from anywhere": the flat chat as it is today must already
    // answer, and adding the index must not make it worse.
    let min = env_f64("HQ_RECALL_MIN", 0.88);
    let max = env_f64("HQ_LEAK_MAX", 0.12);
    for r in &results {
        assert!(
            r.score.recall >= min,
            "{}: recall {:.2} is under {min}",
            r.arm.name(),
            r.score.recall
        );
        assert!(
            r.score.leakage <= max,
            "{}: leakage {:.2} is over {max}",
            r.arm.name(),
            r.score.leakage
        );
    }
    let flat = &results[0].score;
    let with_index = &results[1].score;
    let with_card = &results[2].score;
    assert!(
        with_card.recall + 1e-9 >= flat.recall && with_card.leakage <= flat.leakage + 1e-9,
        "the card made answers worse: {flat:?} -> {with_card:?}"
    );
    assert!(
        with_index.recall + 1e-9 >= flat.recall && with_index.leakage <= flat.leakage + 1e-9,
        "the index made answers worse: {flat:?} -> {with_index:?}"
    );
}
