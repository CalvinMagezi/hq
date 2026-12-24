use super::*;
use crate::pool::Database;
use crate::tasks::{self, NewTask, TaskPatch};

const INIT: &str = "in-1";

fn db() -> Database {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        tasks::create_initiative(c, INIT, "personal", None, "Agent HQ", "agent-hq", "AHQ")?;
        Ok(())
    })
    .unwrap();
    db
}

fn mk(db: &Database, id: &str, title: &str, description: &str, tags: &[&str]) {
    let tags: Vec<String> = tags.iter().map(|t| t.to_string()).collect();
    db.with_conn(|c| {
        tasks::create_task(
            c,
            id,
            INIT,
            &NewTask {
                title,
                description,
                tags: &tags,
                created_by: "test",
                ..Default::default()
            },
        )
    })
    .unwrap();
}

/// Clusters of genuinely related tasks plus unrelated distractors.
const FIXTURE: &[(&str, &str, &str, &[&str])] = &[
    (
        "a1",
        "Stabilize web app streaming so responses cannot crash",
        "chat streaming render crash error boundary",
        &["stability", "streaming"],
    ),
    (
        "a2",
        "Recover chat stream after websocket disconnect",
        "streaming reconnect websocket resume",
        &["streaming"],
    ),
    (
        "a3",
        "Add error boundary around streamed markdown rendering",
        "render crash boundary markdown streaming",
        &["stability", "streaming"],
    ),
    (
        "b1",
        "Record task work-start timestamps",
        "lifecycle events in_progress timestamps",
        &["lifecycle", "timestamps"],
    ),
    (
        "b2",
        "Show task lifecycle history on detail page",
        "lifecycle events timeline",
        &["lifecycle"],
    ),
    (
        "b3",
        "Report average time from work start to review",
        "durations from lifecycle timestamps",
        &["timestamps"],
    ),
    (
        "c1",
        "Monthly retainer billing invoice for pharmacy client",
        "invoice and receipt",
        &[],
    ),
    (
        "c2",
        "Send invoice receipt for retainer payment",
        "receipt after payment",
        &[],
    ),
    (
        "c3",
        "Follow up overdue invoice payment",
        "client invoice payment reminder",
        &[],
    ),
    ("d1", "Call plumber about bathroom door", "", &["home"]),
    (
        "d2",
        "Update Rust toolchain on the CI runner",
        "compiler version",
        &["ci"],
    ),
    (
        "d3",
        "Plan family trip itinerary",
        "flights and hotel",
        &["travel"],
    ),
];

const RELATED_PAIRS: &[(&str, &str)] = &[
    ("a1", "a2"),
    ("a1", "a3"),
    ("a2", "a3"),
    ("b1", "b2"),
    ("b1", "b3"),
    ("b2", "b3"),
    ("c1", "c2"),
    ("c1", "c3"),
    ("c2", "c3"),
];

fn seed_fixture(db: &Database) {
    for (id, title, desc, tags) in FIXTURE {
        mk(db, id, title, desc, tags);
    }
}

fn sync_all(db: &Database) -> SyncReport {
    db.with_conn(|c| sync(c, DEFAULT_SYNC_BUDGET)).unwrap()
}

fn top_ids(db: &Database, id: &str, k: usize) -> Vec<String> {
    db.with_conn(|c| {
        Ok(inferred_links(c, id, k)?
            .into_iter()
            .map(|l| l.task.id)
            .collect())
    })
    .unwrap()
}

/// Every live task, tokenized: what the graph build reads.
fn load_docs(conn: &Connection) -> Result<Vec<Doc>> {
    Ok(load_rows(conn)?.into_iter().map(doc_from_row).collect())
}

#[test]
fn retrieval_quality_on_labeled_fixture() {
    const K: usize = 2;
    const MIN_PRECISION: f64 = 0.8;
    const MIN_RECALL: f64 = 0.8;
    let db = db();
    seed_fixture(&db);
    sync_all(&db);
    let related = |a: &str, b: &str| {
        RELATED_PAIRS
            .iter()
            .any(|(x, y)| (*x == a && *y == b) || (*x == b && *y == a))
    };
    let (mut hits, mut returned, mut expected) = (0usize, 0usize, 0usize);
    for (id, ..) in FIXTURE {
        expected += FIXTURE.iter().filter(|(o, ..)| related(id, o)).count();
        for other in top_ids(&db, id, K) {
            returned += 1;
            hits += usize::from(related(id, &other));
        }
    }
    let precision = hits as f64 / returned as f64;
    let recall = hits as f64 / expected as f64;
    println!("task graph fixture: precision@{K}={precision:.3} recall@{K}={recall:.3}");
    assert!(precision >= MIN_PRECISION, "precision@{K} {precision}");
    assert!(recall >= MIN_RECALL, "recall@{K} {recall}");
}

