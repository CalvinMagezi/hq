//! Shared native-hq dispatch: the one place that builds and runs an `AgentSession`
//! for the hq harness.
//!
//! The Telegram and Discord relays both route through `run_native_hq`, so the
//! harness configuration — history injection, timeout, and the success/quality
//! signal — can never drift between the two surfaces. Surface-specific concerns
//! (which instructions, which model, live event streaming, cancel wiring) are
//! passed in via `NativeHqHooks`.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_core::types::{ChatMessage, MessageRole, SessionEvent};

use crate::builder::SessionBuilder;
use crate::session::SessionConfig;

mod ingest;
mod progress;
mod recall;
mod vault_lookup;

pub use ingest::{TurnSource, wire_post_turn_ingestion};
use ingest::{estimate_tokens, result_text};
use progress::supervise_detached;
pub use progress::{
    DetachedTurnOutcome, DetachedTurnSink, ProgressEvent, ProgressSink, parked_ack, parked_marker,
    render_progress_note,
};
pub use recall::{MemoryTurnRecall, wire_turn_recall};
pub use vault_lookup::{VaultLookup, wire_vault_lookup};

/// Quality fed to the router on a clean completion. Soft limits (max turns / budget)
/// and hard failures score lower so the self-learning signal reflects how it ended.
const QUALITY_COMPLETE: f64 = 0.7;
const QUALITY_SOFT_LIMIT: f64 = 0.4;
const QUALITY_FAILED: f64 = 0.2;

/// Shared slot a surface writes a mid-turn redirect message into.
pub type SteerInbox = Arc<std::sync::Mutex<Option<String>>>;

