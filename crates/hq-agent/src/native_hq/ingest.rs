//! Reply annotation and post-turn memory ingestion.

use std::path::Path;
use std::sync::Arc;

use crate::session::{AgentSession, PostTurn};

pub(super) fn estimate_tokens(text: &str) -> u32 {
    (text.len() as f32 / 4.0) as u32
}

/// The reply text, annotated when the turn failed after partial output so it
/// is never shown as a clean answer.
pub(super) fn result_text(result: &hq_core::types::SessionResult) -> String {
    use hq_core::types::SessionResult;
    let text = result.text();
    let marker = match result {
        SessionResult::Failed { error, .. } => {
            tracing::warn!(%error, "a chat turn failed after part of its reply was written");
            format!("_{}_", crate::failure_words::plain(error, !text.is_empty()))
        }
        SessionResult::BudgetExhausted(_) => {
            "_HQ stopped here: this reply reached its spending limit._".to_string()
        }
        // The session loop already says why it stopped.
        SessionResult::TimeLimitReached(_)
        | SessionResult::Complete(_)
        | SessionResult::Cancelled(_) => return text.to_string(),
    };
    if text.is_empty() {
        marker
    } else {
        format!("{text}\n\n{marker}")
    }
}

/// Replies shorter than this carry nothing worth remembering.
const MIN_REPLY_CHARS_FOR_MEMORY: usize = 100;

/// Whether the owner's own lines in this turn ask HQ to remember something ("Remember that ...").
pub(super) fn asks_to_remember(turn_text: &str) -> bool {
    hq_memory::remember::explicit_request(&hq_memory::local_extract::owner_text(turn_text))
        .is_some()
}

/// A short reply is not worth a note, unless the owner asked for one: "Remember that ..." is
/// answered with "Noted." and must still be kept.
pub(super) fn worth_a_note(reply_chars: usize, asked_to_remember: bool) -> bool {
    asked_to_remember || reply_chars >= MIN_REPLY_CHARS_FOR_MEMORY
}

/// The only part of a tainted turn HQ may learn from: what the owner typed. The reply is always
/// left out, because it may repeat what was read.
///
/// `typed` is the message as the owner wrote it, when the surface knows it apart from the files,
/// quotes and screen text the prompt also carries. Lines they quoted in it (`> ...`) are not
/// theirs. Without it only the request that opens the prompt counts ("Remember that ..."), since
/// the lines under the first may come from somewhere else.
pub(super) fn owners_part_of_tainted_turn(
    exchange: &[(String, String)],
    owner_typed: bool,
    typed: Option<&str>,
) -> Option<String> {
    if !owner_typed {
        return None;
    }
    let own = match typed {
        Some(typed) => typed
            .lines()
            .filter(|line| !line.trim_start().starts_with('>'))
            .collect::<Vec<_>>()
            .join("\n"),
        None => {
            let (_, prompt) = exchange.iter().find(|(role, _)| role == "user")?;
            let opening = prompt.trim_start().lines().next()?;
            let sentence = hq_memory::remember::explicit_request(opening)?;
            format!("Remember that {sentence}")
        }
    };
    let own = own.trim();
    (!own.is_empty()).then(|| format!("user: {own}"))
}

/// The turn as memory reads it, or `None` when there is nothing to learn from.
///
/// A tainted turn gives only what the owner typed ([`owners_part_of_tainted_turn`]). In a clean one
/// the reply counts too, but what stands under the owner's name is still only what they typed: a
/// file they attached or a message they quoted is in the prompt, and its words are not theirs.
pub(super) fn text_to_learn_from(
    exchange: &[(String, String)],
    tainted: bool,
    owner_typed: bool,
    typed: Option<&str>,
) -> Option<String> {
    if tainted {
        return owners_part_of_tainted_turn(exchange, owner_typed, typed);
    }
    let blocks = exchange.iter().map(|(role, content)| {
        let content = if role == "user" {
            own_words(content, typed)
        } else {
            content.as_str()
        };
        (role.as_str(), content)
    });
    Some(hq_memory::local_extract::turn_text(blocks))
}

/// The owner's own words in a prompt: what the surface says they typed, else the prompt without
/// the message it quotes.
fn own_words<'a>(prompt: &'a str, typed: Option<&'a str>) -> &'a str {
    typed.unwrap_or_else(|| crate::fold::owners_own_words(prompt).unwrap_or_default())
}

