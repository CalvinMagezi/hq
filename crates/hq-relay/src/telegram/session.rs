//! Telegram relay session: connection setup and per-message routing.
//!
//! `run_telegram_relay` is the public entry point. It starts the mailbox poller and
//! the watch scheduler, then runs the teloxide dispatcher, which routes each message
//! through authorization, media handling, commands, token replies and finally a
//! native HQ turn.

use crate::thread_sync::ChatPlace;
use anyhow::Result;
use hq_db::Database;
use hq_vault::VaultClient;
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;
use teloxide::prelude::*;
use teloxide::types::{ChatAction, MessageId, ReactionType as TgReactionType, ReplyParameters};
use tokio::sync::Mutex as TokioMutex;
use tracing::info;

use super::access::{ChatGate, authorize_chat, resolve_caller_context};
use super::caller_context::{CallerContext, build_caller_block};
use super::commands::{
    CommandContext, handle_backend, handle_cancel, handle_help, handle_login, handle_model,
    handle_permission_pin, handle_status, normalize_command, register_hq_commands,
};
use super::dispatch::{
    TG_MESSAGE_CHARS, TG_PROGRESS_CHARS, dispatch_hq, tg_file_target, tg_sender,
};
use super::mailbox::run_mailbox_poller;
use super::media::{MediaResult, handle_media, merge_album};
use super::supervisor::{heartbeat, probe};
use crate::chat_commands::CommandReply;
use crate::relay_common::{ChannelState, Words, split_message, write_relay_status};
use crate::relay_supervisor::{Standing, TaskGuard};

use crate::relay_common::load_system_prompt_with_env;

// Telegram sends each file of an album as its own update, usually within a second.
// ponytail: a file arriving after this window becomes its own turn; raise it if that shows up.
const ALBUM_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(1500);
const TYPING_REFRESH: std::time::Duration = std::time::Duration::from_secs(4);
const PLACEHOLDER_TEXT: &str = "Thinking\u{2026} \u{258D}";
const SKILL_HINT_BUDGET: usize = 2000;

/// One message, ready to run as a turn.
struct Turn {
    text: String,
    /// `text` as the commands read it, for a chat that turns out to be busy.
    text_clean: String,
    images: Vec<hq_core::types::ImageAttachment>,
    words: Words,
}

type Threads = Arc<TokioMutex<HashMap<i64, ChannelState>>>;

/// A short human-readable label for a Telegram chat, used as the Web UI
/// thread title. Prefers group/channel title, then username, then first name,
/// falling back to the raw chat id.
/// Where a Telegram chat's messages are kept. Only the paired owner's own private chat appends
/// to the main thread: a group keeps a thread of its own, so nobody else's words land in the
/// owner's main chat.
fn chat_place(chat: &teloxide::types::Chat, owner_chat: Option<i64>) -> ChatPlace {
    ChatPlace {
        platform: "telegram",
        external_id: chat.id.0.to_string(),
        title: telegram_thread_title(chat),
        main: chat.is_private() && owner_chat == Some(chat.id.0),
    }
}

fn telegram_thread_title(chat: &teloxide::types::Chat) -> String {
    if let Some(title) = chat.title() {
        return format!("Telegram: {title}");
    }
    if let Some(username) = chat.username() {
        return format!("Telegram: @{username}");
    }
    if let Some(first_name) = chat.first_name() {
        return format!("Telegram: {first_name}");
    }
    format!("Telegram: {}", chat.id.0)
}

/// Everything the message handler shares across updates, behind one `Arc`.
struct TgRelay {
    threads: Threads,
    albums: TokioMutex<HashMap<String, Vec<MediaResult>>>,
    system_prompt: Arc<String>,
    skill_index: hq_tools::skills::SkillHintIndex,
    vault_path: PathBuf,
    bot_token: String,
    db: Arc<Database>,
    hq_cfg: hq_core::config::HqConfig,
    thread_sync: crate::thread_sync::ThreadSync,
}

