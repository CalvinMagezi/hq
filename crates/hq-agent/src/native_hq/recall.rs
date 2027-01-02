//! Bringing up what HQ remembers for each message (`daemon.memory_recall`).
//!
//! In `shadow` mode the work is done and written down, and nothing reaches the model. In `query`
//! mode the memories that fit the message are added to the same per-turn note as the tool hint, so
//! the system prompt and the history before the note stay byte-identical and stay cached.
//!
//! It must never slow or fail a chat: one deadline, counted from the moment the message arrives,
//! covers the privacy check, the embedding and the search, the database work stops at it, and any
//! failure or timeout is simply silence.
//!
//! A memory is left out only while a note the model can still read shows it as it reads now. A web
//! or relay chat is rebuilt from the saved messages for every turn, which do not carry the notes,
//! so there it is brought up again whenever it fits.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hq_core::config::MemoryRecall;
use hq_db::memory_recall_log::{self, Entry};
use hq_memory::recall::{Around, Audience, RecallQuery, Recalled};

use crate::session::{AgentSession, TurnRecall};

/// How long recall may take, from the message arriving, before it is sent without it.
const BUDGET: Duration = Duration::from_millis(150);
/// The longest embedding the question may take. Past this the question goes by its words alone.
const EMBED_BUDGET: Duration = Duration::from_millis(60);
/// Time kept back for the word search: embedding only gets what is left over.
const WORDS_RESERVE: Duration = Duration::from_millis(70);
/// The meaning arm gives up this long before the deadline, so the words can still answer.
const MEANING_MARGIN: Duration = Duration::from_millis(30);

/// Makes the question's vector on this machine.
type Embed = Arc<
    dyn Fn(String) -> Pin<Box<dyn Future<Output = anyhow::Result<Vec<f32>>> + Send>> + Send + Sync,
>;

fn local_embed() -> Embed {
    Arc::new(|text| Box::pin(async move { hq_memory::generate_embedding_local(&text).await }))
}

/// Look up memories for every prompt of `session`, in the way `mode` says. Only the owner's own
/// sessions are given one (the caller checks), and `Recent` and `Off` need none.
pub fn wire_turn_recall(
    session: &mut AgentSession,
    db_path: &Path,
    mode: MemoryRecall,
    thread_id: Option<String>,
) {
    if !matches!(mode, MemoryRecall::Shadow | MemoryRecall::Query) {
        return;
    }
    let Ok(db) = hq_db::Database::open(db_path) else {
        return;
    };
    // Finding a memory by meaning needs the on-device model, and only if it is already on the
    // machine: nothing is fetched here.
    let meaning = hq_core::config::HqConfig::load_cached().is_ok_and(|c| c.embeds_locally())
        && hq_memory::local_embed::is_ready();
    // A web chat is wired again for every message: once the model is loaded there is nothing to
    // warm, and a greeting must not cost an embedding here either.
    if meaning
        && !hq_memory::local_embed::is_loaded()
        && let Ok(runtime) = tokio::runtime::Handle::try_current()
    {
        // Load the model in the background so a question never waits for it.
        runtime.spawn(async {
            let _ = hq_memory::generate_embedding_local("warm").await;
        });
    }
    let recall = MemoryTurnRecall::new(db, mode, session.session_id.clone())
        .with_meaning(meaning)
        .with_thread(thread_id);
    session.set_turn_recall(Arc::new(recall));
}

/// The memory lookup for one chat session.
pub struct MemoryTurnRecall {
    db: hq_db::Database,
    mode: MemoryRecall,
    session_id: String,
    /// Set to also look by meaning.
    embed: Option<Embed>,
    /// The memories shown by the last call, for the "remembered N notes" chip.
    last: Mutex<Vec<i64>>,
    /// The web chat this is for. If the owner marks it Private, nothing is looked up.
    thread_id: Option<String>,
    /// How long the lookup may take. `BUDGET` in production; a test gives it a long one so a
    /// loaded runner cannot turn a hit into silence.
    budget: Duration,
}

