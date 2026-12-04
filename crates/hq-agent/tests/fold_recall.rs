//! The context fold over a long chat (`docs/plans/context-fold.md`).
//!
//! The regression tests use a summarizer that keeps every `FACT:` line, so they check the
//! mechanics: nothing planted is lost through folds and distillation, the history stays bounded,
//! and the bytes in front of the newest block never change between turns (what lets a provider's
//! prompt cache keep working).
//!
//! The topic index (Topics build spec, section 8.2) is tested here against a stand-in
//! (`common/topics.rs::render_index`): whatever builder replaces it must keep the index at the
//! tail of the prompt and byte-stable, so a topic changing never rewrites the cached front.
//!
//! `real_model_keeps_amounts_decisions_and_open_asks` runs the real summary rules against a
//! model and is opt-in, since it needs a configured provider and the network:
//! `cargo test -p hq-agent --test fold_recall -- --ignored`.

mod common;

use anyhow::Result;
use async_trait::async_trait;
use common::topics::{INDEX_CAP, IndexEntry, TopicState, render_index, scenario_entries};
use hq_agent::fold::{self, LlmSummarizer, Summarizer, rules};
use hq_core::config::ContextFoldConfig;
use hq_db::Database;
use hq_db::chat::{add_message, create_thread};

struct KeepFacts;

#[async_trait]
impl Summarizer for KeepFacts {
    fn model(&self) -> String {
        "keep-facts".into()
    }
    async fn summarize(&self, _rules: &str, input: &str) -> Result<String> {
        let facts: Vec<String> = input
            .lines()
            .map(str::trim)
            .filter_map(|l| l.find("FACT:").map(|i| format!("- {}", &l[i..])))
            .collect();
        Ok(format!("Goal as of this block: test\n{}", facts.join("\n")))
    }
}

fn history(db: &Database, t: &str, cfg: &ContextFoldConfig) -> Vec<String> {
    let view = fold::load_view(db, t, cfg).unwrap();
    fold::block_messages(&view.blocks)
        .into_iter()
        .map(|m| format!("user: {}", m.content))
        .chain(
            view.tail
                .into_iter()
                .map(|m| format!("{}: {}", m.message.role, m.message.content)),
        )
        .collect()
}

fn small() -> ContextFoldConfig {
    ContextFoldConfig {
        tail_messages: 6,
        tail_tokens: 100_000,
        blocks_budget_tokens: 1_000,
        ..Default::default()
    }
}

#[tokio::test]
async fn two_hundred_turns_keep_every_fact_and_stay_bounded() {
    let db = Database::open_memory().unwrap();
    let t = db
        .with_conn(|c| Ok(create_thread(c, "t", "user", "user")?.thread_id))
        .unwrap();
    let cfg = small();
    let mut planted = Vec::new();
    for turn in 0..200 {
        let user = if turn % 7 == 0 {
            let fact = format!(
                "FACT: turn {turn} deposit UGX {} for the plan agreed with the bank, the school and the landlord after the long call",
                1_000 * turn
            );
            planted.push(fact.clone());
            format!("Please note this.\n{fact}")
        } else {
            format!("small talk {turn}")
        };
        db.with_conn(|c| {
            add_message(c, &t, "user", &user)?;
            add_message(c, &t, "assistant", &format!("ok {turn}"))?;
            Ok(())
        })
        .unwrap();
        fold::fold_thread(&db, &t, &cfg, &KeepFacts).await.unwrap();
    }
    let seen = history(&db, &t, &cfg).join("\n");
    for fact in &planted {
        assert!(seen.contains(fact.as_str()), "lost {fact}");
    }
    let view = fold::load_view(&db, &t, &cfg).unwrap();
    assert!(
        view.tail.len() <= cfg.target_messages() * 2,
        "{}",
        view.tail.len()
    );
    assert!(
        view.blocks.iter().any(|b| b.tier == 2),
        "200 turns should have distilled at least once"
    );
}