/// One pass of the Telegram relay: proves the token, then runs the bot until its dispatcher
/// ends or the heartbeat finds the token refused. Always returns the reason it ended; the
/// supervisor in `supervisor.rs` decides what happens next.
pub(super) async fn run_once(
    token: &str,
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    thread_events: Option<tokio::sync::broadcast::Sender<String>>,
    standing: Arc<Standing>,
) -> Result<()> {
    info!("telegram: starting bot...");
    let system_prompt = Arc::new(load_system_prompt_with_env(&vault));
    info!(
        prompt_len = system_prompt.len(),
        "telegram: loaded system prompt"
    );

    let vault_path = vault.vault_path().to_path_buf();
    let bot = Bot::new(token);
    // Nothing below says "connected" until Telegram has answered with this token.
    if let Err(failure) = probe(&bot, token).await {
        anyhow::bail!("{}", failure.reason);
    }
    // Best-effort: stale autocomplete must not block startup.
    if let Err(e) = register_hq_commands(&bot).await {
        tracing::warn!(error = %e, "telegram: setMyCommands failed (autocomplete may be stale)");
    } else {
        tracing::info!("telegram: registered HQ slash-command autocomplete");
    }

    let restored = ChannelState::restore_all::<i64>(&vault_path, "tg-");
    if !restored.is_empty() {
        info!(count = restored.len(), "telegram: restored channel states");
    }
    let threads: Threads = Arc::new(TokioMutex::new(restored));

    // Aborted when this pass ends, so a restart does not stack a second poller on the first.
    let mut tasks = TaskGuard::default();
    let _ = std::fs::create_dir_all(vault_path.join("_mailboxes/relay"));
    tasks.add(tokio::spawn(run_mailbox_poller(Arc::new(
        vault_path.clone(),
    ))));

    standing.up();
    info!("telegram: bot is online");
    let mut refused = tokio::spawn(heartbeat(bot.clone(), token.to_string(), standing.clone()));

    tasks.extend(spawn_watch_scheduler(
        &bot,
        db.clone(),
        threads.clone(),
        system_prompt.clone(),
    ));

    let relay = Arc::new(TgRelay {
        threads,
        albums: TokioMutex::default(),
        system_prompt,
        skill_index: hq_tools::skills::SkillHintIndex::build(&hq_core::skills_dir(&vault_path)),
        vault_path,
        bot_token: token.to_string(),
        thread_sync: crate::thread_sync::ThreadSync::new(db.clone(), thread_events),
        db,
        hq_cfg: hq_core::config::HqConfig::load_cached().unwrap_or_default(),
    });
    let message_handler = move |bot: Bot, msg: teloxide::types::Message| {
        let relay = relay.clone();
        async move {
            relay.handle(bot, msg).await;
            respond(())
        }
    };
    let handler = dptree::entry()
        .branch(Update::filter_message().endpoint(message_handler))
        .branch(
            Update::filter_callback_query().endpoint(super::callbacks::value_bus_callback_handler),
        );

    // No ctrl-c handler: the relay runs as a task inside the daemon, which owns
    // process lifecycle; installing a second SIGINT handler here can panic at startup.
    // No grouping: every update runs concurrently instead of queueing behind
    // whatever's already running for that chat. Per-chat single-flight is
    // enforced by hand via `ChannelState.turn_in_flight` (see `TgRelay::handle`)
    // so /cancel and a plain resteer message reach the handler immediately
    // instead of waiting for the in-flight turn's task to return on its own.
    let mut dispatcher = Dispatcher::builder(bot, handler)
        .distribution_function(|_| None::<()>)
        .build();
    let dispatch = dispatcher.dispatch();
    let outcome = tokio::select! {
        _ = dispatch => Err(anyhow::anyhow!("the Telegram dispatcher stopped")),
        reason = &mut refused => Err(anyhow::anyhow!(
            "{}",
            reason.unwrap_or_else(|_| "the Telegram heartbeat stopped".to_string())
        )),
    };
    refused.abort();
    outcome
}

/// Re-dispatches due recurring watch turns through the shared native-hq path, so
/// each firing detaches and delivers like a normal turn. Due watches fire on the
/// first poll after startup. Returns the tasks it started, so the caller can stop them.
fn spawn_watch_scheduler(
    bot: &Bot,
    db: Arc<Database>,
    threads: Threads,
    system_prompt: Arc<String>,
) -> Vec<tokio::task::JoinHandle<()>> {
    let sender_bot = bot.clone();
    let file_bot = bot.clone();
    let surface = crate::watch_scheduler::WatchSurface {
        platform: "telegram",
        threads,
        system_prompt,
        progress_chars: TG_PROGRESS_CHARS,
        identity: hq_core::identity::RequestIdentity::from_telegram,
        sender: Arc::new(move |chat: i64| {
            tg_sender(sender_bot.clone(), teloxide::types::ChatId(chat))
        }),
        files: Some(Arc::new(move |chat: i64| {
            tg_file_target(file_bot.clone(), teloxide::types::ChatId(chat))
        })),
        // Read fresh each time, so an old watch in a chat that is no longer the owner's stops firing.
        owner_chat: Arc::new(|chat: i64| {
            let config = crate::native_run::load_config("telegram owner check");
            super::access::is_owner_chat(&config.vault_path, &config.relay, chat)
        }),
    };
    let followups = tokio::spawn(crate::subagent_followup::run_subagent_followups(
        surface.clone(),
        db.clone(),
    ));
    let (dispatch, notify) = crate::watch_scheduler::watch_callbacks(surface);
    let scheduler = tokio::spawn(crate::watch_scheduler::run_watch_scheduler(
        db,
        "telegram",
        std::time::Duration::from_secs(crate::watch_scheduler::DEFAULT_POLL_SECS),
        dispatch,
        notify,
    ));
    info!("telegram: watch scheduler spawned");
    vec![followups, scheduler]
}