/// Surface-specific wiring for a native-hq run. All optional — the proxy passes
/// `Default`, the relay supplies history, an event sink, a cancel hook, and a timeout.
#[derive(Default)]
pub struct NativeHqHooks {
    /// Prior conversation turns to inject before the prompt (relay). System messages skipped.
    pub history: Vec<ChatMessage>,
    /// Live event subscriber (relay ActivityFeed). Registered before the prompt runs.
    pub on_event: Option<Box<dyn Fn(SessionEvent) + Send + Sync + 'static>>,
    /// Called once with the session's cancel flag after build, so a surface can wire
    /// its own "cancel this run" control (relay `!cancel`).
    pub on_cancel: Option<Box<dyn FnOnce(Arc<AtomicBool>) + Send>>,
    /// Called once with the session's steer inbox after build, so a surface can
    /// wire "redirect this run" — a message that arrives mid-turn (relay).
    pub on_steer: Option<Box<dyn FnOnce(SteerInbox) + Send>>,
    /// Wall-clock timeout for the prompt. None = no extra timeout.
    pub timeout: Option<Duration>,
    /// Resolved request identity: which interface the turn came from.
    pub identity: Option<hq_core::identity::RequestIdentity>,
    /// When set (with `timeout`), the timeout becomes an ack window instead of a
    /// kill switch: the prompt keeps running in a background task and the final
    /// result is delivered here. When `None`, the legacy timeout-drop behavior
    /// is preserved exactly.
    pub on_detached: Option<DetachedTurnSink>,
    /// `background_turns` row id registered by the caller, echoed back in the
    /// [`DetachedTurnOutcome`] so the sink can mark the row completed.
    pub turn_id: Option<String>,
    /// Async child-completion delivery for non-blocking `spawn_subagents`
    /// plans. Wired into the session's `ChildExecContext` (with `turn_id` as
    /// the parent turn) so each finished child is pushed back to the surface
    /// and recorded in the chat thread.
    pub on_child_completion: Option<crate::agents::CompletionSink>,
    /// Progress callback for a detached turn: heartbeat ticks from the
    /// detached supervisor plus volunteered notes from `report_progress`.
    /// Only ticks after detach (heartbeats are pointless before the ack
    /// message); the synchronous path never fires it.
    pub on_progress: Option<ProgressSink>,
    /// Heartbeat cadence for the detached supervisor, in seconds. Requires
    /// `on_progress`; `None` (or 0) disables heartbeats.
    pub progress_interval_secs: Option<u64>,
    /// Named permission preset to apply instead of the process default,
    /// pinned per-chat via `/permission` (Telegram) / `!permission`
    /// (Discord). `None` leaves `SessionBuilder`'s own default untouched.
    pub permission_preset: Option<hq_core::types::PermissionPreset>,
    /// Images attached to the CURRENT turn (FR-017), forwarded to a
    /// vision-capable model. Callers must NOT also include the current
    /// turn's own message in `history` — `history` is prior turns only;
    /// this prompt call pushes the current one. Including both would
    /// duplicate the turn as two consecutive User messages, with only the
    /// `history` copy carrying the image (the actual triggering message,
    /// pushed here, would silently lose it).
    pub image_parts: Vec<hq_core::types::ImageAttachment>,
    /// Do not record this exchange in long-term memory after the turn. For a
    /// turn whose asker is not the owner typing (an MCP `hq_ask`).
    pub skip_memory_ingestion: bool,
    /// Name prefixes of tools this turn must not see at all.
    pub deny_tool_prefixes: Vec<String>,
    /// Start the turn tainted, naming why (see `SessionBuilder::untrusted_input`).
    pub untrusted_input: Option<String>,
    /// Start the turn tainted because HQ's own earlier reply in view was written after an
    /// untrusted read (`fold::view_taint`). Unlike `untrusted_input`, the prompt and the user
    /// messages in `history` are still the owner's words.
    pub history_taint: Option<String>,
    /// Called once, with the source, when the turn is first tainted (see
    /// `SessionBuilder::on_taint`).
    pub on_taint: Option<crate::governance::TaintSink>,
    /// Told each source this turn reads itself (`SessionBuilder::on_read`).
    pub on_read: Option<crate::governance::TaintSink>,
    /// Nobody is there to approve a call: a watch firing, a turn the web driver or a follow-up
    /// started (see `SessionBuilder::unattended`).
    pub unattended: bool,
    /// The owner's answer to a parked request started this turn (see `SessionBuilder::resumed_by_answer`).
    pub resumed_by_answer: bool,
    /// Tools of the calls the owner approved, listed on that turn though they change HQ (see
    /// `SessionBuilder::resume_allows`).
    pub resume_allowed_tools: Vec<String>,
    /// HQ wrote this turn's prompt (a driver or follow-up turn), so hosts it names are not the
    /// owner's. Otherwise the prompt and the user messages in `history` are the owner's words.
    pub prompt_by_hq: bool,
    /// Run the turn on this declared backend or model (see `SessionBuilder::pinned_model`).
    pub pinned_model: Option<String>,
    /// The turn answers a question from outside the chat (`hq_ask`, the connector). Set by the
    /// runtime only.
    pub ask_turn: bool,
    /// Where `PermissionMode::Default` asks the owner before a call that needs them. Set by a
    /// surface the owner drives (web chat, a relay chat); `None` never asks.
    pub owner_approval: Option<Arc<crate::governance::OwnerApproval>>,
    /// For an automated turn: lets what needs the owner go on a card instead of being refused
    /// (see `SessionBuilder::park_approval`).
    pub park_approval: Option<Arc<crate::governance::OwnerApproval>>,
    /// Zero-knowledge pending secret request store for `secret_request`.
    pub secret_requests: Option<Arc<hq_tools::secret_intake::SecretRequestStore>>,
    /// Optional hook invoked when `secret_request` creates a pending request.
    pub on_secret_request: Option<crate::governance::SecretCreatedCallback>,
    /// The phone this turn came from, when it reported its zone and clock. Only then are the
    /// device tools (calendar) offered.
    pub device_link: Option<Arc<hq_tools::device_actions::DeviceLink>>,
    /// The topic card the surface built for this message (`fold::topic_card`). It goes in the turn
    /// note in place of the topic index. Never set for a helper's brief or an outside question.
    pub topic_card: Option<String>,
    /// The saved message of the owner's that began this turn, set by the chat surface that saved
    /// it. HQ records it against the session so a note this turn writes can lead back to the turn
    /// and the reply can list what it changed. Never set for a turn HQ started itself.
    pub turn_message: Option<String>,
    /// That message exactly as the owner typed it, without the files, quoted reply or screen text
    /// the prompt also carries. It is all HQ may learn from once a turn has read something from
    /// outside. `None` when the surface cannot tell the two apart.
    pub typed: Option<String>,
    /// Internal repository event that triggered an automated turn (CI failure on an `hq/*` PR or
    /// `report_review` verdict on a tracked task), set by the runtime only.
    pub internal_repo_event: Option<crate::governance::InternalRepoEvent>,
}