#[tokio::test]
async fn the_bytes_before_the_newest_block_never_change() {
    let db = Database::open_memory().unwrap();
    let t = db
        .with_conn(|c| Ok(create_thread(c, "t", "user", "user")?.thread_id))
        .unwrap();
    // No distillation here: that is the one rare step allowed to rewrite the front.
    let cfg = ContextFoldConfig {
        blocks_budget_tokens: 1_000_000,
        ..small()
    };
    let mut previous: Vec<String> = Vec::new();
    let mut folds = 0;
    for turn in 0..80 {
        db.with_conn(|c| {
            add_message(c, &t, "user", &format!("FACT: question {turn}"))?;
            add_message(c, &t, "assistant", &format!("answer {turn}"))?;
            Ok(())
        })
        .unwrap();
        let before = fold::load_view(&db, &t, &cfg).unwrap().blocks.len();
        fold::fold_thread(&db, &t, &cfg, &KeepFacts).await.unwrap();
        let now = history(&db, &t, &cfg);
        let blocks_now = fold::load_view(&db, &t, &cfg).unwrap().blocks.len();
        if blocks_now == before {
            // No fold: last turn's history is an exact prefix of this one's.
            assert_eq!(&now[..previous.len()], &previous[..], "turn {turn}");
        } else {
            // A fold: every block that existed is unchanged and still in front.
            folds += 1;
            assert_eq!(&now[..before], &previous[..before], "turn {turn}");
        }
        previous = now;
    }
    assert!(folds >= 5, "{folds}");
}

#[tokio::test]
async fn editing_an_old_message_unfolds_what_followed_it() {
    let db = Database::open_memory().unwrap();
    let t = db
        .with_conn(|c| Ok(create_thread(c, "t", "user", "user")?.thread_id))
        .unwrap();
    let cfg = small();
    let mut ids = Vec::new();
    for turn in 0..30 {
        let id = db
            .with_conn(|c| {
                let u = add_message(c, &t, "user", &format!("FACT: q{turn}"))?;
                add_message(c, &t, "assistant", &format!("a{turn}"))?;
                Ok(u.message_id)
            })
            .unwrap();
        ids.push(id);
        fold::fold_thread(&db, &t, &cfg, &KeepFacts).await.unwrap();
    }
    db.with_conn(|c| hq_db::chat::delete_messages_from(c, &t, &ids[5]))
        .unwrap();
    let seen = history(&db, &t, &cfg).join("\n");
    assert!(seen.contains("FACT: q4"));
    assert!(
        !seen.contains("FACT: q5"),
        "a deleted message must not live on in a block"
    );
    assert!(!seen.contains("FACT: q20"));
}

#[tokio::test]
#[ignore = "needs a configured model provider and the network"]
async fn real_model_keeps_amounts_decisions_and_open_asks() {
    let db = Database::open_memory().unwrap();
    let t = db
        .with_conn(|c| Ok(create_thread(c, "t", "user", "user")?.thread_id))
        .unwrap();
    let script = [
        (
            "user",
            "The school fees for term two are UGX 1,350,000, due on 2026-01-20.",
        ),
        ("assistant", "Noted: UGX 1,350,000 due 2026-01-20."),
        (
            "user",
            "Let's pay it in two parts, because my second salary lands on the 25th.",
        ),
        (
            "assistant",
            "Plan: two payments. I'll remind you on the 24th for the second one.",
        ),
        (
            "user",
            "Also send the landlord the revised budget when you can.",
        ),
        ("assistant", "Will do once you confirm the rent figure."),
        (
            "user",
            "Actually make the first payment UGX 700,000, not half.",
        ),
        (
            "assistant",
            "Updated: first payment UGX 700,000, the rest after the 25th.",
        ),
    ];
    db.with_conn(|c| {
        for (role, text) in script {
            add_message(c, &t, role, text)?;
        }
        for i in 0..12 {
            add_message(c, &t, "user", &format!("unrelated question {i}"))?;
            add_message(c, &t, "assistant", &format!("unrelated answer {i}"))?;
        }
        Ok(())
    })
    .unwrap();
    let cfg = ContextFoldConfig {
        tail_messages: 4,
        ..Default::default()
    };
    let summarizer = LlmSummarizer::from_config(&cfg);
    fold::fold_thread(&db, &t, &cfg, &summarizer).await.unwrap();
    let view = fold::load_view(&db, &t, &cfg).unwrap();
    let text = view
        .blocks
        .iter()
        .map(|b| b.summary.clone())
        .collect::<Vec<_>>()
        .join("\n");
    println!("{text}");
    for needle in ["1,350,000", "700,000", "25", "landlord", "Open objectives"] {
        assert!(text.contains(needle), "summary lost {needle}:\n{text}");
    }
    assert!(text.contains("Goal as of this block"));
    let _ = rules::TIER1_RULES;
}