impl TgRelay {
    /// Who wrote `reply`, the message a new one quotes: HQ, the owner, or someone else.
    fn quoted_author(&self, reply: &teloxide::types::Message) -> crate::relay_common::QuotedAuthor {
        super::access::classify_quote(
            reply.from.as_ref().map(|u| (u.id.0, u.is_bot)),
            reply.forward_origin().is_some(),
            super::access::bot_user_id(&self.bot_token),
            |id| super::access::is_owner_chat(&self.vault_path, &self.hq_cfg.relay, id),
        )
    }

    /// Whether the owner forwarded this message from somebody else, so its text is not theirs.
    fn passed_on(&self, msg: &teloxide::types::Message) -> bool {
        use teloxide::types::MessageOrigin;
        let author = match msg.forward_origin() {
            Some(MessageOrigin::User { sender_user, .. }) => {
                Some((sender_user.id.0, sender_user.is_bot))
            }
            _ => None,
        };
        super::access::is_passed_on(msg.forward_origin().is_some(), author, |id| {
            super::access::is_owner_chat(&self.vault_path, &self.hq_cfg.relay, id)
        })
    }

    /// What the owner typed in this message, and why it holds more than that, if it does.
    fn words(&self, msg: &teloxide::types::Message, has_files: bool) -> Words {
        let typed = msg.text().or_else(|| msg.caption()).unwrap_or_default();
        if self.passed_on(msg) {
            return Words {
                typed: Some(String::new()),
                outside: Some(crate::relay_common::FORWARDED_SOURCE.to_string()),
            };
        }
        // A quote of someone else's words is untrusted text in the owner's turn.
        let quoted = msg
            .reply_to_message()
            .filter(|reply| reply.text().is_some())
            .and_then(|reply| self.quoted_author(reply).untrusted_input());
        Words {
            typed: Some(typed.to_string()),
            outside: quoted.or_else(|| {
                has_files.then(|| crate::relay_common::UNTRUSTED_FILE_SOURCE.to_string())
            }),
        }
    }