/// What the turn note carries about topics: the card when there is one, else the index. Never both,
/// since the card already names every other topic.
fn topic_note(card: Option<String>, index: Option<String>) -> Option<String> {
    card.or(index)
}

/// Outcome of a native-hq run, carrying the explicit success + quality signal so
/// both surfaces feed the self-learning loop identically.
pub struct NativeHqResult {
    pub text: String,
    pub success: bool,
    pub quality: f64,
    pub latency_ms: u64,
    pub output_tokens: u32,
    /// True when the turn detached past its ack window: `text` is the parking
    /// ack and the real result arrives later via the `on_detached` sink.
    pub detached: bool,
}

/// Cheap local guard against a `TaskType::Vault` misclassification of an actual
/// coding task (e.g. "Add a note explaining the recursion in fibonacci.rs" —
/// `task_classifier::classify_task` matches the bare word "note" before it ever
/// checks code signals). Mirrors the kind of signal `task_classifier.rs`'s own
/// `CodeEditing` branch checks, without depending on that module's internals —
/// deliberately not calling into `task_classifier` so this stays a narrow,
/// local check scoped to the Weak-profile decision below, not a change to the
/// shared classifier.
fn prompt_has_code_signal(prompt: &str) -> bool {
    let p = prompt.to_lowercase();
    if p.contains(".rs")
        || p.contains(".ts")
        || p.contains(".py")
        || p.contains(".js")
        || p.contains("```")
        || p.contains("fn ")
        || p.contains("impl ")
        || p.contains("def ")
        || p.contains("function ")
    {
        return true;
    }
    // Whole-word fault vocabulary: "bug"/"error"/"crash"/"exception" are specific
    // to software-fault contexts in a way generic verbs ("fix", "edit", "broken")
    // are not — those verbs are common in ordinary, genuinely vault-only prompts
    // ("remember to fix the note about mom's birthday"), so they're deliberately
    // excluded here to avoid re-inflating the token cost this guard exists to cut.
    // Word-set membership (not substring) mirrors `task_classifier::has_any` so
    // "debugging" doesn't false-positive on "bug".
    let words: std::collections::HashSet<&str> = p.split_whitespace().collect();
    words.contains("bug")
        || words.contains("error")
        || words.contains("crash")
        || words.contains("exception")
}

/// Whether the native chat defers extra tools for a vault-shaped message on a full profile.
pub fn uses_vault_tool_tiering(prompt: &str) -> bool {
    hq_tools::task_classifier::classify_task(prompt) == hq_tools::task_classifier::TaskType::Vault
        && !prompt_has_code_signal(prompt)
}

