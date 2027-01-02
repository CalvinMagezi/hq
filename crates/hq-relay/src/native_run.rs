//! Scaffolding shared by every relay native turn (Telegram, Discord and watch
//! firings): config, session settings, the registry row and the run hooks.

use std::collections::HashMap;
use std::fmt::Display;
use std::hash::Hash;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use hq_agent::native_hq::{
    DetachedTurnOutcome, DetachedTurnSink, NativeHqHooks, NativeHqResult, SteerInbox,
};
use hq_core::config::HqConfig;
use hq_core::identity::RequestIdentity;
use hq_core::types::{ChatMessage, ImageAttachment, MessageRole, PermissionPreset};
use hq_db::Database;
use tokio::sync::Mutex as TokioMutex;

use crate::relay_common::{ChannelState, ChatSender, close_turn_row, finish_detached};

const DEFAULT_PROGRESS_SECS: u64 = 300;

/// A chat key a bridge indexes its `ChannelState` map by (Telegram `i64`, Discord `u64`).
pub(crate) trait ChatKey:
    Copy + Eq + Hash + FromStr + Display + Send + Sync + 'static
{
}
impl<T: Copy + Eq + Hash + FromStr + Display + Send + Sync + 'static> ChatKey for T {}

pub(crate) type Threads<K> = Arc<TokioMutex<HashMap<K, ChannelState>>>;

/// The live config, or the defaults with a warning when it can't be read.
pub(crate) fn load_config(site: &str) -> HqConfig {
    HqConfig::load_cached().unwrap_or_else(|e| {
        tracing::warn!(%e, site, "failed to load config, using defaults");
        HqConfig::default()
    })
}

/// Session settings for a relay turn, and the repo root it runs in. Someone chatting has no
/// per-turn cap; an unattended turn does.
pub(crate) fn relay_session(
    config: &HqConfig,
    live_user: bool,
) -> (hq_agent::session::SessionConfig, PathBuf) {
    let session = hq_agent::session::SessionConfig {
        model: hq_core::config::resolve_session_model(config),
        tool_origin: if live_user {
            hq_db::tool_usage::ORIGIN_NATIVE_CHAT
        } else {
            hq_db::tool_usage::ORIGIN_DRIVER_WAKE
        },
        max_budget_usd: (!live_user)
            .then_some(config.budget.session_cap_usd)
            .flatten(),
        max_total_tokens: (!live_user)
            .then(|| config.budget.runaway_token_guard())
            .flatten(),
        is_live_user_turn: live_user,
        context_meter: config.agent.context_meter,
        ..hq_agent::session::SessionConfig::default()
    };
    let repo_root = config
        .vault_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| config.vault_path.clone());
    (session, repo_root)
}

/// What a turn reads from its chat under one lock: the stored system prompt,
/// prior history, this turn's images and the pinned permission preset.
pub(crate) struct TurnInputs {
    pub system_prompt: Option<String>,
    pub history: Vec<ChatMessage>,
    pub images: Vec<ImageAttachment>,
    pub permission_preset: Option<PermissionPreset>,
}

pub(crate) async fn turn_inputs<K: ChatKey>(threads: &Threads<K>, key: K) -> TurnInputs {
    let t = threads.lock().await;
    let state = t.get(&key);
    let messages = state.map(|s| s.messages.as_slice()).unwrap_or_default();
    let system_prompt = messages
        .first()
        .filter(|m| m.role == MessageRole::System)
        .map(|m| m.content.clone());
    let history = messages
        .iter()
        .filter(|m| m.role != MessageRole::System)
        .cloned()
        .collect();
    // The last history entry is this turn's own message; the images ride on
    // the triggering prompt instead of a history copy (FR-017).
    let (history, images) = crate::relay_common::split_current_turn_images(history);
    TurnInputs {
        system_prompt,
        history,
        images,
        permission_preset: state.and_then(|s| s.pinned_permission_preset),
    }
}