    async fn handle(&self, bot: Bot, msg: teloxide::types::Message) {
        let chat_key = msg.chat.id.0;
        match authorize_chat(
            &self.vault_path,
            &self.hq_cfg.relay,
            chat_key,
            msg.chat.is_private(),
            msg.text().unwrap_or_default(),
        ) {
            ChatGate::Proceed => {}
            ChatGate::Drop => return,
            ChatGate::Paired => {
                let _ = bot
                    .send_message(msg.chat.id, "Paired. This chat is now the owner.")
                    .await;
                return;
            }
            ChatGate::PairingHelp(reply) => {
                let _ = bot
                    .send_message(msg.chat.id, reply)
                    .link_preview_options(super::send::no_link_preview())
                    .await;
                return;
            }
        }
        let Some(media) = self.collect_inbound(&bot, &msg).await else {
            return;
        };
        if media.text.is_empty() {
            tracing::info!(chat_id = chat_key, "telegram: empty message, skipping");
            return;
        }
        let words = self.words(&msg, !media.files.is_empty());
        let raw_text = media.text;
        let text = match msg.reply_to_message() {
            Some(reply) => match reply.text() {
                Some(quoted) => {
                    let name = reply
                        .from
                        .as_ref()
                        .map(|u| u.first_name.as_str())
                        .unwrap_or("someone");
                    let who = self.quoted_author(reply).label(name);
                    crate::relay_common::quote_reply(who, quoted, &raw_text)
                }
                None => raw_text.clone(),
            },
            None => raw_text.clone(),
        };

        let Some(caller) = resolve_caller_context(chat_key, &self.vault_path, &self.hq_cfg) else {
            tracing::warn!(
                chat_id = chat_key,
                "telegram: could not resolve caller context"
            );
            return;
        };
        let caller = Arc::new(caller);
        self.announce_caller(&bot, &msg, &caller).await;

        let text_clean = normalize_command(&text);
        let text_lower = text_clean.to_lowercase();
        if self
            .reply_if_busy(&bot, &msg, &text_clean, &text_lower, &words)
            .await
        {
            return;
        }
        // A forwarded message is something to read, never a command, an approval or a watch.
        if self.passed_on(&msg) {
            let turn = Turn {
                text,
                text_clean,
                images: media.images,
                words,
            };
            self.run_turn(&bot, &msg, caller, turn).await;
            return;
        }
        let cmd_ctx = CommandContext {
            bot: &bot,
            msg: &msg,
            chat_key,
            text_clean: &text_clean,
            text_lower: &text_lower,
            threads: self.threads.clone(),
            hq_cfg: &self.hq_cfg,
        };
        if run_commands(&cmd_ctx).await {
            return;
        }
        // A resume or first watch firing replaces the command text for the rest of the turn.
        let (text, words) = match self
            .registry_step(&bot, &msg, &caller, &text_lower, &text_clean)
            .await
        {
            ControlFlow::Break(()) => return,
            ControlFlow::Continue(Some(prompt)) => {
                let words = words.of_stored(&prompt);
                (prompt, words)
            }
            ControlFlow::Continue(None) => (text, words),
        };
        if self.token_reply(&bot, &msg, &raw_text).await {
            return;
        }
        let turn = Turn {
            text,
            text_clean,
            images: media.images,
            words,
        };
        self.run_turn(&bot, &msg, caller, turn).await;
    }

    /// Text or caption, mirrored to the web UI, with media attached. An album's
    /// later updates only deposit their files and return `None`; the first one
    /// waits for its siblings and answers for all of them.
    async fn collect_inbound(
        &self,
        bot: &Bot,
        msg: &teloxide::types::Message,
    ) -> Option<MediaResult> {
        let raw_text = msg
            .text()
            .or_else(|| msg.caption())
            .unwrap_or_default()
            .to_string();
        tracing::info!(
            chat_id = msg.chat.id.0,
            update_id = ?msg.id,
            text_len = raw_text.len(),
            "telegram: incoming message"
        );
        let passed_on = self.passed_on(msg);
        if !raw_text.trim().is_empty() {
            let mark =
                passed_on.then(|| serde_json::json!({ hq_agent::fold::OUTSIDE_KEY: "Telegram" }));
            self.thread_sync
                .record(&self.place(&msg.chat), "user", &raw_text, mark.as_ref());
        }
        let raw_text = if passed_on {
            crate::relay_common::forwarded_text(&raw_text)
        } else {
            raw_text
        };
        let media = handle_media(bot, msg, raw_text, &self.vault_path, &self.bot_token).await;
        let Some(group) = msg.media_group_id().map(|g| g.to_string()) else {
            return Some(media);
        };
        let first = {
            let mut pending = self.albums.lock().await;
            let parts = pending.entry(group.clone()).or_default();
            parts.push(media);
            parts.len() == 1
        };
        if !first {
            return None;
        }
        tokio::time::sleep(ALBUM_DEBOUNCE).await;
        let parts = self.albums.lock().await.remove(&group).unwrap_or_default();
        Some(merge_album(parts))
    }

    /// Log the caller, record owner presence and react 👀.
    async fn announce_caller(
        &self,
        bot: &Bot,
        msg: &teloxide::types::Message,
        caller: &CallerContext,
    ) {
        let chat_key = msg.chat.id.0;
        tracing::info!(
            chat_id = caller.caller_chat_id,
            caller_name = %caller.display_name,
            "telegram: caller context"
        );
        let detail = format!("chat: {chat_key}");
        write_relay_status(
            &self.vault_path,
            "telegram",
            "connected",
            Some(&detail),
            None,
            Some(crate::relay_health::CONNECTED_FRESH_SECS),
        );
        react(bot, msg, "\u{1F440}").await;
    }