/// Apply the standard hq harness configuration to a builder: vault-scoped tool
/// tiering plus the base instructions. Exposed so callers that must build the
/// session themselves still share the gating.
pub fn configure_native_hq_builder(
    builder: SessionBuilder,
    _config: &HqConfig,
    prompt: &str,
    base_instructions: String,
) -> SessionBuilder {
    let mut builder = builder;
    // Vault-centric requests ("remember X", "save this note", "search my vault") rarely need
    // the ~70-tool catalog, and every schema in it is serialized into the model request on every
    // turn (a "Remember the code word" message once overran a 12,000 tokens-per-minute limit).
    // So a message that reads as vault-shaped ships only the core schemas and defers the rest
    // behind `tool_search`. It never removes a tool: the old `SessionProfile::Weak` downgrade did,
    // and a word like "note" took helper, host, task and settings tools away from the owner's
    // chat. A deferred tool stays in the catalog by name, one search away.
    //
    // `prompt_has_code_signal` keeps a real coding prompt that happens to say "note" (for
    // instance "Add a note explaining the recursion in fibonacci.rs") on the full schemas.
    if uses_vault_tool_tiering(prompt) {
        builder = builder.slim_tools(true);
    }
    builder.harness_instructions(base_instructions)
}

/// What the owner themselves wrote in the messages the model is about to read, and all the text
/// that came with it. Only the first can name a site as theirs. A fold block, a quoted message, a
/// passage from another app and the text of an attached file travel in user messages too, but
/// somebody else may have written those, so their addresses only count as seen.
fn words_in_view(
    history: &[hq_core::types::ChatMessage],
    prompt: &str,
    typed: Option<&str>,
) -> (Vec<String>, Vec<String>) {
    let earlier: Vec<&str> = history
        .iter()
        .filter(|m| m.role == MessageRole::User && !hq_core::types::is_context_meter_message(m))
        .map(|m| m.content.as_str())
        .collect();
    let now = typed.or_else(|| crate::fold::owners_own_words(prompt));
    let own = earlier
        .iter()
        .filter_map(|text| crate::fold::owners_own_words(text))
        .chain(now)
        .map(str::to_string)
        .collect();
    let seen = earlier
        .into_iter()
        .chain([prompt])
        .map(str::to_string)
        .collect();
    (own, seen)
}

/// Build the session builder for a native-hq turn from the surface's hooks.
/// Takes the child-completion sink out of `hooks`; everything else stays.
fn native_builder(
    config: &HqConfig,
    prompt: &str,
    base_instructions: String,
    cwd: PathBuf,
    session_config: SessionConfig,
    hooks: &mut NativeHqHooks,
) -> SessionBuilder {
    let mut base_builder = SessionBuilder::from_config(config)
        .working_dir(cwd)
        .session_config(session_config);
    if let Some(ref identity) = hooks.identity {
        base_builder = base_builder.with_identity(identity.clone());
    }
    if !hooks.deny_tool_prefixes.is_empty() {
        base_builder = base_builder.deny_tool_prefixes(hooks.deny_tool_prefixes.clone());
    }
    if let Some(thread) = hooks.identity.as_ref().and_then(|i| i.web_thread()) {
        base_builder = base_builder.thread_seen_urls(thread);
    }
    if let Some(hook) = &hooks.on_taint {
        base_builder = base_builder.on_taint(hook.clone());
    }
    if let Some(hook) = &hooks.on_read {
        base_builder = base_builder.on_read(hook.clone());
    }
    if let Some(source) = &hooks.untrusted_input {
        base_builder = base_builder.untrusted_input(source.clone());
    } else if let Some(source) = &hooks.history_taint {
        // Left by an earlier turn's reply, not read by this one.
        base_builder = base_builder.inherited_taint(source.clone());
    }
    if hooks.untrusted_input.is_none() && !hooks.prompt_by_hq {
        let (own, seen) = words_in_view(&hooks.history, prompt, hooks.typed.as_deref());
        base_builder = base_builder.owner_words(own).seen_words(seen);
    }
    base_builder = base_builder
        .unattended(hooks.unattended)
        .resumed_by_answer(hooks.resumed_by_answer)
        .hq_prompted(hooks.prompt_by_hq)
        .resume_allows(hooks.resume_allowed_tools.clone())
        .ask_turn(hooks.ask_turn);
    if let Some(event) = hooks.internal_repo_event.clone() {
        base_builder = base_builder.internal_repo_event(event);
    }
    if let Some(model) = &hooks.pinned_model {
        base_builder = base_builder.pinned_model(model.clone());
    }
    base_builder = base_builder.owner_approval(hooks.owner_approval.clone());
    base_builder = base_builder.park_approval(hooks.park_approval.clone());
    if hooks.secret_requests.is_some() {
        base_builder = base_builder.secret_requests(
            hooks.secret_requests.clone(),
            hooks.on_secret_request.clone(),
        );
    }
    if let Some(link) = &hooks.device_link {
        base_builder = base_builder.device_actions(link.clone());
    }
    if let Some(preset) = hooks.permission_preset {
        base_builder = base_builder.permission_preset(preset);
    }
    let builder = configure_native_hq_builder(base_builder, config, prompt, base_instructions);

    // Wire async child-completion delivery into the session's sub-agent tools: the
    // surface-supplied sink (chat message + registry attach).
    let builder = if let Some(sink) = hooks.on_child_completion.take() {
        builder.child_completion(hooks.turn_id.clone(), sink)
    } else {
        builder
    };
    let builder = builder.child_turn(hooks.turn_id.clone());
    // Volunteered `report_progress` notes go to the same sink as heartbeats.
    match &hooks.on_progress {
        Some(sink) => builder.child_progress(hooks.turn_id.clone(), sink.clone()),
        None => builder,
    }
}