/// A turn's `background_turns` row. Registered before the session is built so
/// child completions can attach to it and a detached turn survives restarts.
/// Best-effort: the turn runs untracked when vault.db is unavailable.
pub(crate) struct TurnRow {
    pub db: Option<Arc<Database>>,
    pub id: String,
    tracked: Option<String>,
    /// The chat this turn answers, which owner approvals are kept under.
    chat: String,
    /// The owner's own chat, which is the one main thread: its approvals and allows are kept under
    /// the main thread, the same as a web or phone turn, so a folder or kind of command allowed
    /// from one surface holds on the others.
    main: bool,
}

impl TurnRow {
    pub fn register(
        config: &HqConfig,
        platform: &str,
        chat_id: &str,
        identity: Option<&str>,
        prompt: &str,
    ) -> Self {
        let id = uuid::Uuid::new_v4().to_string();
        let db = Database::open(&config.db_path()).ok().map(Arc::new);
        let tracked = crate::relay_common::register_turn(
            db.as_deref(),
            &id,
            platform,
            chat_id,
            identity,
            prompt,
        );
        Self {
            db,
            id,
            tracked,
            chat: format!("{platform}:{chat_id}"),
            main: false,
        }
    }

    /// Marks this turn as the owner's own chat (the main thread).
    pub fn in_main_chat(mut self, main: bool) -> Self {
        self.main = main;
        self
    }

    /// What this turn's approvals and allows are kept under: the main thread's scope for the owner's
    /// chat, this platform chat's own for anyone else's.
    fn approval_scope(&self, db: &Database) -> String {
        self.main
            .then(|| db.with_conn(hq_db::chat::main_thread).ok())
            .flatten()
            .map_or_else(
                || format!("relay:{}", self.chat),
                |t| format!("web:{}", t.thread_id),
            )
    }

    /// Hooks every relay turn sets: ack timeout, identity, registry id and progress.
    pub fn hooks(
        &self,
        config: &HqConfig,
        identity: RequestIdentity,
        send: ChatSender,
        max_chars: usize,
    ) -> NativeHqHooks {
        let progress = crate::relay_common::progress_sink(self.db.clone(), max_chars, send);
        NativeHqHooks {
            timeout: Some(Duration::from_secs(config.relay.turn_ack_timeout_secs)),
            identity: Some(identity),
            turn_id: self.tracked.clone(),
            on_progress: Some(progress),
            progress_interval_secs: Some(
                config
                    .relay
                    .background_progress_secs
                    .unwrap_or(DEFAULT_PROGRESS_SECS),
            ),
            owner_approval: self.owner_approval(config),
            ..Default::default()
        }
    }

    /// A chat turn asks the owner before calls that need them, through the inbox in vault.db.
    fn owner_approval(
        &self,
        config: &HqConfig,
    ) -> Option<Arc<hq_agent::governance::OwnerApproval>> {
        if !config.governance.asks_owner() {
            return None;
        }
        let Some(db) = self.db.clone() else {
            tracing::error!("vault.db unavailable: calls that need the owner are refused");
            return hq_agent::governance::OwnerApproval::unreachable("relay:no-database")
                .inspect_err(|e| tracing::error!(%e, "no store for approvals either"))
                .ok();
        };
        let scope = self.approval_scope(&db);
        Some(hq_agent::governance::OwnerApproval::new(db, scope))
    }

    /// Attach each finished sub-agent to this row and post its outcome.
    /// `run_native_hq` records the thread entry itself.
    pub fn child_sink(
        &self,
        send: ChatSender,
        max_chars: usize,
    ) -> hq_agent::agents::CompletionSink {
        let (db, turn_id) = (self.db.clone(), self.id.clone());
        Arc::new(move |event: hq_agent::agents::ChildCompletionEvent| {
            if let Some(db) = &db
                && let Err(e) = db.with_conn(|c| {
                    hq_db::background_turns::attach_child_session(c, &turn_id, &event.task_id)
                })
            {
                tracing::warn!(%e, "attach_child_session failed");
            }
            let status = if event.success { "finished" } else { "failed" };
            let verdict = match event.accept_status.as_deref() {
                Some(a @ ("partial" | "blocked")) => format!(", {a}: not a finished deliverable"),
                _ => String::new(),
            };
            let run = event
                .run_id
                .as_deref()
                .map_or(String::new(), |r| format!(" run `{r}`"));
            let text = format!(
                "Sub-agent `{}` ({}) {status}{verdict}{run}:\n{}",
                event.task_id, event.role, event.summary
            );
            send(hq_core::text::truncate_chars_ellipsis(&text, max_chars));
        })
    }