    /// While a turn runs, everything except /cancel is input for that turn, so
    /// no command runs against the busy ChannelState. This is
    /// best-effort; `claim_turn` in `run_turn` is the authoritative check.
    async fn reply_if_busy(
        &self,
        bot: &Bot,
        msg: &teloxide::types::Message,
        text_clean: &str,
        text_lower: &str,
        words: &Words,
    ) -> bool {
        if text_lower == "/cancel"
            || text_lower == "!cancel"
            || crate::chat_commands::is_login_command(text_lower)
        {
            return false;
        }
        let busy = self
            .threads
            .lock()
            .await
            .get(&msg.chat.id.0)
            .and_then(|s| s.busy_reply(text_clean, words.outside.is_some()));
        let Some(reply) = busy else {
            return false;
        };
        let _ = bot
            .send_message(msg.chat.id, reply)
            .link_preview_options(super::send::no_link_preview())
            .await;
        true
    }

    /// `resume`, `watch` and `unwatch`. `Break` when the command was answered;
    /// `Continue(Some(prompt))` when a stored prompt should run as this turn.
    async fn registry_step(
        &self,
        bot: &Bot,
        msg: &teloxide::types::Message,
        caller: &CallerContext,
        text_lower: &str,
        text_clean: &str,
    ) -> ControlFlow<(), Option<String>> {
        let reply = crate::chat_commands::registry_command(
            text_lower,
            text_clean,
            "telegram",
            msg.chat.id.0,
            Some(&caller.identity.user_id),
            || Some(self.db.clone()),
        );
        match reply {
            Some(CommandReply::Done(reply)) => {
                let _ = bot
                    .send_message(msg.chat.id, reply)
                    .link_preview_options(super::send::no_link_preview())
                    .await;
                ControlFlow::Break(())
            }
            Some(CommandReply::Redispatch { ack, prompt }) => {
                let _ = bot.send_message(msg.chat.id, ack).await;
                ControlFlow::Continue(Some(prompt))
            }
            None => ControlFlow::Continue(None),
        }
    }

    /// Email send/skip and value-bus approve/dismiss replies.
    /// Each acts only when its token matches something real; true when answered.
    async fn token_reply(&self, bot: &Bot, msg: &teloxide::types::Message, raw_text: &str) -> bool {
        if let Some((action, token, revision)) = hq_daemon::parse_email_command(raw_text) {
            let resolved =
                hq_daemon::resolve_email_action(&self.vault_path, &token, action, revision).await;
            if let Some(reply) = resolved {
                let _ = bot
                    .send_message(msg.chat.id, reply)
                    .link_preview_options(super::send::no_link_preview())
                    .await;
                return true;
            }
        }
        if let Some((action, token)) = hq_daemon::parse_value_command(raw_text) {
            match hq_daemon::record_engagement(&self.vault_path, &token, action) {
                Ok(true) => {
                    let _ = bot.send_message(msg.chat.id, "Recorded.").await;
                    return true;
                }
                Ok(false) => {}
                Err(e) => tracing::warn!(error = %e, "value-bus: record_engagement failed"),
            }
        }
        false
    }

    /// Claim the chat, run one native HQ turn, release the chat and deliver.
    async fn run_turn(
        &self,
        bot: &Bot,
        msg: &teloxide::types::Message,
        caller: Arc<CallerContext>,
        turn: Turn,
    ) {
        let Turn {
            text,
            text_clean,
            images,
            words,
        } = turn;
        let chat_key = msg.chat.id.0;
        let typing = spawn_typing(bot.clone(), msg.chat.id);
        let placeholder_id = match bot.send_message(msg.chat.id, PLACEHOLDER_TEXT).await {
            Ok(m) => m.id,
            Err(e) => {
                tracing::error!("telegram: failed to send placeholder: {e}");
                typing.abort();
                return;
            }
        };
        let (base_enriched, _matched_skills) = hq_tools::skills::enrich_system_prompt(
            &self.skill_index,
            &self.system_prompt,
            &text,
            None,
            Some(SKILL_HINT_BUDGET),
        );
        let enriched_prompt = format!("{}\n\n{base_enriched}", build_caller_block(&caller));

        let claimed = {
            let mut t = self.threads.lock().await;
            let state = t.entry(chat_key).or_insert_with(ChannelState::new_default);
            let claimed = state.claim_turn(&text_clean, words.outside.is_some());
            if claimed.is_ok() {
                state.stage_turn(&enriched_prompt, &text, images);
            }
            claimed
        };
        if let Err(reply) = claimed {
            typing.abort();
            let _ = bot.delete_message(msg.chat.id, placeholder_id).await;
            let _ = bot
                .send_message(msg.chat.id, reply)
                .link_preview_options(super::send::no_link_preview())
                .await;
            return;
        }

        let mirror =
            crate::native_run::Mirror::new(self.place(&msg.chat), self.thread_sync.clone());
        // Whitespace-only text can survive media handling; there is no task to run.
        let result = if text.trim().is_empty() {
            Err(anyhow::anyhow!("empty task description"))
        } else {
            let threads = self.threads.clone();
            let reply = dispatch_hq(
                &text,
                &enriched_prompt,
                bot,
                msg.chat.id,
                placeholder_id,
                chat_key,
                threads,
                caller,
                mirror.clone(),
                words,
            );
            Ok(reply.await)
        };
        typing.abort();
        self.release_turn(chat_key, &result).await;
        self.deliver_reply(bot, msg, placeholder_id, &mirror, result)
            .await;
    }