/// Where a turn came from, kept with the memory learned from it.
#[derive(Debug, Clone)]
pub struct TurnSource {
    /// The interface that produced the turn: "telegram", "discord", "web", "cli", ...
    pub harness: String,
    /// Whose turn it was, when the request carried an identity.
    pub user_id: Option<String>,
    /// The web chat it happened in, so the memory can be traced back to it.
    pub thread_id: Option<String>,
    /// The owner typed this turn themselves, rather than HQ starting it (a driver turn, a helper's
    /// turn, a watch). Only a typed turn is read for standing rules. The runtime sets it, never a
    /// model.
    pub owner_typed: bool,
    /// The message exactly as the owner typed it, when the surface knows it apart from what else
    /// the prompt carries (files, a quoted reply, screen text).
    pub typed: Option<String>,
}

impl TurnSource {
    /// A turn typed into the terminal chat.
    pub fn cli() -> Self {
        Self {
            harness: "cli".to_string(),
            user_id: None,
            thread_id: None,
            owner_typed: true,
            typed: None,
        }
    }

    /// The source of a turn from this identity; no identity is a CLI or daemon turn.
    pub fn from_identity(identity: Option<&hq_core::identity::RequestIdentity>) -> Self {
        let Some(id) = identity else {
            return Self::cli();
        };
        let thread_id = match &id.source {
            hq_core::identity::RequestSource::Web { thread_id, .. } => Some(thread_id.clone()),
            _ => None,
        };
        let owner_typed = !matches!(id.source, hq_core::identity::RequestSource::ProxyApi { .. })
            && !id.is_web_driver_turn();
        Self {
            harness: id.source.label().to_string(),
            user_id: Some(id.user_id.clone()),
            thread_id,
            owner_typed,
            typed: None,
        }
    }

    /// Narrows `owner_typed` with what the session knows about who is behind it
    /// (`hq_core::self_management::Provenance`).
    pub fn typed_by_owner(mut self, typed: bool) -> Self {
        self.owner_typed &= typed;
        self
    }

    /// Adds the message as the owner typed it.
    pub fn with_typed(mut self, typed: Option<String>) -> Self {
        self.typed = typed;
        self
    }
}

/// The gate that asks a decision model whether a turn is worth a note: none when extraction is
/// local, because `memory_extraction: local` means no model sees the owner's words.
fn turn_decisions(local: bool) -> Option<Arc<hq_llm::decision::Decisions>> {
    if local { None } else { hq_llm::decision::get() }
}

/// Whether a turn is read for standing rules. Only the owner's typed turns are. A chat that has
/// read outside text still counts when the surface says which words were typed: the rule comes from
/// those words alone and waits for Keep. Without them the prompt could be someone else's text.
pub(super) fn reads_for_rules(owner_typed: bool, tainted: bool, typed: Option<&str>) -> bool {
    owner_typed && (!tainted || typed.is_some())
}

/// Reads what the owner typed in this turn for standing rules (`hq_memory::rules`). A rule found
/// is only suggested: it goes live when the owner presses Keep on the Memory card, so nothing here
/// changes what HQ is told. Best-effort and local: no model, nothing leaves the device.
pub(super) fn learn_standing_rules(
    db: &hq_db::Database,
    exchange: &[(String, String)],
    typed: Option<&str>,
) {
    let typed = exchange
        .iter()
        .filter(|(role, _)| role == "user")
        .map(|(_, content)| own_words(content, typed))
        .collect::<Vec<_>>()
        .join("\n");
    if typed.trim().is_empty() {
        return;
    }
    let now = chrono::Utc::now().timestamp();
    let seen = match db.with_conn(|c| hq_memory::rules::observe(c, &typed, now)) {
        Ok(seen) => seen,
        Err(e) => {
            tracing::debug!(error = %e, "standing rules: could not read the turn");
            return;
        }
    };
    for rule in &seen.suggested {
        let item = hq_core::types::ValueItem::new(
            hq_core::types::RULE_SUGGESTION_SOURCE,
            hq_core::types::ValueKind::Fyi,
            format!("Keep this as a standing rule? {}", rule.text),
            "You wrote this in chat, so HQ suggests it as a rule. HQ does not use it until you keep it. Say \"show my rules\" to keep or drop it.",
        )
        .with_dedup_key(format!("rule-{}", rule.id));
        if let Err(e) = hq_db::value_items::emit(db, &item) {
            tracing::debug!(error = %e, "standing rules: could not raise the suggestion");
        }
    }
}

/// Whether this chat teaches HQ nothing and looks nothing up right now: the owner marked it Private,
/// or sent their latest message off the record. When it cannot be read the answer is yes.
pub(super) fn off_the_record(db: &hq_db::Database, thread_id: Option<&str>) -> bool {
    thread_id.is_some_and(|thread_id| {
        db.with_conn(|conn| Ok(off_the_record_on(conn, thread_id)))
            .unwrap_or(true)
    })
}