    /// Close the row for a run that did not detach; detached rows are closed
    /// by their sink, or every quick turn would look stranded to the reconciler.
    pub fn close(&self, run: &anyhow::Result<NativeHqResult>) {
        match run {
            Ok(r) if r.detached => {}
            Ok(r) => close_turn_row(self.db.as_deref(), &self.id, &r.text, r.success),
            Err(e) => {
                tracing::warn!(%e, "relay turn: failed to build session");
                close_turn_row(self.db.as_deref(), &self.id, "session build error", false);
            }
        }
    }
}

/// The fold settings for a relay chat. A relay keeps its own recent history (between
/// `KEPT_HISTORY` and `MAX_HISTORY` messages, see `ChannelState::stage_turn`), so its mirrored
/// thread folds down to half of `KEPT_HISTORY`: everything older than the channel's own window
/// is then always in a block, and nothing falls between the two.
pub(crate) fn relay_fold_config(config: &HqConfig) -> hq_core::config::ContextFoldConfig {
    hq_core::config::ContextFoldConfig {
        tail_messages: crate::relay_common::KEPT_HISTORY / 2,
        ..config.context_fold.clone()
    }
}

/// What a relay turn reads before its own message: for the owner's own chat, the main thread's
/// blocks and recent messages (what they said on the web too) and the taint they carry; for any
/// other chat, its mirrored thread's blocks in front of the channel's own history. The main chat's
/// kept messages only name a file, but a channel's own history still shows what it said, so that one
/// carries the mark on.
pub(crate) fn turn_history(
    db: Option<&Database>,
    config: &HqConfig,
    mirror: &Mirror,
    channel_history: Vec<ChatMessage>,
) -> (Vec<ChatMessage>, Option<String>) {
    let shown = crate::relay_common::shows_a_file(&channel_history)
        .then(|| crate::relay_common::UNTRUSTED_FILE_SOURCE.to_string());
    if mirror.place.main {
        let Some(db) = db else {
            // No database: nothing to read the main chat from. Its own window is all there is.
            return (channel_history, shown);
        };
        let asked = mirror.thread_sync.last_user_message(&mirror.place);
        let main = crate::main_chat::history(db, config, asked.as_deref());
        return (main.messages, main.taint);
    }
    let history = fold_blocks(db, config, &mirror.place)
        .into_iter()
        .chain(channel_history)
        .collect();
    (history, shown)
}

/// The chat [`turn_history`] was read from, under which a summary of it is kept for the next
/// message: the main thread for the owner, so the web's summary serves a relay and the other way
/// round; for any other chat, its own.
pub(crate) fn history_chat(db: Option<&Database>, mirror: &Mirror) -> Option<String> {
    if !mirror.place.main {
        return Some(format!(
            "{}:{}",
            mirror.place.platform, mirror.place.external_id
        ));
    }
    db?.with_conn(hq_db::chat::main_thread)
        .ok()
        .map(|t| t.thread_id)
}

/// The topic card for the owner's own message on a relay, as the web and the phone build it
/// (`topics.route: card`): a few lines naming the topic the router was sure of, for the turn
/// note in place of the plain topic list. Only the owner's chat (the main thread) has one, and a
/// turn that cannot be routed gets none and keeps the list.
pub(crate) async fn topic_card(
    db: Option<&Database>,
    config: &HqConfig,
    mirror: &Mirror,
) -> Option<String> {
    if !mirror.place.main {
        return None;
    }
    let db = db?;
    let asked = mirror.thread_sync.last_user_message(&mirror.place)?;
    let main = db.with_conn(hq_db::chat::main_thread).ok()?;
    hq_agent::fold::topic_card::for_turn(
        db,
        config.topics.route,
        &config.context_fold,
        &main.thread_id,
        &asked,
    )
    .await
    .map(|card| card.text)
}