/// What time it is for the owner, when their zone is known:
/// the phone's own report when the turn came from the phone, else the zone they saved.
fn owner_clock_line(config: &HqConfig, hooks: &NativeHqHooks) -> Option<String> {
    if let Some(link) = &hooks.device_link {
        return Some(link.context_line());
    }
    let db = hq_db::Database::open(&config.db_path()).ok()?;
    let zone = hq_db::owner_prefs::timezone(&db)?;
    Some(hq_tools::reminders::clock_line(zone, chrono::Utc::now()))
}

fn host_builds_line(config: &HqConfig) -> Option<String> {
    let db = hq_db::Database::open(&config.db_path()).ok()?;
    hq_tools::host_builds::context_line(&db)
}

/// What a turn covered by the owner's Skip permissions switch is told
/// (`governance/skip_permissions.rs` decides; this only stops the model from asking in words).
const SKIP_PERMISSIONS_LINE: &str = "Skip permissions is on. The owner does not want to be asked for \
     permission: do what the job needs on any computer, phone or connected app you can reach, and say \
     what you did. No \"shall I?\" and no approval tools. The few steps that still wait are put on \
     their list by HQ itself; carry on with the rest when that happens.";

/// Remember which of the owner's messages began this session, best effort: a failure here only
/// means a note it writes cannot lead back to the turn.
fn note_turn(config: &HqConfig, session_id: &str, message_id: Option<&str>) {
    let Some(message_id) = message_id else {
        return;
    };
    let result = hq_db::Database::open(&config.db_path())
        .and_then(|db| db.with_conn(|c| hq_db::turn_sessions::record(c, session_id, message_id)));
    if let Err(e) = result {
        tracing::warn!(%e, "native_hq: could not record the turn's message");
    }
}