// -------------------------------------------------------------------------------------------
// The topic index at the prompt tail (not built yet: the tests hold a stand-in to the rules the
// real builder must keep, section 8.2 of the Topics build spec).
// -------------------------------------------------------------------------------------------

use hq_core::types::TURN_CONTEXT_HEADER;

const SYSTEM: &str = "You are HQ, the owner's assistant.";

/// Where the index goes in the prompt. `Head` is the wrong answer the tests must catch: with
/// `context_fold.stable_prompt` off, volatile blocks join the system prompt.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Placement {
    Tail,
    Head,
}

/// One turn's prompt as the provider sees it, in the order it is sent: the system prompt, the
/// folded history (blocks, then the raw tail), the per-turn note, the owner's new message.
struct Prompt {
    /// Everything before the per-turn note, with the blocks part measured separately.
    front: String,
    blocks_len: usize,
    full: String,
}

fn prompt(
    db: &Database,
    thread: &str,
    cfg: &ContextFoldConfig,
    index: &str,
    placement: Placement,
    user: &str,
) -> Prompt {
    let view = fold::load_view(db, thread, cfg).unwrap();
    let head = match placement {
        Placement::Head => format!("system: {SYSTEM}\n{index}\n"),
        Placement::Tail => format!("system: {SYSTEM}\n"),
    };
    let blocks: String = fold::block_messages(&view.blocks)
        .into_iter()
        .map(|m| format!("user: {}\n", m.content))
        .collect();
    let tail: String = view
        .tail
        .into_iter()
        .map(|m| format!("{}: {}\n", m.message.role, m.message.content))
        .collect();
    let note = match placement {
        Placement::Tail => format!("user: {TURN_CONTEXT_HEADER}\n{index}\n"),
        Placement::Head => String::new(),
    };
    let front = format!("{head}{blocks}{tail}");
    Prompt {
        blocks_len: head.len() + blocks.len(),
        full: format!("{front}{note}user: {user}\n"),
        front,
    }
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count()
}

/// The topics at one turn: they come and go, change state and are renamed while the chat runs.
fn topics_at(turn: usize) -> Vec<IndexEntry> {
    let mut entries = scenario_entries();
    let extra = |tag: &str, i: i64| IndexEntry {
        tag: tag.to_string(),
        name: format!("Topic {tag}"),
        state: TopicState::Open,
        line: "something small".to_string(),
        last_activity_at: i,
    };
    if turn >= 10 {
        entries.push(extra("tax-return", turn as i64));
    }
    if turn >= 20 {
        entries[1].state = TopicState::Folded;
    }
    if turn >= 30 {
        entries[2].name = "Laptop as the home server".to_string();
    }
    if turn >= 40 {
        entries.extend((0..14).map(|i| extra(&format!("extra-{i:02}"), i)));
    }
    if turn >= 50 {
        entries[0].state = TopicState::Settled;
    }
    // Activity moves every turn; it is not part of the index.
    for (i, e) in entries.iter_mut().enumerate() {
        e.last_activity_at = (turn * 7 + i) as i64;
    }
    entries
}