/// The fold blocks of a relay chat's mirrored thread, to go in front of the channel's own
/// history. Empty when folding is off, the chat was never mirrored or the database is missing.
pub(crate) fn fold_blocks(
    db: Option<&Database>,
    config: &HqConfig,
    place: &crate::thread_sync::ChatPlace,
) -> Vec<ChatMessage> {
    if !config.context_fold.enabled {
        return Vec::new();
    }
    let Some(db) = db else { return Vec::new() };
    let blocks = db.with_conn(|conn| {
        let Some(thread) = place.existing_thread(conn)? else {
            return Ok(Vec::new());
        };
        hq_db::thread_folds::active(conn, &thread)
    });
    match blocks {
        Ok(blocks) => hq_agent::fold::block_messages(&blocks),
        Err(e) => {
            tracing::debug!(
                platform = place.platform,
                external_id = %place.external_id,
                "no fold blocks for relay chat: {e:#}"
            );
            Vec::new()
        }
    }
}

/// After a relay reply: fold the mirrored thread's older messages in the background. The main
/// thread folds with the web chat's settings, since the web reads it too.
pub(crate) fn fold_after_turn(
    db: Option<&Arc<Database>>,
    config: &HqConfig,
    place: &crate::thread_sync::ChatPlace,
) {
    let cfg = if place.main {
        config.context_fold.clone()
    } else {
        relay_fold_config(config)
    };
    let Some(db) = db.filter(|_| cfg.enabled) else {
        return;
    };
    let thread = db.with_conn(|conn| place.existing_thread(conn));
    if let Ok(Some(thread)) = thread {
        hq_agent::fold::spawn_fold((**db).clone(), thread, cfg);
    }
}

/// Where a chat turn's messages are kept: the main thread for the owner's own chat, a platform
/// thread for anyone else's.
#[derive(Clone)]
pub(crate) struct Mirror {
    pub place: crate::thread_sync::ChatPlace,
    pub thread_sync: crate::thread_sync::ThreadSync,
    /// What tainted this turn and what it read itself, stamped on its reply in the main thread.
    pub taint: crate::main_chat::TurnTaint,
}

impl Mirror {
    pub(crate) fn new(
        place: crate::thread_sync::ChatPlace,
        thread_sync: crate::thread_sync::ThreadSync,
    ) -> Self {
        Self {
            place,
            thread_sync,
            taint: Arc::default(),
        }
    }

    /// Records the turn's reply, stamped with its taint in the main thread.
    pub(crate) fn record_reply(&self, text: &str) {
        crate::main_chat::record_reply(&self.thread_sync, &self.place, &self.taint, text);
    }

    /// The turn's taint sink, for a turn whose reply lands in the main thread.
    pub(crate) fn taint_sink(&self) -> Option<hq_agent::governance::TaintSink> {
        self.place
            .main
            .then(|| crate::main_chat::taint_sink(&self.taint))
    }

    /// The sink for what the turn reads itself, for the same turns as [`Self::taint_sink`].
    pub(crate) fn read_sink(&self) -> Option<hq_agent::governance::TaintSink> {
        self.place
            .main
            .then(|| crate::main_chat::read_sink(&self.taint))
    }
}

/// Where a detached turn's result goes: the chat's text sender and, when `relay.deliver_files` is
/// on for this turn, its files.
pub(crate) struct Outlet {
    pub text: ChatSender,
    pub files: Option<crate::turn_files::FileDelivery>,
}