/// [`off_the_record`] on a connection the caller holds. A read that fails counts as off.
pub(super) fn off_the_record_on(conn: &hq_db::Connection, thread_id: &str) -> bool {
    hq_db::chat::thread_is_private(conn, thread_id)
        || hq_db::chat::latest_user_off_record(conn, thread_id)
}

/// Wire memory extraction: after each completed prompt, the user message and
/// final reply go (fire-and-forget, so it never delays a reply) through the
/// turn gate and one `MemoryIngester` call. `source` says which interface and
/// chat the turn came from.
pub fn wire_post_turn_ingestion(
    session: &mut AgentSession,
    vault_path: &Path,
    db_path: &Path,
    source: TurnSource,
) {
    let Ok(db) = hq_db::Database::open(db_path) else {
        return;
    };
    // Read now too: a message the owner sends while the reply runs is the latest one by the end, and
    // must not put what they said before it on the record. The review that turns a session into
    // skills reads the whole transcript, so it is left out as well.
    let began_off_the_record = off_the_record(&db, source.thread_id.as_deref());
    if began_off_the_record {
        session.config.background_review = false;
    }
    let vault_path = vault_path.to_path_buf();
    let session_id = session.session_id.clone();
    // Built once per session; the router reads config from disk. `None` extracts without a model.
    let local = hq_core::config::HqConfig::load_cached()
        .is_ok_and(|c| c.daemon.memory_extraction == hq_core::config::MemoryExtraction::Local);
    let llm = (!local).then(|| {
        let router = Arc::new(hq_llm::router::LlmRouter::from_env_unattended())
            as Arc<dyn hq_llm::provider::LlmProvider>;
        hq_memory::MemoryLlm::with_provider(
            router,
            hq_memory::ingester::INGEST_MODEL_ALIAS.to_string(),
        )
    });
    session.set_post_turn_callback(Arc::new(move |turn| {
        let PostTurn { exchange, tainted } = turn;
        // Paused from Settings, What HQ remembers: nothing new is saved. Read every turn so a
        // change applies to a chat that is already open.
        if !hq_db::owner_prefs::memory_learning_on(&db) {
            return;
        }
        // A chat the owner marked Private, or a turn sent off the record, teaches HQ nothing.
        // Read every turn, like the pause.
        if began_off_the_record || off_the_record(&db, source.thread_id.as_deref()) {
            return;
        }
        if reads_for_rules(source.owner_typed, tainted, source.typed.as_deref()) {
            learn_standing_rules(&db, &exchange, source.typed.as_deref());
        }
        let reply_chars: usize = exchange
            .iter()
            .filter(|(role, _)| role == "assistant")
            .map(|(_, content)| content.len())
            .sum();
        let Some(text) = text_to_learn_from(
            &exchange,
            tainted,
            source.owner_typed,
            source.typed.as_deref(),
        ) else {
            return;
        };
        // A short answer is not worth a note, except when the owner asked for one: "Remember
        // that ..." is answered with "Noted." and must still be kept.
        let asked_to_remember = asks_to_remember(&text);
        if !worth_a_note(reply_chars, asked_to_remember) {
            return;
        }
        // The owner's message this turn answered, so the memory can be opened at its words.
        let user_text = exchange
            .iter()
            .find(|(role, _)| role == "user")
            .map_or("", |(_, content)| content.as_str());
        let message_id = source.thread_id.as_deref().and_then(|t| {
            db.with_conn(|c| Ok(hq_db::chat::message_answered(c, t, user_text)))
                .ok()
                .flatten()
        });
        let (db, vault_path, source) = (db.clone(), vault_path.clone(), source.clone());
        let (session_id, llm) = (session_id.clone(), llm.clone());
        tokio::spawn(async move {
            // Skips the extraction call for a turn that is confidently ephemeral. Local extraction
            // makes no call to skip, and the gate would itself send the turn to a model.
            let decisions = turn_decisions(local);
            if !asked_to_remember
                && !hq_memory::turn_gate::admit(decisions.as_ref(), &session_id, &text).await
            {
                return;
            }
            let mut ingester = match llm {
                Some(llm) => hq_memory::MemoryIngester::new(db, vault_path, llm),
                None => hq_memory::MemoryIngester::new_local(db, vault_path),
            };
            let trace = hq_memory::Trace {
                thread_id: source.thread_id.as_deref(),
                message_id: message_id.as_deref(),
                ..hq_memory::Trace::default()
            };
            if let Err(e) = ingester
                .ingest(
                    &text,
                    "chat-turn",
                    Some(&source.harness),
                    source.user_id.as_deref(),
                    &trace,
                )
                .await
            {
                tracing::debug!(error = %e, "post-turn memory ingestion skipped");
            }
        });
    }));
}