/// Plays 80 turns and, for each, checks that the bytes the previous prompt sent are still in
/// front of this one: the system prompt and the blocks always, and the raw tail too on a turn
/// that did not fold. Returns how many distinct indexes were sent and how many turns broke it.
async fn index_run(placement: Placement) -> (usize, usize) {
    let db = Database::open_memory().unwrap();
    let t = db
        .with_conn(|c| Ok(create_thread(c, "t", "user", "user")?.thread_id))
        .unwrap();
    let cfg = ContextFoldConfig {
        blocks_budget_tokens: 1_000_000,
        ..small()
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut broken = 0;
    let mut last: Option<Prompt> = None;
    let mut last_blocks = 0;
    for turn in 0..80 {
        db.with_conn(|c| {
            add_message(c, &t, "user", &format!("FACT: question {turn}"))?;
            add_message(c, &t, "assistant", &format!("answer {turn}"))?;
            Ok(())
        })
        .unwrap();
        fold::fold_thread(&db, &t, &cfg, &KeepFacts).await.unwrap();
        let blocks_now = fold::load_view(&db, &t, &cfg).unwrap().blocks.len();
        let index = render_index(&topics_at(turn));
        seen.insert(index.clone());
        let now = prompt(&db, &t, &cfg, &index, placement, &format!("next {turn}"));
        if let Some(prev) = &last {
            let shared = common_prefix(&prev.full, &now.full);
            let folded = blocks_now != last_blocks;
            // A fold keeps every block and the system prompt in front; a turn without one keeps
            // the whole previous front, raw tail included.
            let must_keep = if folded {
                prev.blocks_len
            } else {
                prev.front.len()
            };
            if shared < must_keep {
                broken += 1;
            }
        }
        // The index is sent after the history, never inside it.
        if placement == Placement::Tail {
            let at = now.full.find("Topics (").expect("the index is sent");
            assert!(
                at >= now.front.len(),
                "turn {turn}: the index sits inside the history"
            );
            assert!(!now.front.contains("Topics ("), "turn {turn}");
        }
        last_blocks = blocks_now;
        last = Some(now);
    }
    (seen.len(), broken)
}

#[tokio::test]
async fn an_index_at_the_tail_never_rewrites_the_cached_front() {
    let (distinct, broken) = index_run(Placement::Tail).await;
    // The topics changed under the run, or this proves nothing.
    assert!(distinct >= 6, "only {distinct} different indexes were sent");
    assert_eq!(
        broken, 0,
        "{broken} turns rewrote bytes the previous turn had sent"
    );
}

#[tokio::test]
async fn an_index_in_the_system_prompt_is_caught() {
    let (distinct, broken) = index_run(Placement::Head).await;
    assert!(distinct >= 6);
    assert!(
        broken >= 5,
        "an index in front of the history should break the prefix whenever it changes: {broken}"
    );
}

#[test]
fn the_index_is_byte_stable_and_sorted() {
    let entries = topics_at(30);
    let once = render_index(&entries);
    assert_eq!(once, render_index(&entries));
    // Any order in gives the same bytes out.
    let mut shuffled = entries.clone();
    shuffled.reverse();
    assert_eq!(once, render_index(&shuffled));
    shuffled.rotate_left(1);
    assert_eq!(once, render_index(&shuffled));
    // Sorted by tag, one line each.
    let tags: Vec<&str> = once
        .lines()
        .filter_map(|l| l.strip_prefix("- #"))
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    let mut sorted = tags.clone();
    sorted.sort_unstable();
    assert_eq!(tags, sorted);
    // Activity time, which moves every turn, is not in the bytes.
    let mut later = entries.clone();
    for e in &mut later {
        e.last_activity_at += 1_000_000;
    }
    assert_eq!(once, render_index(&later));
    assert!(!once.contains("1000"), "{once}");
}

#[test]
fn the_index_is_capped_and_leaves_out_settled_topics() {
    let all = topics_at(60);
    assert!(all.len() > INDEX_CAP + 1);
    let out = render_index(&all);
    let lines: Vec<&str> = out.lines().filter(|l| l.starts_with("- ")).collect();
    // Twelve topics and the "and N more" line.
    assert_eq!(lines.len(), INDEX_CAP + 1, "{out}");
    let live = all
        .iter()
        .filter(|e| e.state != TopicState::Settled)
        .count();
    assert!(
        lines
            .last()
            .unwrap()
            .contains(&format!("and {} more", live - INDEX_CAP))
    );
    // A settled topic is not named, and under the cap there is no "more" line.
    assert!(!out.contains("school-fees"));
    let few = render_index(&scenario_entries());
    assert!(!few.contains("more, search"));
    assert!(few.contains("#school-fees [open]"));
    // One line per topic is the budget: roughly 30 tokens each (section 8.1).
    for l in lines.iter().take(INDEX_CAP) {
        assert!(hq_core::tokens::count_tokens_char_weighted(l) <= 40, "{l}");
    }
}