#[test]
fn inferred_links_carry_evidence_and_explicit_links_stay_separate() {
    let db = db();
    seed_fixture(&db);
    db.with_conn(|c| tasks::add_dependency(c, "a2", "a1", "test"))
        .unwrap();
    sync_all(&db);
    let (explicit, inferred) = db
        .with_conn(|c| Ok((explicit_links(c, "a2")?, inferred_links(c, "a2", 5)?)))
        .unwrap();
    assert_eq!(explicit.len(), 1);
    assert_eq!(explicit[0].kind, KIND_DEPENDS_ON);
    assert_eq!(explicit[0].task.id, "a1");
    let link = inferred
        .iter()
        .find(|l| l.task.id == "a1")
        .expect("a1 also similar");
    assert!(
        link.evidence["shared_terms"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t == "streaming")
    );
    assert!(
        link.evidence["shared_tags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t == "streaming")
    );
}

#[test]
fn edits_make_a_task_stale_and_sync_is_incremental() {
    let db = db();
    seed_fixture(&db);
    let first = sync_all(&db);
    assert_eq!(
        (first.tasks, first.reindexed),
        (FIXTURE.len(), FIXTURE.len())
    );
    assert_eq!(sync_all(&db).reindexed, 0);

    db.with_conn(|c| {
        tasks::update_task(
            c,
            "d1",
            &TaskPatch {
                title: Some("Fix invoice payment reminder emails".into()),
                ..Default::default()
            },
            None,
        )
    })
    .unwrap();
    let second = sync_all(&db);
    assert_eq!(second.reindexed, 1);
    assert!(top_ids(&db, "d1", 3).contains(&"c3".to_string()));
}

#[test]
fn sync_to_current_finishes_what_one_budgeted_pass_leaves() {
    let db = db();
    seed_fixture(&db);
    let report = db.with_conn(|c| sync_to_current(c, 4)).unwrap();
    assert_eq!(report.stale_remaining, 0);
    assert_eq!(report.reindexed, FIXTURE.len());
    let again = db.with_conn(|c| sync_to_current(c, 4)).unwrap();
    assert_eq!((again.reindexed, again.stale_remaining), (0, 0));
}

#[test]
fn deleted_tasks_are_pruned_and_budget_leaves_stale_remaining() {
    let db = db();
    seed_fixture(&db);
    let partial = db.with_conn(|c| sync(c, 4)).unwrap();
    assert_eq!(
        (partial.reindexed, partial.stale_remaining),
        (4, FIXTURE.len() - 4)
    );
    sync_all(&db);

    db.with_conn(|c| tasks::archive_task(c, "a2", false, "test"))
        .unwrap();
    let report = sync_all(&db);
    assert_eq!(report.removed, 1);
    assert!(!top_ids(&db, "a1", 10).contains(&"a2".to_string()));
    let orphans: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM task_graph_edges WHERE task_a = 'a2' OR task_b = 'a2'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(orphans, 0);
}

#[test]
fn shelved_tasks_stay_in_the_graph() {
    let db = db();
    seed_fixture(&db);
    sync_all(&db);
    let before = top_ids(&db, "a1", 10);
    assert!(before.contains(&"a2".to_string()));

    db.with_conn(|c| tasks::shelve_tasks(c, &["a2".to_string()]))
        .unwrap();
    let report = sync_all(&db);

    assert_eq!(report.removed, 0);
    assert_eq!(top_ids(&db, "a1", 10), before);
}

#[test]
fn rebuild_recovers_from_a_wiped_index_and_results_are_bounded() {
    let db = db();
    seed_fixture(&db);
    sync_all(&db);
    db.with_conn(|c| Ok(c.execute_batch("DELETE FROM task_graph_edges")?))
        .unwrap();
    assert!(top_ids(&db, "a1", 5).is_empty());
    db.with_conn(rebuild).unwrap();
    assert!(!top_ids(&db, "a1", 5).is_empty());
    assert_eq!(top_ids(&db, "a1", 1).len(), 1);
}

#[test]
fn empty_graph_and_untagged_lonely_task_fall_back_to_listing() {
    let db = db();
    mk(&db, "x1", "Quantum llama", "", &[]);
    mk(&db, "x2", "Sourdough starter", "", &[]);
    sync_all(&db);
    assert!(top_ids(&db, "x1", 5).is_empty());
    let listing = db.with_conn(|c| fallback_listing(c, "x1", 5)).unwrap();
    assert_eq!(listing.len(), 1);
    assert_eq!(listing[0].id, "x2");
}

#[test]
fn universal_tags_and_bare_numbers_do_not_create_links() {
    let db = db();
    mk(&db, "u1", "Budget 2026 limit 1,683,862", "", &["hq"]);
    mk(&db, "u2", "Fix gutter 2026", "", &["hq"]);
    mk(&db, "u3", "Order flowers", "", &["hq"]);
    sync_all(&db);
    assert!(top_ids(&db, "u1", 5).is_empty());
}

fn load_fixture(db: &Database) {
    for (id, title, description, tags) in FIXTURE {
        mk(db, id, title, description, tags);
    }
}

#[test]
fn a_near_copy_of_an_existing_task_is_called_a_likely_duplicate() {
    let db = db();
    load_fixture(&db);
    let found = db
        .with_conn(|c| {
            similar_to_text(
                c,
                None,
                INIT,
                "Stabilize the web app streaming so responses cannot crash",
                "chat streaming render crash error boundary",
                &["streaming".to_string()],
            )
        })
        .unwrap();
    assert_eq!(
        found.first().map(|s| s.task.id.as_str()),
        Some("a1"),
        "{found:?}"
    );
    assert!(found[0].score >= 0.45);
    assert!(
        found[0].evidence["shared_terms"]
            .as_array()
            .is_some_and(|t| !t.is_empty())
    );
}

#[test]
fn unrelated_text_matches_nothing_and_a_cluster_never_reaches_across() {
    let db = db();
    load_fixture(&db);
    let none = db
        .with_conn(|c| {
            similar_to_text(
                c,
                None,
                INIT,
                "Order new running shoes",
                "size ten, wide fit",
                &[],
            )
        })
        .unwrap();
    assert!(none.is_empty(), "{none:?}");
    for (id, title, description, tags) in FIXTURE {
        let cluster = &id[..1];
        let tags: Vec<String> = tags.iter().map(|t| t.to_string()).collect();
        let found = db
            .with_conn(|c| similar_to_text(c, Some(id), INIT, title, description, &tags))
            .unwrap();
        for s in &found {
            assert_eq!(
                &s.task.id[..1],
                cluster,
                "{id} matched {} from another cluster",
                s.task.id
            );
            assert_ne!(s.task.id, *id, "the task itself is excluded");
        }
    }
}

fn finish_with_lease(db: &Database, id: &str, minutes: i64) {
    db.with_conn(|c| {
        tasks::update_task(c, id, &TaskPatch { status: Some("complete".into()), ..Default::default() }, None)?;
        c.execute(
            "INSERT INTO task_work_sessions (id, task_id, actor, token_hash, started_at, ended_at, end_reason) \
             VALUES (?1, ?2, 'a', ?1, datetime('now', '-1 day'), datetime('now', '-1 day', ?3), 'released')",
            params![format!("ws-{id}"), id, format!("+{minutes} minutes")],
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn an_estimate_is_suggested_only_from_enough_real_samples_and_rounded() {
    let db = db();
    mk(
        &db,
        "s1",
        "Write the invoice receipt email template",
        "receipt invoice email",
        &[],
    );
    mk(
        &db,
        "s2",
        "Write the invoice receipt PDF template",
        "receipt invoice pdf",
        &[],
    );
    mk(
        &db,
        "s3",
        "Write the invoice receipt SMS template",
        "receipt invoice sms",
        &[],
    );
    let similar = |db: &Database| {
        db.with_conn(|c| {
            similar_to_text(
                c,
                None,
                INIT,
                "Write the invoice receipt template",
                "receipt invoice",
                &[],
            )
        })
        .unwrap()
    };
    let suggest = |db: &Database| db.with_conn(|c| suggest_estimate(c, &similar(db))).unwrap();

    assert!(suggest(&db).is_none(), "nothing has been finished yet");
    finish_with_lease(&db, "s1", 40);
    assert!(suggest(&db).is_none(), "one sample is not a pattern");
    finish_with_lease(&db, "s2", 50);
    finish_with_lease(&db, "s3", 62);
    let got = suggest(&db).unwrap();
    assert_eq!(
        got.minutes, 50,
        "the median of 40, 50 and 62, to the nearest five"
    );
    assert_eq!(got.based_on.len(), 3);
}

#[test]
fn many_completed_lookalikes_do_not_hide_an_open_duplicate() {
    let db = db();
    mk(
        &db,
        "open",
        "Write the invoice receipt template for email",
        "invoice receipt email template",
        &[],
    );
    for n in 0..8 {
        mk(
            &db,
            &format!("done-{n}"),
            "Write the invoice receipt template for email now",
            "invoice receipt email template now",
            &[],
        );
        db.with_conn(|c| {
            tasks::update_task(
                c,
                &format!("done-{n}"),
                &TaskPatch {
                    status: Some("complete".into()),
                    ..Default::default()
                },
                None,
            )
            .map(|_| ())
        })
        .unwrap();
    }
    let found = db
        .with_conn(|c| {
            similar_to_text(
                c,
                None,
                INIT,
                "Write the invoice receipt template for email",
                "invoice receipt email template",
                &[],
            )
        })
        .unwrap();
    assert!(found.iter().any(|s| s.task.id == "open"), "{found:?}");
    assert!(found.iter().filter(|s| s.task.status == "complete").count() <= MAX_SIMILAR);
}

#[test]
fn an_even_number_of_samples_takes_the_middle_of_the_two() {
    let db = db();
    mk(
        &db,
        "s1",
        "Write the invoice receipt email template",
        "receipt invoice email",
        &[],
    );
    mk(
        &db,
        "s2",
        "Write the invoice receipt PDF template",
        "receipt invoice pdf",
        &[],
    );
    finish_with_lease(&db, "s1", 30);
    finish_with_lease(&db, "s2", 60);
    let similar = db
        .with_conn(|c| {
            similar_to_text(
                c,
                None,
                INIT,
                "Write the invoice receipt template",
                "receipt invoice",
                &[],
            )
        })
        .unwrap();
    assert_eq!(
        db.with_conn(|c| suggest_estimate(c, &similar))
            .unwrap()
            .unwrap()
            .minutes,
        45
    );
}

#[test]
fn leases_shorter_than_a_minute_are_not_samples() {
    let db = db();
    mk(
        &db,
        "s1",
        "Write the invoice receipt email template",
        "receipt invoice email",
        &[],
    );
    mk(
        &db,
        "s2",
        "Write the invoice receipt PDF template",
        "receipt invoice pdf",
        &[],
    );
    for id in ["s1", "s2"] {
        db.with_conn(|c| {
            tasks::update_task(c, id, &TaskPatch { status: Some("complete".into()), ..Default::default() }, None)?;
            c.execute(
                "INSERT INTO task_work_sessions (id, task_id, actor, token_hash, started_at, ended_at, end_reason) \
                 VALUES (?1, ?2, 'a', ?1, datetime('now', '-1 hour'), datetime('now', '-1 hour', '+20 seconds'), 'released')",
                params![format!("ws-{id}"), id],
            )?;
            Ok(())
        })
        .unwrap();
    }
    let similar = db
        .with_conn(|c| {
            similar_to_text(
                c,
                None,
                INIT,
                "Write the invoice receipt template",
                "receipt invoice",
                &[],
            )
        })
        .unwrap();
    assert!(
        db.with_conn(|c| suggest_estimate(c, &similar))
            .unwrap()
            .is_none()
    );
}

// ─── Scale and concurrency ───────────────────────────────────────────────────────────────────────

/// A repeatable pseudo-random stream, so a failing corpus can be rebuilt.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

/// Docs with a skewed vocabulary (a few words everywhere, many rare), a few tags and initiatives:
/// the shape of a real task list.
fn synthetic_docs(n: usize, words_each: usize) -> Vec<Doc> {
    let mut rng = Lcg(7);
    let vocabulary: Vec<String> = (0..6000).map(|i| format!("word{i}")).collect();
    let tags = [
        "agent-hq", "android", "web", "security", "desktop", "vault", "hq-edge",
    ];
    (0..n)
        .map(|i| {
            let mut text = String::new();
            for _ in 0..words_each {
                // Cubing the draw makes low numbers (the common words) far likelier, with a long
                // tail of rare ones: roughly how task text is spread.
                let r = (rng.next() % 10000) as f64 / 10000.0;
                text.push_str(&vocabulary[(r * r * r * 6000.0) as usize]);
                text.push(' ');
            }
            let mut term_counts = HashMap::new();
            tokenize(
                &format!("title{} {}", i % 40, &text[..text.len() / 10]),
                TITLE_TERM_BOOST,
                &mut term_counts,
            );
            tokenize(&text, 1.0, &mut term_counts);
            let mut doc_tags = BTreeSet::new();
            for _ in 0..(rng.next() % 4) {
                doc_tags.insert(tags[(rng.next() % tags.len() as u64) as usize].to_string());
            }
            Doc {
                id: format!("t{i:05}"),
                initiative_id: format!("in-{}", i % 12),
                tags: doc_tags,
                term_counts,
                fingerprint: format!("{i}"),
            }
        })
        .collect()
}

/// What the index stored before the postings: every other doc compared with this one.
fn every_pair(corpus: &Corpus, i: usize) -> Vec<(usize, f64)> {
    let mut scored: Vec<(usize, f64)> = (0..corpus.docs.len())
        .filter(|j| *j != i)
        .filter_map(|j| corpus.compare(i, j).map(|(s, _)| (j, s)))
        .collect();
    scored.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then(corpus.docs[a.0].id.cmp(&corpus.docs[b.0].id))
    });
    scored.truncate(MAX_EDGES_PER_TASK);
    scored
}

/// Mutation: the postings skip a doc that shares only a tag, or drop a pair near the threshold.
#[test]
fn the_postings_find_exactly_the_neighbours_that_comparing_every_pair_finds() {
    let mut docs = synthetic_docs(400, 40);
    // Tasks filed from one template: far more than the kept ten tie, so their order decides.
    let template = docs[3].term_counts.clone();
    for doc in docs.iter_mut().skip(20).step_by(9) {
        doc.term_counts = template.clone();
    }
    let corpus = Corpus::new(docs);
    let postings = Postings::new(&corpus);
    let mut scratch = Scratch::new(corpus.docs.len());
    let mut with_neighbours = 0;
    for i in 0..corpus.docs.len() {
        let fast: Vec<(usize, f64)> = neighbours(&corpus, &postings, &mut scratch, i)
            .into_iter()
            .map(|(j, s, _)| (j, s))
            .collect();
        let slow = every_pair(&corpus, i);
        if !slow.is_empty() {
            with_neighbours += 1;
        }
        assert_eq!(fast.len(), slow.len(), "doc {i}");
        for (f, s) in fast.iter().zip(&slow) {
            assert_eq!(f.0, s.0, "doc {i}: same neighbour, same order");
            assert!((f.1 - s.1).abs() < 1e-9, "doc {i}: same score");
        }
    }
    assert!(
        with_neighbours > 100,
        "the corpus must have real neighbours to compare"
    );
}

fn file_db() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(&dir.path().join("_data").join("vault.db")).unwrap();
    db.with_conn(|c| {
        tasks::create_initiative(c, INIT, "personal", None, "Agent HQ", "agent-hq", "AHQ")?;
        Ok(())
    })
    .unwrap();
    (dir, db)
}

/// Mutation: `sync` takes the write lock even when nothing is stale. Another connection holds
/// the write lock the whole time; checking a current index must not notice.
#[test]
fn an_index_that_is_current_is_read_without_taking_the_write_lock() {
    let (dir, db) = file_db();
    seed_fixture(&db);
    sync_all(&db);

    let other = rusqlite::Connection::open(dir.path().join("_data").join("vault.db")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();

    let report = db
        .with_conn(|c| {
            c.execute_batch("PRAGMA busy_timeout=100")?;
            sync_to_current(c, DEFAULT_SYNC_BUDGET)
        })
        .unwrap();
    assert_eq!(
        (report.reindexed, report.removed, report.stale_remaining),
        (0, 0, 0)
    );
    other.execute_batch("ROLLBACK").unwrap();
}

/// Mutation (tried): the read and the write go back into one deferred transaction. A writer that
/// commits in between then makes `sync` fail with "database is locked" at once, and this fails.
#[test]
fn sync_waits_for_a_busy_writer_instead_of_failing() {
    use std::sync::{Arc, Barrier};
    let (dir, db) = file_db();
    let db = Arc::new(db);
    seed_fixture(&db);
    let path = dir.path().join("_data").join("vault.db");

    let barrier = Arc::new(Barrier::new(2));
    let writer = {
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch("PRAGMA busy_timeout=30000").unwrap();
            barrier.wait();
            for n in 0..120 {
                c.execute(
                    "UPDATE tasks SET description = ?1 WHERE id = 'a1'",
                    [format!("streaming crash {n}")],
                )
                .unwrap();
            }
        })
    };
    barrier.wait();
    // Each pass finds a1 changed again, so it reads, derives and writes while the other
    // connection keeps committing.
    for _ in 0..40 {
        db.with_conn(sync_to_current_default).unwrap();
    }
    writer.join().unwrap();
    db.with_conn(sync_to_current_default).unwrap();
    assert_eq!(db.with_conn(sync_to_current_default).unwrap().reindexed, 0);
}

fn sync_to_current_default(c: &Connection) -> Result<SyncReport> {
    sync_to_current(c, DEFAULT_SYNC_BUDGET)
}

/// Mutation: `apply` stops checking that a task is still live. A task archived after the
/// snapshot then gets edges and a node of its own that nothing would ever clean up.
#[test]
fn a_task_archived_while_the_index_was_being_derived_leaves_no_edges() {
    let db = db();
    seed_fixture(&db);
    let snapshot = db.with_conn(read_snapshot).unwrap();
    let corpus = Corpus::new(snapshot.rows.into_iter().map(doc_from_row).collect());
    let todo: Vec<usize> = (0..corpus.docs.len()).collect();
    let indexed = derive(&corpus, &Postings::new(&corpus), &todo);
    db.with_conn(|c| tasks::archive_task(c, "a2", false, "test"))
        .unwrap();
    db.with_conn(|c| {
        apply(
            c,
            &Plan {
                gone: Vec::new(),
                indexed,
            },
        )
    })
    .unwrap();
    let rows: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT COUNT(*) FROM task_graph_edges WHERE task_a = 'a2' OR task_b = 'a2') \
                      + (SELECT COUNT(*) FROM task_graph_nodes WHERE task_id = 'a2')",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(rows, 0);
}