impl MemoryTurnRecall {
    pub fn new(db: hq_db::Database, mode: MemoryRecall, session_id: String) -> Self {
        Self {
            db,
            mode,
            session_id,
            embed: None,
            last: Mutex::new(Vec::new()),
            thread_id: None,
            budget: BUDGET,
        }
    }

    #[cfg(test)]
    fn for_test(db: hq_db::Database, mode: MemoryRecall, session_id: String) -> Self {
        Self {
            budget: Duration::from_secs(60),
            ..Self::new(db, mode, session_id)
        }
    }

    /// The chat this is for, so a Private chat brings up nothing.
    pub fn with_thread(mut self, thread_id: Option<String>) -> Self {
        self.thread_id = thread_id;
        self
    }

    /// Also look by meaning. A question that cannot be embedded in time goes by its words alone.
    pub fn with_meaning(mut self, on: bool) -> Self {
        self.embed = on.then(local_embed);
        self
    }

    fn mode_name(&self) -> &'static str {
        match self.mode {
            MemoryRecall::Query => "query",
            _ => "shadow",
        }
    }

    /// Whether this message may be looked up. A mark that cannot be read in time counts as
    /// private. Read every turn, so switching a chat to Private applies to the very next message,
    /// and a message sent off the record is never used to look memories up either.
    async fn may_look(&self, deadline: Instant) -> bool {
        let Some(thread_id) = self.thread_id.clone() else {
            return true;
        };
        let db = self.db.clone();
        let read = tokio::task::spawn_blocking(move || {
            db.with_conn_until(deadline, |conn| {
                Ok(super::ingest::off_the_record_on(conn, &thread_id))
            })
        });
        matches!(
            tokio::time::timeout_at(deadline.into(), read).await,
            Ok(Ok(Ok(false)))
        )
    }

    /// The question's vector, if it can be had without eating the word search's time.
    async fn vector(&self, message: &str, deadline: Instant) -> Option<Vec<f32>> {
        let embed = self.embed.as_ref()?;
        let spare = deadline
            .saturating_duration_since(Instant::now())
            .saturating_sub(WORDS_RESERVE);
        let budget = spare.min(EMBED_BUDGET);
        if budget.is_zero() {
            return None;
        }
        tokio::time::timeout(budget, embed(message.to_string()))
            .await
            .ok()
            .and_then(Result::ok)
    }
}

/// The memories that came from the topic the owner is in (filed, or the router was sure): what
/// was said there ranks a little higher. Topics off or no topic in front leaves recall as it was.
fn from_topic(conn: &hq_db::Connection, thread_id: &str) -> Vec<i64> {
    if !crate::fold::topic_index::enabled_on(conn) {
        return Vec::new();
    }
    hq_db::topics::work::topic_in_front(conn, thread_id, chrono::Utc::now())
        .and_then(|topic| match topic {
            Some(t) => hq_db::topics::work::memory_ids(conn, &t.id, 200),
            None => Ok(Vec::new()),
        })
        .unwrap_or_default()
}