/// Deliver a detached turn's result, then make it the turn's answer where the
/// "Parked" ack was recorded: the web UI mirror and the replayed chat history.
pub(crate) fn detached_sink<K: ChatKey>(
    threads: &Threads<K>,
    key: K,
    state_file: String,
    row: &TurnRow,
    out: Outlet,
    mirror: Mirror,
    vault_path: PathBuf,
) -> DetachedTurnSink {
    let (threads, db) = (threads.clone(), row.db.clone());
    let state_file = Arc::new(state_file);
    Arc::new(move |outcome: DetachedTurnOutcome| {
        finish_detached(db.as_deref(), &out.text, &outcome, out.files.as_ref());
        mirror.record_reply(&outcome.text);
        let (threads, vault_path, state_file) =
            (threads.clone(), vault_path.clone(), state_file.clone());
        tokio::spawn(async move {
            if let Some(state) = threads.lock().await.get_mut(&key) {
                state.replace_parked_reply(&outcome.turn_id, &outcome.text);
                state.save(&vault_path, &state_file);
            }
        });
    })
}

/// Store the session's cancel flag so `/cancel` can reach it. Spawned because
/// the runner's hook is sync while the store is async.
pub(crate) fn cancel_hook<K: ChatKey>(
    threads: &Threads<K>,
    key: K,
) -> Box<dyn FnOnce(Arc<AtomicBool>) + Send> {
    let threads = threads.clone();
    Box::new(move |flag| {
        tokio::spawn(async move {
            if let Some(state) = threads.lock().await.get_mut(&key) {
                state.active_cancel = Some(flag);
            }
        });
    })
}

/// Store the session's steer inbox, so a message that arrives mid-turn
/// redirects it instead of starting a second turn.
pub(crate) fn steer_hook<K: ChatKey>(
    threads: &Threads<K>,
    key: K,
) -> Box<dyn FnOnce(SteerInbox) + Send> {
    let threads = threads.clone();
    Box::new(move |inbox| {
        tokio::spawn(async move {
            if let Some(state) = threads.lock().await.get_mut(&key) {
                state.pending_steer = Some(inbox);
            }
        });
    })
}

/// Forget the cancel handle once the session is done.
pub(crate) async fn clear_cancel<K: ChatKey>(threads: &Threads<K>, key: K) {
    if let Some(state) = threads.lock().await.get_mut(&key) {
        state.active_cancel = None;
    }
}

/// Aborts a ticker task even when the run panics.
pub(crate) struct AbortOnDrop(pub tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod fold_tests {
    use super::*;

    #[test]
    fn a_relay_chat_gets_its_mirrored_threads_blocks_and_folds_inside_its_own_window() {
        let config = HqConfig::default();
        let cfg = relay_fold_config(&config);
        // Folded down to half of what the channel keeps, so its window always overlaps a block.
        assert!(cfg.target_messages() * 2 <= crate::relay_common::KEPT_HISTORY);

        let db = Database::open_memory().unwrap();
        let place = |platform: &'static str| crate::thread_sync::ChatPlace {
            platform,
            external_id: "42".into(),
            title: "chat".into(),
            main: false,
        };
        assert!(fold_blocks(Some(&db), &config, &place("telegram")).is_empty());
        db.with_conn(|c| {
            let t = hq_db::chat::find_or_create_platform_thread(c, "telegram", "42", "chat")?;
            let a = hq_db::chat::add_message(c, &t.thread_id, "user", "first")?;
            let b = hq_db::chat::add_message(c, &t.thread_id, "assistant", "second")?;
            hq_db::thread_folds::insert(
                c,
                &hq_db::thread_folds::NewFold {
                    thread_id: &t.thread_id,
                    tier: 1,
                    first_msg_id: &a.message_id,
                    last_msg_id: &b.message_id,
                    message_count: 2,
                    summary: "Goal as of this block: the rent",
                    source_tokens: 4,
                    summary_tokens: 8,
                    tainted: false,
                    model: "test",
                },
            )
        })
        .unwrap();
        let blocks = fold_blocks(Some(&db), &config, &place("telegram"));
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].content.contains("the rent"));
        assert!(fold_blocks(Some(&db), &config, &place("discord")).is_empty());

        let mut off = config.clone();
        off.context_fold.enabled = false;
        assert!(fold_blocks(Some(&db), &off, &place("telegram")).is_empty());
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    #[test]
    fn only_an_unattended_turn_has_a_per_turn_cap() {
        let config = HqConfig::default();
        let guard = config.budget.runaway_token_guard();
        assert!(guard.is_some());
        let live = relay_session(&config, true).0;
        assert_eq!((live.max_budget_usd, live.max_total_tokens), (None, None));
        // No dollar stop by default, only the token guard.
        let unattended = relay_session(&config, false).0;
        assert_eq!(unattended.max_budget_usd, None);
        assert_eq!(unattended.max_total_tokens, guard);
        // An owner who sets a dollar cap still gets it.
        let mut capped = config.clone();
        capped.budget.session_cap_usd = Some(0.75);
        assert_eq!(relay_session(&capped, false).0.max_budget_usd, Some(0.75));
        assert_eq!(relay_session(&capped, true).0.max_budget_usd, None);
    }
}