/// Timing, not a gate: `cargo test -p hq-db --lib scale_numbers --release
/// -- --ignored --nocapture`.
#[test]
#[ignore = "timing only"]
fn scale_numbers() {
    let n = 3500;
    let corpus = Corpus::new(synthetic_docs(n, 250));
    let t = std::time::Instant::now();
    let postings = Postings::new(&corpus);
    let mut scratch = Scratch::new(n);
    let mut edges = 0;
    for i in 0..n {
        edges += neighbours(&corpus, &postings, &mut scratch, i).len();
    }
    let fast = t.elapsed();
    let sample = 60;
    let t = std::time::Instant::now();
    for i in 0..sample {
        let _ = every_pair(&corpus, i * (n / sample));
    }
    let slow = t.elapsed() * (n / sample) as u32;
    println!(
        "{n} tasks: postings {fast:?} for all ({edges} edges); every pair about {slow:?} for all"
    );
}

/// Timing, not a gate: what one `task_create` pays for its duplicate check on a big list.
#[test]
#[ignore = "timing only"]
fn similar_to_text_numbers() {
    let db = db();
    let docs = synthetic_docs(3500, 250);
    let text_of = |d: &Doc| -> String {
        let mut words: Vec<&String> = d.term_counts.keys().collect();
        words.sort();
        words
            .into_iter()
            .map(|w| w.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    };
    db.with_conn(|c| {
        for d in &docs {
            tasks::create_task(
                c,
                &d.id,
                INIT,
                &NewTask {
                    title: "A task title about helpers",
                    description: &text_of(d),
                    created_by: "test",
                    ..Default::default()
                },
            )?;
        }
        Ok(())
    })
    .unwrap();
    let probe = text_of(&docs[10]);
    let t = std::time::Instant::now();
    let hits = db
        .with_conn(|c| similar_to_text(c, None, INIT, "A task title about helpers", &probe, &[]))
        .unwrap();
    println!(
        "similar_to_text over 3500 tasks: {:?} ({} hits)",
        t.elapsed(),
        hits.len()
    );
    let t = std::time::Instant::now();
    let _ = db.with_conn(load_rows).unwrap();
    println!("loading rows alone: {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let loaded = db.with_conn(load_docs).unwrap();
    println!("rows and tokenizing: {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let corpus = Corpus::new(loaded);
    println!("corpus statistics and vectors: {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let found = (1..corpus.docs.len())
        .filter(|j| corpus.compare(0, *j).is_some())
        .count();
    println!("one doc against all: {:?} ({found} found)", t.elapsed());
}

/// The score every task would get if the whole list were read and weighed, as it used to be.
fn scored_against_everything(
    c: &Connection,
    initiative_id: &str,
    title: &str,
    description: &str,
    tags: &[String],
) -> Vec<(String, f64)> {
    let mut docs = load_docs(c).unwrap();
    let mut term_counts = HashMap::new();
    tokenize(title, TITLE_TERM_BOOST, &mut term_counts);
    tokenize(description, 1.0, &mut term_counts);
    docs.push(Doc {
        id: String::new(),
        initiative_id: initiative_id.to_string(),
        tags: tags.iter().map(|t| t.to_lowercase()).collect(),
        term_counts,
        fingerprint: String::new(),
    });
    let corpus = Corpus::new(docs);
    let new = corpus.docs.len() - 1;
    let mut scored: Vec<(String, f64)> = (0..new)
        .filter_map(|j| {
            let (score, _) = corpus.compare(new, j)?;
            (score >= DUPLICATE_MIN_SCORE).then(|| (corpus.docs[j].id.clone(), round3(score)))
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.truncate(MAX_SIMILAR);
    scored
}

/// The word index finds what reading every task found, with the same scores, including after
/// edits, removals and restores, which the index follows.
#[test]
fn the_word_index_answers_like_a_full_read() {
    let db = db();
    let texts = [
        (
            "Fix login button",
            "the login button does nothing on Safari",
        ),
        (
            "Login button broken on Safari",
            "tapping login does nothing",
        ),
        ("Water the maize", "rows near the borehole, every morning"),
        (
            "Borehole pump repair",
            "the pump trips when the maize rows are watered",
        ),
        (
            "Rotate the exposed keys",
            "keys on the legacy apps were published",
        ),
        ("Safari export button", "export does nothing on Safari"),
        ("Invoice the client", "monthly invoice for the retainer"),
    ];
    db.with_conn(|c| {
        for (i, (title, description)) in texts.iter().enumerate() {
            tasks::create_task(
                c,
                &format!("tk-{i}"),
                INIT,
                &NewTask {
                    title,
                    description,
                    created_by: "test",
                    ..Default::default()
                },
            )?;
        }
        // Edited, removed and restored rows must be indexed as they read now.
        c.execute(
            "UPDATE tasks SET title = 'Safari login button does nothing' WHERE id = 'tk-6'",
            [],
        )?;
        c.execute(
            "UPDATE tasks SET archived_at = datetime('now') WHERE id = 'tk-1'",
            [],
        )?;
        c.execute(
            "UPDATE tasks SET archived_at = datetime('now') WHERE id = 'tk-2'",
            [],
        )?;
        c.execute("UPDATE tasks SET archived_at = NULL WHERE id = 'tk-2'", [])?;
        Ok(())
    })
    .unwrap();
    for (title, description) in [
        (
            "Login button does nothing",
            "on Safari the login button does nothing",
        ),
        ("Water the maize rows", "near the borehole"),
        ("Invoice the client", "retainer invoice"),
    ] {
        let (found, expected) = db
            .with_conn(|c| {
                Ok((
                    similar_to_text(c, None, INIT, title, description, &[])?,
                    scored_against_everything(c, INIT, title, description, &[]),
                ))
            })
            .unwrap();
        let found: Vec<(String, f64)> = found.into_iter().map(|s| (s.task.id, s.score)).collect();
        assert_eq!(found, expected, "{title}");
        assert!(
            !found.is_empty() || title == "Invoice the client",
            "{title}"
        );
    }
}