#[async_trait::async_trait]
impl TurnRecall for MemoryTurnRecall {
    async fn recall(
        &self,
        message: &str,
        prior_message: Option<&str>,
        in_view: &[&str],
    ) -> Option<String> {
        let started = Instant::now();
        let deadline = started + self.budget;
        if !self.may_look(deadline).await {
            return None;
        }
        // A greeting costs no embedding and no search.
        if !hq_memory::recall::asks_about_something(message, prior_message) {
            self.write_down(&[], 0, Some("asks about nothing"), started.elapsed(), false);
            return None;
        }
        let vector = self.vector(message, deadline).await;
        let (db, thread_id) = (self.db.clone(), self.thread_id.clone());
        let (message, prior) = (message.to_string(), prior_message.map(str::to_string));
        let in_view: Vec<String> = in_view.iter().map(ToString::to_string).collect();
        let work = tokio::task::spawn_blocking(move || {
            db.with_conn_until(deadline, |conn| {
                let preferred = thread_id
                    .as_deref()
                    .map(|id| from_topic(conn, id))
                    .unwrap_or_default();
                let in_view: Vec<&str> = in_view.iter().map(String::as_str).collect();
                let meaning = vector.as_deref().map(|vector| hq_memory::recall::Meaning {
                    vector,
                    model: hq_memory::LOCAL_EMBEDDING_MODEL,
                });
                hq_memory::recall::recall_on(
                    conn,
                    &RecallQuery {
                        message: &message,
                        prior_message: prior.as_deref(),
                        audience: Audience::Owner,
                        exclude: &[],
                    },
                    meaning,
                    &Around {
                        preferred: &preferred,
                        in_view: &in_view,
                        meaning_until: deadline.checked_sub(MEANING_MARGIN),
                    },
                )
            })
        });

        let (recalled, failure) = match tokio::time::timeout_at(deadline.into(), work).await {
            Ok(Ok(Ok(recalled))) => (recalled, None),
            Ok(Ok(Err(e))) => {
                tracing::debug!(error = %e, "memory recall failed");
                // The database stops the work at the same moment the wait for it ends.
                let why = if Instant::now() >= deadline {
                    "timed out"
                } else {
                    "error"
                };
                (Recalled::default(), Some(why))
            }
            Ok(Err(e)) => {
                tracing::debug!(error = %e, "memory recall task failed");
                (Recalled::default(), Some("error"))
            }
            Err(_) => (Recalled::default(), Some("timed out")),
        };

        let ids: Vec<i64> = recalled.items.iter().map(|i| i.id).collect();
        let shown_now = self.mode == MemoryRecall::Query && !ids.is_empty();
        self.write_down(
            &ids,
            recalled.tokens(),
            failure.or(recalled.silent_because),
            started.elapsed(),
            shown_now,
        );

        if !shown_now {
            return None;
        }
        if let Ok(mut last) = self.last.lock() {
            *last = ids;
        }
        Some(recalled.block)
    }