#[cfg(test)]
mod approval_scope_tests {
    use super::*;

    fn row(main: bool) -> TurnRow {
        TurnRow {
            db: None,
            id: "t".into(),
            tracked: None,
            chat: "telegram:42".into(),
            main: false,
        }
        .in_main_chat(main)
    }

    /// The owner's chat is the one main thread, so what they allow from Telegram or Discord is the
    /// same as what they allow on the web or phone; a guest's chat keeps its own.
    #[test]
    fn the_owners_chat_keeps_its_approvals_under_the_main_thread() {
        let db = Database::open_memory().unwrap();
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        assert_eq!(row(true).approval_scope(&db), format!("web:{main}"));
        assert_eq!(row(false).approval_scope(&db), "relay:telegram:42");
    }

    /// No database once meant no approvals at all: every call ran unasked.
    #[test]
    fn a_turn_without_a_database_still_has_an_approval_gate() {
        assert!(row(false).owner_approval(&HqConfig::default()).is_some());
    }
}

#[cfg(test)]
mod topic_card_tests {
    use super::*;

    fn mirror(db: &Arc<Database>, main: bool) -> Mirror {
        Mirror {
            place: crate::thread_sync::ChatPlace {
                platform: "telegram",
                external_id: "42".into(),
                title: "Telegram".into(),
                main,
            },
            thread_sync: crate::thread_sync::ThreadSync::new(db.clone(), None),
            taint: Default::default(),
        }
    }

    /// The owner's summaries are kept under the main chat, as the web's are; a guest's chat
    /// never shares one with it.
    #[test]
    fn a_relay_keeps_its_summaries_under_the_chat_it_read() {
        let db = Arc::new(Database::open_memory().unwrap());
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        assert_eq!(history_chat(Some(&db), &mirror(&db, true)), Some(main));
        assert_eq!(
            history_chat(Some(&db), &mirror(&db, false)).as_deref(),
            Some("telegram:42")
        );
        assert_eq!(history_chat(None, &mirror(&db, true)), None);
    }

    /// The owner's own message on Telegram gets the card the phone would get, a guest's gets none.
    #[tokio::test]
    async fn the_owners_relay_message_gets_a_topic_card_and_a_guests_does_not() {
        let db = Arc::new(Database::open_memory().unwrap());
        hq_db::owner_prefs::set(&db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
        let config = HqConfig::default();
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        db.with_conn(|c| {
            use hq_db::topics::{filing, store};
            let topic = store::create(c, &main, "Hosting quote", store::NameSource::Owner, None)?;
            let a = hq_db::chat::add_message(c, &main, "user", "the hosting quote is too high")?;
            filing::file(c, &a.message_id, &topic.id, filing::Source::Composer)?;
            hq_db::chat::add_message(c, &main, "assistant", "I will ask about the hosting quote")?;
            Ok(())
        })
        .unwrap();
        let owner = mirror(&db, true);
        owner
            .thread_sync
            .record(&owner.place, "user", "any news on #hosting-quote", None);
        let card = topic_card(Some(&db), &config, &owner).await;
        assert!(
            card.as_deref().is_some_and(|c| c.contains("hosting-quote")),
            "{card:?}"
        );

        let guest = mirror(&db, false);
        assert!(topic_card(Some(&db), &config, &guest).await.is_none());
        assert!(topic_card(None, &config, &owner).await.is_none());
    }
}