    /// Where this chat's messages are kept (see [`chat_place`]).
    fn place(&self, chat: &teloxide::types::Chat) -> ChatPlace {
        chat_place(
            chat,
            super::access::owner_chat_id(&self.vault_path, &self.hq_cfg.relay),
        )
    }

    /// Record the outcome (failures too, see `record_turn_outcome`), free the
    /// single-flight slot and persist. Not panic-safe, like `active_cancel`'s
    /// clear in `dispatch_hq`.
    async fn release_turn(&self, chat_key: i64, result: &Result<String>) {
        let mut t = self.threads.lock().await;
        if let Some(state) = t.get_mut(&chat_key) {
            state.record_turn_outcome(result);
            state.turn_in_flight = false;
            state.pending_steer = None;
            state.save(&self.vault_path, &format!("tg-{chat_key}"));
        }
    }

    async fn deliver_reply(
        &self,
        bot: &Bot,
        msg: &teloxide::types::Message,
        placeholder_id: MessageId,
        mirror: &crate::native_run::Mirror,
        result: Result<String>,
    ) {
        let reply = match result {
            Ok(reply) if reply.is_empty() => {
                let _ = bot
                    .edit_message_text(msg.chat.id, placeholder_id, "No response received.")
                    .await;
                return;
            }
            Ok(reply) => reply,
            Err(e) => {
                tracing::error!(error = %e, "hq harness error");
                let _ = bot
                    .edit_message_text(msg.chat.id, placeholder_id, format!("Error (hq): {e}"))
                    .await;
                return;
            }
        };
        let _ = bot.delete_message(msg.chat.id, placeholder_id).await;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        mirror.record_reply(&reply);
        for (i, chunk) in split_message(&reply, TG_MESSAGE_CHARS).iter().enumerate() {
            let mut req = bot.send_message(msg.chat.id, chunk.as_str());
            if i == 0 {
                req = req.reply_parameters(ReplyParameters::new(msg.id));
            }
            if let Err(e) = req.await {
                tracing::error!("telegram send error: {e}");
            }
        }
        react(bot, msg, "\u{2705}").await;
    }
}

/// Built-in slash commands, in order. True when one of them consumed the message.
async fn run_commands(ctx: &CommandContext<'_>) -> bool {
    handle_cancel(ctx).await.unwrap_or(false)
        || handle_model(ctx).await.unwrap_or(false)
        || handle_backend(ctx).await.unwrap_or(false)
        || handle_permission_pin(ctx).await.unwrap_or(false)
        || handle_help(ctx).await.unwrap_or(false)
        || handle_login(ctx).await.unwrap_or(false)
        || handle_status(ctx).await.unwrap_or(false)
}

async fn react(bot: &Bot, msg: &teloxide::types::Message, emoji: &str) {
    let _ = bot
        .set_message_reaction(msg.chat.id, msg.id)
        .reaction(vec![TgReactionType::Emoji {
            emoji: emoji.to_string(),
        }])
        .await;
}

fn spawn_typing(bot: Bot, chat: teloxide::types::ChatId) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let _ = bot.send_chat_action(chat, ChatAction::Typing).await;
            tokio::time::sleep(TYPING_REFRESH).await;
        }
    })
}

#[cfg(test)]
mod identity_tests {
    use hq_core::identity::RequestIdentity;

    #[test]
    fn telegram_identity_from_chat_id() {
        let id = RequestIdentity::from_telegram(1234567890);
        assert_eq!(id.user_id, "telegram:1234567890");
        assert_eq!(id.session_key, "hq-tg-1234567890"); // gitleaks:allow
        assert_eq!(id.source.label(), "telegram");
        assert_eq!(id.vault_paths, vec!["*"]);
    }
}