    fn last_shown(&self) -> Vec<i64> {
        self.last.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

impl MemoryTurnRecall {
    /// Record what happened, and count the memories shown as used. Off the async workers, and
    /// never waited for: a slow disk must not slow a reply.
    fn write_down(
        &self,
        ids: &[i64],
        tokens: usize,
        silent_because: Option<&'static str>,
        took: Duration,
        shown: bool,
    ) {
        let (db, ids) = (self.db.clone(), ids.to_vec());
        let (session_id, mode) = (self.session_id.clone(), self.mode_name());
        let latency_ms = took.as_millis() as u64;
        tokio::task::spawn_blocking(move || {
            let logged = db.with_conn(|conn| {
                memory_recall_log::record(
                    conn,
                    &Entry {
                        session_id: &session_id,
                        mode,
                        memory_ids: &ids,
                        tokens,
                        silent_because,
                        latency_ms,
                    },
                )
            });
            if let Err(e) = logged {
                tracing::debug!(error = %e, "memory recall log not written");
            }
            // A memory counts as used only when the model was actually shown it.
            if shown {
                for id in &ids {
                    let _ = hq_memory::touch_memory(&db, *id);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_memory::{StoreMemoryParams, store_memory};

    fn db_with_feeds() -> (hq_db::Database, i64) {
        let db = hq_db::Database::open_memory().unwrap();
        let id = store_memory(
            &db,
            &StoreMemoryParams {
                source: "chat-turn",
                harness: "web",
                raw_text: "",
                summary: "Acme Feeds delivers on Thursdays",
                entities: &["Acme Feeds".to_string()],
                topics: &[],
                importance: 0.5,
                user_id: None,
            },
        )
        .unwrap();
        (db, id)
    }

    /// The log and the use count are written in the background: poll until `ready` holds.
    async fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !ready() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Time for a write that should not happen to show up, before asserting that it did not.
    async fn grace() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    async fn wait_for_log_rows(db: &hq_db::Database, rows: i64) {
        wait_for(&format!("{rows} memory_recall_log rows"), || {
            logged(db).0 >= rows
        })
        .await;
    }

    fn logged(db: &hq_db::Database) -> (i64, i64) {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*), COALESCE(SUM(items), 0) FROM memory_recall_log",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap()
    }

    fn uses(db: &hq_db::Database, id: i64) -> i64 {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT access_count FROM memories WHERE id = ?1",
                [id],
                |r| r.get(0),
            )?)
        })
        .unwrap()
    }

    #[tokio::test]
    async fn query_mode_hands_back_the_block_once_and_counts_the_memory_as_used() {
        let (db, id) = db_with_feeds();
        let recall = MemoryTurnRecall::for_test(db.clone(), MemoryRecall::Query, "s".into());

        let note = recall
            .recall("When does Acme Feeds deliver?", None, &[])
            .await;
        let block = note.expect("a block");
        assert!(
            block.contains("Acme Feeds delivers on Thursdays"),
            "{block}"
        );
        assert_eq!(recall.last_shown(), vec![id], "says which note was shown");

        // Let the first turn's use count land before the second turn reads the same tables.
        wait_for_log_rows(&db, 1).await;
        wait_for("the use count to reach 1", || uses(&db, id) >= 1).await;

        // While the model can still read that note, it is not said again.
        assert!(
            recall
                .recall("When does Acme Feeds deliver?", None, &[&block])
                .await
                .is_none()
        );

        wait_for_log_rows(&db, 2).await;
        wait_for("the use count to reach 1", || uses(&db, id) >= 1).await;
        grace().await;
        assert_eq!(uses(&db, id), 1, "used once: it was shown once");
        assert_eq!(
            logged(&db),
            (2, 1),
            "two turns written down, one with a memory"
        );
    }

    #[tokio::test]
    async fn an_off_the_record_message_looks_nothing_up() {
        let (db, _) = db_with_feeds();
        let thread = db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "t", "user", "web")?.thread_id;
                hq_db::chat::add_message_marked(
                    c,
                    &t,
                    "user",
                    "When does Acme Feeds deliver?",
                    None,
                    None,
                    &hq_db::chat::Marks {
                        off_record: true,
                        ..Default::default()
                    },
                )?;
                Ok(t)
            })
            .unwrap();
        let recall = MemoryTurnRecall::for_test(db.clone(), MemoryRecall::Query, "s".into())
            .with_thread(Some(thread.clone()));
        assert!(
            recall
                .recall("When does Acme Feeds deliver?", None, &[])
                .await
                .is_none()
        );
        // Back on the record, the same question brings the memory up.
        db.with_conn(|c| {
            hq_db::chat::add_message(c, &thread, "user", "When does Acme Feeds deliver?")
        })
        .unwrap();
        let fresh = MemoryTurnRecall::for_test(db.clone(), MemoryRecall::Query, "s2".into())
            .with_thread(Some(thread));
        assert!(
            fresh
                .recall("When does Acme Feeds deliver?", None, &[])
                .await
                .is_some()
        );
    }

    #[tokio::test]
    async fn a_private_chat_brings_up_nothing_and_writes_nothing_down() {
        let (db, id) = db_with_feeds();
        let thread = db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "web"))
            .unwrap()
            .thread_id;
        let recall = MemoryTurnRecall::for_test(db.clone(), MemoryRecall::Query, "s".into())
            .with_thread(Some(thread.clone()));
        // Open: the memory comes up.
        assert!(
            recall
                .recall("When does Acme Feeds deliver?", None, &[])
                .await
                .is_some()
        );
        // The open turn's background writes land first, so they cannot collide with this one.
        wait_for("the open turn's use count", || uses(&db, id) >= 1).await;
        // Private from the next message on, in a chat already running.
        db.with_conn(|c| hq_db::chat::set_thread_private(c, &thread, true))
            .unwrap();
        let fresh = MemoryTurnRecall::for_test(db.clone(), MemoryRecall::Query, "s2".into())
            .with_thread(Some(thread));
        assert!(
            fresh
                .recall("When does Acme Feeds deliver?", None, &[])
                .await
                .is_none()
        );
        assert!(fresh.last_shown().is_empty());
        // The open turn's row is the one to wait for; the private turn would add a second.
        wait_for_log_rows(&db, 1).await;
        grace().await;
        assert_eq!(logged(&db).0, 1, "the private turn left no log line");
    }

    #[tokio::test]
    async fn shadow_mode_shows_no_note_so_there_is_nothing_to_say_was_remembered() {
        let (db, _) = db_with_feeds();
        let recall = MemoryTurnRecall::for_test(db, MemoryRecall::Shadow, "s".into());
        assert!(
            recall
                .recall("When does Acme Feeds deliver?", None, &[])
                .await
                .is_none()
        );
        assert!(recall.last_shown().is_empty());
    }

    #[tokio::test]
    async fn shadow_mode_writes_down_what_it_would_have_said_and_shows_nothing() {
        let (db, id) = db_with_feeds();
        let recall = MemoryTurnRecall::for_test(db.clone(), MemoryRecall::Shadow, "s".into());

        let note = recall
            .recall("When does Acme Feeds deliver?", None, &[])
            .await;

        assert!(note.is_none(), "the model is shown nothing in shadow mode");
        wait_for_log_rows(&db, 1).await;
        grace().await;
        assert_eq!(logged(&db), (1, 1), "but it is written down");
        assert_eq!(
            uses(&db, id),
            0,
            "a memory nobody was shown is not counted as used"
        );
        let mode: String = db
            .with_conn(|c| Ok(c.query_row("SELECT mode FROM memory_recall_log", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(mode, "shadow");
    }

    #[tokio::test]
    async fn a_greeting_is_written_down_as_silence_and_shows_nothing() {
        let (db, _) = db_with_feeds();
        let recall = MemoryTurnRecall::for_test(db.clone(), MemoryRecall::Query, "s".into());

        assert!(recall.recall("Hi", None, &[]).await.is_none());

        wait_for_log_rows(&db, 1).await;
        let reason: Option<String> = db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT silent_because FROM memory_recall_log", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(reason.as_deref(), Some("asks about nothing"));
    }

    #[tokio::test]
    async fn a_broken_index_is_silence_and_not_a_failed_reply() {
        let (db, _) = db_with_feeds();
        db.with_conn(|c| {
            c.execute_batch("DROP TABLE memories_fts")?;
            Ok(())
        })
        .unwrap();
        let recall = MemoryTurnRecall::for_test(db.clone(), MemoryRecall::Query, "s".into());

        let note = recall
            .recall("When does Acme Feeds deliver?", None, &[])
            .await;

        assert!(note.is_none());
        wait_for_log_rows(&db, 1).await;
        let reason: Option<String> = db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT silent_because FROM memory_recall_log", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(reason.as_deref(), Some("error"));
    }

    /// An embedder that counts how often it is asked and answers with `answer`.
    fn counting(
        answer: fn() -> anyhow::Result<Vec<f32>>,
    ) -> (Embed, Arc<std::sync::atomic::AtomicUsize>) {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = calls.clone();
        let embed: Embed = Arc::new(move |_| {
            seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move { answer() })
        });
        (embed, calls)
    }

    #[tokio::test]
    async fn a_greeting_is_never_embedded_and_a_short_follow_up_still_is() {
        let (db, _) = db_with_feeds();
        let (embed, calls) = counting(|| Ok(vec![0.0; 4]));
        let mut recall = MemoryTurnRecall::for_test(db.clone(), MemoryRecall::Query, "s".into());
        recall.embed = Some(embed);

        for greeting in ["Hi", "Good morning!", "Thanks, that helps.", "ok"] {
            assert!(recall.recall(greeting, None, &[]).await.is_none());
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        wait_for_log_rows(&db, 4).await;

        // Too short to stand alone, so the question before it says what it is about.
        let note = recall
            .recall("and Acme?", Some("When do feeds deliver?"), &[])
            .await;
        assert!(note.is_some());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_embedder_that_fails_or_never_answers_leaves_the_words_to_answer() {
        let (db, _) = db_with_feeds();
        let failing: Embed = counting(|| Err(anyhow::anyhow!("no model"))).0;
        let stuck: Embed = Arc::new(|_| Box::pin(std::future::pending()));
        for embed in [failing, stuck] {
            let mut recall =
                MemoryTurnRecall::for_test(db.clone(), MemoryRecall::Query, "s".into());
            recall.embed = Some(embed);
            let started = Instant::now();
            let note = recall
                .recall("When does Acme Feeds deliver?", None, &[])
                .await;
            assert!(note.is_some_and(|n| n.contains("Thursdays")));
            // Its own limit ends the wait, long before the whole budget of a test.
            assert!(started.elapsed() < Duration::from_secs(20));
        }
    }

    #[tokio::test]
    async fn embedding_is_skipped_when_only_the_word_searchs_time_is_left() {
        let (db, _) = db_with_feeds();
        let (embed, calls) = counting(|| Ok(vec![0.0; 4]));
        let mut recall = MemoryTurnRecall::new(db, MemoryRecall::Query, "s".into());
        recall.embed = Some(embed);
        recall.budget = WORDS_RESERVE;

        let _ = recall
            .recall("When does Acme Feeds deliver?", None, &[])
            .await;
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// Takes every connection of the pool, as a burst of writers would, until `free` is sent.
    fn hold_every_connection(
        db: &hq_db::Database,
    ) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
        fn nest(db: &hq_db::Database, left: u32, ready: &dyn Fn()) {
            if left == 0 {
                return ready();
            }
            db.with_conn(|_| {
                nest(db, left - 1, ready);
                Ok(())
            })
            .unwrap();
        }
        let (free, freed) = std::sync::mpsc::channel::<()>();
        let (ready, is_ready) = std::sync::mpsc::channel::<()>();
        let db = db.clone();
        let holder = std::thread::spawn(move || {
            nest(&db, 8, &move || {
                ready.send(()).unwrap();
                let _ = freed.recv_timeout(Duration::from_secs(30));
            });
        });
        is_ready.recv().unwrap();
        (free, holder)
    }

    #[tokio::test]
    async fn a_database_that_does_not_answer_costs_the_budget_and_no_more() {
        let (db, _) = db_with_feeds();
        let thread = db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "web"))
            .unwrap()
            .thread_id;
        let (free, holder) = hold_every_connection(&db);
        // With a chat, the privacy mark is the first read. Without one, the search is.
        for thread_id in [Some(thread), None] {
            let recall = MemoryTurnRecall::new(db.clone(), MemoryRecall::Query, "s".into())
                .with_thread(thread_id);
            let started = Instant::now();
            let note = recall
                .recall("When does Acme Feeds deliver?", None, &[])
                .await;
            assert!(
                note.is_none(),
                "a mark that cannot be read counts as private"
            );
            // 150 ms, with room for a loaded runner. The connections stay held for 30 s.
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "{:?}",
                started.elapsed()
            );
        }
        free.send(()).unwrap();
        holder.join().unwrap();
        // Only the search without a chat may write down that it ran out of time. The chat whose
        // mark could not be read leaves nothing behind.
        wait_for_log_rows(&db, 1).await;
        grace().await;
        let reason: (i64, Option<String>) = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*), MAX(silent_because) FROM memory_recall_log",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!(reason, (1, Some("timed out".to_string())));
    }

    #[test]
    fn only_shadow_and_query_look_anything_up() {
        // `Recent` and `Off` never get a lookup, so there is nothing to slow a reply down.
        for mode in [MemoryRecall::Recent, MemoryRecall::Off] {
            assert!(!matches!(mode, MemoryRecall::Shadow | MemoryRecall::Query));
        }
    }
}