/// Build and run a native-hq `AgentSession`. The single shared path for the hq harness.
pub async fn run_native_hq(
    config: &HqConfig,
    prompt: &str,
    base_instructions: String,
    cwd: PathBuf,
    session_config: SessionConfig,
    hooks: NativeHqHooks,
) -> Result<NativeHqResult> {
    let mut hooks = hooks;
    // Counts HQ as busy until this returns, or until a detached prompt finishes.
    let presence = hq_core::presence::Turns::global().begin();
    let approval = hooks.owner_approval.clone().or(hooks.park_approval.clone());
    let builder = native_builder(
        config,
        prompt,
        base_instructions,
        cwd,
        session_config,
        &mut hooks,
    );
    let provenance = builder.provenance();
    let skipping = !builder.only_reads() && approval.is_some_and(|a| a.skips_permissions());
    let mut session = builder.build().await?;
    note_turn(config, &session.session_id, hooks.turn_message.as_deref());
    // A turn that lacks the tools which change HQ itself says so, and where the owner gets them.
    // One line from the self-management table and the kind of turn, in the per-turn note and not
    // the cached system prompt. The owner's own typed turn withholds nothing, so gets no line.
    if let Some(line) = hq_core::self_management::withheld_note(provenance) {
        session.prepend_turn_context(line);
    }
    // Memory is the owner's: only their own turns are learned from, and only they are shown what
    // was learned. An MCP question gets neither.
    if !hooks.skip_memory_ingestion {
        let owner_typed =
            provenance == hq_core::self_management::Provenance::OwnerTyped && !hooks.prompt_by_hq;
        wire_post_turn_ingestion(
            &mut session,
            &config.vault_path,
            &config.db_path(),
            TurnSource::from_identity(hooks.identity.as_ref())
                .typed_by_owner(owner_typed)
                .with_typed(hooks.typed.take()),
        );
        wire_turn_recall(
            &mut session,
            &config.db_path(),
            config.daemon.memory_recall,
            TurnSource::from_identity(hooks.identity.as_ref()).thread_id,
        );
        // Only for words the owner typed: work HQ sets itself brings nothing up unasked.
        if owner_typed && config.daemon.vault_lookup {
            wire_vault_lookup(
                &mut session,
                &config.db_path(),
                &config.vault_path,
                TurnSource::from_identity(hooks.identity.as_ref()).thread_id,
            );
        }
    }
    // The owner's own time, in their zone, for words like "tomorrow at 4". It rides in the per-turn
    // note, not the cached system prompt.
    if let Some(line) = owner_clock_line(config, &hooks) {
        session.prepend_turn_context(line);
    }
    // Which computers answer and whether their builds match HQ's own, in one line and only when
    // something differs. Read from the device's own table: no call on the turn, nothing sent out.
    if let Some(line) = host_builds_line(config) {
        session.prepend_turn_context(line);
    }
    // The owner's Skip permissions switch: said each turn, since it can change between two of them.
    if skipping {
        session.prepend_turn_context(SKIP_PERMISSIONS_LINE.to_string());
    }
    // FR-017: the current turn's images, forwarded separately from
    // `history` — see `NativeHqHooks::image_parts`'s doc comment for why
    // `history` must be prior turns only, not the current one.
    let image_parts = hooks.image_parts;

    // The main chat's topic list is built at the end of its history. Here it moves into the turn
    // note, which sits after the provider's cache breakpoint, so the history in front of it stays
    // a prefix of the next turn's (see `fold::topic_index`).
    // A topic card, when the router was sure, says the same in fewer words (the focus topic in full,
    // the others as tags), so it takes the index's place.
    let index = crate::fold::topic_index::take(&mut hooks.history);
    if let Some(text) = topic_note(hooks.topic_card.take(), index) {
        session.append_turn_context(text);
    }
    for msg in hooks.history {
        if msg.role != MessageRole::System {
            session.push_message(msg);
        }
    }
    if let Some(cb) = hooks.on_cancel {
        cb(session.cancel_handle());
    }
    if let Some(cb) = hooks.on_steer {
        cb(session.steer_handle());
    }
    session.on_event(presence.observer());
    if let Some(sink) = hooks.on_event {
        session.on_event(sink);
    }

    let start = Instant::now();
    // Route through the unified streaming engine so HTTP/WebSocket/relay
    // subscribers receive real token deltas from streaming API backends (and a
    // buffered CLI backend still surfaces progress + one final text event). The
    // engine collects the run into the same `SessionResult` either way.
    let (on_detached, turn_id, timeout) = (hooks.on_detached, hooks.turn_id, hooks.timeout);
    let (on_progress, progress_interval_secs) = (hooks.on_progress, hooks.progress_interval_secs);
    let outcome = match timeout {
        Some(t) if on_detached.is_some() => {
            // Detach mode: the timeout is an ack window, not a kill switch. The
            // prompt future must own the session so it can be moved into a
            // background task when the window elapses; Box::pin keeps it
            // borrow-free and 'static.
            let sink = on_detached.expect("checked by match guard");
            let prompt_owned = prompt.to_string();
            let mut fut = Box::pin(async move {
                let _presence = presence;
                session
                    .prompt_stream_with_images(&prompt_owned, image_parts)
                    .await
            });
            tokio::select! {
                inner = &mut fut => inner,
                _ = tokio::time::sleep(t) => {
                    // Ack window elapsed: park the turn, spawn the prompt to
                    // completion, and reply with the parking ack immediately.
                    let text = parked_ack(turn_id.as_deref());
                    tokio::spawn(async move {
                        // Heartbeat ticker lives only here, in the detached
                        // supervisor: the pre-detach path never ticks.
                        let outcome = supervise_detached(
                            fut,
                            on_progress,
                            progress_interval_secs,
                            turn_id.clone().unwrap_or_default(),
                            start,
                        )
                        .await;
                        let latency_ms = start.elapsed().as_millis() as u64;
                        // Same success signal as the synchronous path: a clean
                        // `Complete` is success, soft limits and hard failures
                        // are not.
                        let (text, success, output_tokens) = match &outcome {
                            Ok(result) => (
                                result_text(result),
                                result.is_complete(),
                                estimate_tokens(result.text()),
                            ),
                            Err(e) => (failed_text(e), false, 0),
                        };
                        sink(DetachedTurnOutcome {
                            turn_id: turn_id.unwrap_or_default(),
                            text,
                            success,
                            latency_ms,
                            output_tokens,
                        });
                    });
                    return Ok(NativeHqResult {
                        text,
                        success: true,
                        quality: QUALITY_COMPLETE,
                        latency_ms: start.elapsed().as_millis() as u64,
                        output_tokens: 0,
                        detached: true,
                    });
                }
            }
        }
        Some(t) => {
            match tokio::time::timeout(t, session.prompt_stream_with_images(prompt, image_parts))
                .await
            {
                Ok(inner) => inner,
                Err(_) => {
                    let text = "_This took longer than HQ lets a reply run, so it was stopped. Try asking for one part of it at a time._".to_string();
                    return Ok(NativeHqResult {
                        text,
                        success: false,
                        quality: QUALITY_FAILED,
                        latency_ms: start.elapsed().as_millis() as u64,
                        output_tokens: 0,
                        detached: false,
                    });
                }
            }
        }
        None => session.prompt_stream_with_images(prompt, image_parts).await,
    };
    let latency_ms = start.elapsed().as_millis() as u64;

    match outcome {
        Ok(result) => {
            let success = result.is_complete();
            let quality = if success {
                QUALITY_COMPLETE
            } else if result.is_failed() {
                // A post-output backend error is a hard failure (truncated,
                // errored output), not a soft limit like max-turns/budget.
                QUALITY_FAILED
            } else {
                QUALITY_SOFT_LIMIT
            };
            let text = result_text(&result);
            Ok(NativeHqResult {
                output_tokens: estimate_tokens(&text),
                text,
                success,
                quality,
                latency_ms,
                detached: false,
            })
        }
        Err(e) => {
            let text = failed_text(&e);
            Ok(NativeHqResult {
                text,
                success: false,
                quality: QUALITY_FAILED,
                latency_ms,
                output_tokens: 0,
                detached: false,
            })
        }
    }
}

/// The words for a turn that failed before it wrote anything. The error stays in the log.
fn failed_text(e: &anyhow::Error) -> String {
    let detail = format!("{e:#}");
    tracing::warn!(error = %detail, "a chat turn failed before any reply was written");
    crate::failure_words::plain(&detail, false)
}

#[cfg(test)]
mod tests;
