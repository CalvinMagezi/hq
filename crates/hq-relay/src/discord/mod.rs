//! Discord relay: serenity bot with slash commands and native HQ dispatch.

use anyhow::{Context, Result};
use hq_db::Database;
use hq_vault::VaultClient;
use serenity::async_trait;
use serenity::builder::{
    CreateCommand, CreateCommandOption, CreateEmbed, CreateMessage, EditMessage,
};
use serenity::model::application::{Command, CommandOptionType, Interaction};
use serenity::model::prelude::*;
use serenity::prelude::*;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Mutex as TokioMutex;
use tracing::info;

use crate::relay_common::*;
use crate::relay_health::HEARTBEAT_SECS;
use crate::relay_supervisor::{Relay, Standing, TaskGuard, keep_running};

mod auth;
mod buttons;
mod dispatch;
mod media;
mod message;

use crate::session_runner::strip_loaded_soul;
use auth::*;
pub use buttons::build_status_embed;
use buttons::*;
use dispatch::*;
pub use media::format_attachment_descriptor;
use media::*;
use message::*;

// ─── Handler ─────────────────────────────────────────────────

struct Handler {
    system_prompt: String,
    threads: Arc<TokioMutex<HashMap<u64, ChannelState>>>,
    skill_index: Arc<hq_tools::skills::SkillHintIndex>,
    vault_path: std::path::PathBuf,
    /// Gates both human chat messages and approval-button clicks. Empty means
    /// unrestricted — see `RelayConfig::discord_allowed_user_ids`. Never applied
    /// to bot-authored messages (those are mention-gated separately).
    discord_allowed_user_ids: Vec<u64>,
    /// Shared thread-store recorder: mirrors every inbound/outbound message
    /// into `chat_threads`/`chat_messages` and (if wired) broadcasts a live
    /// event so the Web UI's unified inbox can follow along.
    thread_sync: crate::thread_sync::ThreadSync,
    /// Told when Discord accepts the bot, so the status and the owner's inbox stay true.
    standing: Arc<Standing>,
}

/// Where a Discord chat's messages are kept. A direct message reaches HQ only from an authorized
/// owner, so a DM appends to the main
/// thread. A guild channel, the owner's mentions there included, keeps a thread of its own: other
/// people write in it.
pub(super) fn chat_place(
    msg: &Message,
    channel: u64,
    title: &str,
) -> crate::thread_sync::ChatPlace {
    crate::thread_sync::ChatPlace {
        platform: "discord",
        external_id: channel.to_string(),
        title: title.to_string(),
        main: msg.guild_id.is_none(),
    }
}

/// A short human-readable label for a Discord conversation, used as the Web
/// UI thread title. No extra network/cache lookups — just what's already on
/// the message.
fn discord_thread_title(msg: &Message, is_dm: bool) -> String {
    if is_dm {
        format!("Discord DM: {}", msg.author.name)
    } else {
        format!("Discord: #{}", msg.channel_id.get())
    }
}

impl Handler {
    fn make_help_text() -> String {
        [
            "**HQ Bot Commands**",
            "",
            "`!model` — List the backend chain; `!model <name>` switches primary (backend name or model id)",
            "`!status` — Show the current model and message count",
            "`resume <id>` — Rerun an interrupted background turn (bare `resume` lists them)",
            "`/watch <minutes> [for <hours>h] <prompt>` — Recurring check that keeps you posted",
            "`/unwatch <id>` — Stop a running watch",
            "`!login`: your web login link, in a direct message only (`/login` replies so only you see it)",
            "`!help` — Show this help",
            "",
            "**Slash commands:** `/model`, `/status`, `/login`, `/help`",
        ]
        .join("\n")
    }
}

// ─── Event handler ───────────────────────────────────────────

#[async_trait]
impl EventHandler for Handler {
    async fn message(&self, ctx: serenity::prelude::Context, msg: Message) {
        let bot_id = ctx.cache.current_user().id;
        if try_pair_dm(
            &self.vault_path,
            msg.author.id.get(),
            msg.guild_id.is_none(),
            !msg.author.bot,
            &self.discord_allowed_user_ids,
            &msg.content,
            hq_core::pairing::now_secs(),
        ) {
            let _ = msg.reply(&ctx.http, "Paired. You are now the owner.").await;
            return;
        }
        if !self.authorized(&msg, bot_id).await {
            return;
        }
        let Some(text) = inbound_text(&msg, bot_id) else {
            return;
        };
        let words = self.words(&msg, bot_id).await;
        let effective_channel_id = msg.channel_id.get();
        let effective_channel = ChannelId::new(effective_channel_id);

        let title = discord_thread_title(&msg, msg.guild_id.is_none());
        let place = chat_place(&msg, effective_channel_id, &title);
        let sent = with_descriptors(&text, &msg.attachments);
        self.thread_sync.record(&place, "user", &sent, None);
        self.record_presence(effective_channel_id).await;

        // Commands go by the words alone; the turn gets the files too.
        let lower = text.to_lowercase();
        if self
            .reply_if_busy(&ctx, &msg, effective_channel, &text, &words)
            .await
        {
            return;
        }
        if self
            .bang_command(&ctx, &msg, effective_channel, &text, &lower)
            .await
        {
            return;
        }
        // A resume or first watch firing replaces the command text for the rest of the turn.
        let replaced = match self
            .registry_step(&ctx, &msg, effective_channel, &text, &lower)
            .await
        {
            std::ops::ControlFlow::Break(()) => return,
            std::ops::ControlFlow::Continue(prompt) => prompt,
        };
        let (content, images, words) = match replaced {
            Some(prompt) => {
                let words = words.of_stored(&prompt);
                (prompt, Vec::new(), words)
            }
            None if msg.attachments.is_empty() => (text, Vec::new(), words),
            None => {
                // Reading a scan can take a while, so show that something is happening.
                let _ = effective_channel.broadcast_typing(&ctx.http).await;
                let read = read_attachments(&msg.attachments, &self.vault_path).await;
                let content = read.prompt(&text);
                let images =
                    read.images
                        .into_iter()
                        .map(|(path, mime)| hq_core::types::ImageAttachment {
                            path,
                            mime_type: mime.to_string(),
                        });
                (content, images.collect(), words)
            }
        };
        let turn = message::Turn {
            content,
            images,
            title,
            words,
        };
        self.run_turn(&ctx, &msg, effective_channel, turn).await;
    }

    async fn interaction_create(&self, ctx: serenity::prelude::Context, interaction: Interaction) {
        match interaction {
            Interaction::Command(cmd) => self.slash_command(&ctx, cmd).await,
            Interaction::Component(comp) => self.button(&ctx, comp).await,
            _ => {}
        }
    }

    async fn ready(&self, ctx: serenity::prelude::Context, ready: Ready) {
        info!(
            user = %ready.user.name,
            guilds = ready.guilds.len(),
            "discord: connected"
        );

        // FR-006b: the allowlisted id is otherwise just a number — resolve
        // and log its username at startup so the operator can eyeball whether it's
        // actually his own account without extra tooling. Confirming that is
        // still a manual step; this only makes it cheap to do.
        for uid in &self.discord_allowed_user_ids {
            match serenity::model::id::UserId::new(*uid)
                .to_user(&ctx.http)
                .await
            {
                Ok(user) => {
                    info!(user_id = uid, username = %user.name, "discord: authorized owner")
                }
                Err(e) => tracing::warn!(
                    user_id = uid,
                    error = %e,
                    "discord: could not resolve authorized owner id — is it valid?"
                ),
            }
        }
        self.standing.up();

        let commands = vec![
            CreateCommand::new("model")
                .description("Show or switch the backend/model chain (bare lists choices)")
                .add_option(CreateCommandOption::new(
                    CommandOptionType::String,
                    "name",
                    "Backend name or model id — omit to list available choices",
                )),
            CreateCommand::new("status").description("Show the current model and message count"),
            CreateCommand::new("login")
                .description("Get your web login link (direct message only, only you see it)"),
            CreateCommand::new("help").description("Show available commands"),
        ];

        match Command::set_global_commands(&ctx.http, commands).await {
            Ok(cmds) => info!(count = cmds.len(), "discord: registered slash commands"),
            Err(e) => tracing::error!("discord: failed to register slash commands: {e}"),
        }
    }
}

// ─── Public entry point ──────────────────────────────────────

const DISCORD: Relay = Relay {
    key: "discord",
    name: "Discord",
    source: "discord-relay",
};

/// Runs the Discord relay for as long as HQ runs. The library reconnects by itself when the
/// network goes; it ends when Discord refuses the bot, and is then started again after a growing
/// wait.
pub async fn run_discord_relay(
    token: &str,
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    discord_allowed_user_ids: Vec<u64>,
    thread_events: Option<tokio::sync::broadcast::Sender<String>>,
) -> Result<()> {
    let vault_path = vault.vault_path().to_path_buf();
    let standing = Arc::new(Standing::new(DISCORD, vault_path, db.clone(), token));
    let (token, tells) = (token.to_string(), standing.clone());
    keep_running(standing, move || {
        let (token, vault, db, owners, events, standing) = (
            token.clone(),
            vault.clone(),
            db.clone(),
            discord_allowed_user_ids.clone(),
            thread_events.clone(),
            tells.clone(),
        );
        async move { run_once(&token, vault, db, owners, events, standing).await }
    })
    .await;
    Ok(())
}

/// One run of the bot, from connecting to the end of the connection.
async fn run_once(
    token: &str,
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    discord_allowed_user_ids: Vec<u64>,
    thread_events: Option<tokio::sync::broadcast::Sender<String>>,
    standing: Arc<Standing>,
) -> Result<()> {
    let system_prompt = load_system_prompt_with_env(&vault);
    info!(
        prompt_len = system_prompt.len(),
        "discord: loaded system prompt"
    );

    let skills_dir = hq_core::skills_dir(vault.vault_path());
    let skill_index = Arc::new(hq_tools::skills::SkillHintIndex::build(&skills_dir));

    let intents = GatewayIntents::GUILD_MESSAGES
        | GatewayIntents::DIRECT_MESSAGES
        | GatewayIntents::MESSAGE_CONTENT;

    // Restore persisted channel states from disk
    let restored = ChannelState::restore_all::<u64>(vault.vault_path(), "dc-");
    if !restored.is_empty() {
        info!(count = restored.len(), "discord: restored channel states");
    }

    let threads: Arc<TokioMutex<HashMap<u64, ChannelState>>> = Arc::new(TokioMutex::new(restored));

    if discord_allowed_user_ids.is_empty() && !discord_auth_owner_path(vault.vault_path()).exists()
    {
        tracing::warn!(
            "discord: no owner configured, so every message is refused. Set \
             relay.discord_allowed_user_ids, or run `hq pair --platform discord` and DM the \
             bot `!pair <code>`."
        );
    }

    let handler = Handler {
        system_prompt: system_prompt.clone(),
        threads: Arc::clone(&threads),
        vault_path: vault.vault_path().to_path_buf(),
        skill_index,
        discord_allowed_user_ids,
        thread_sync: crate::thread_sync::ThreadSync::new(db.clone(), thread_events.clone()),
        standing: standing.clone(),
    };

    let mut client = Client::builder(token, intents)
        .event_handler(handler)
        .await
        .context("failed to create Discord client")?;

    // Share the client's Http so rate-limit state is not split across two instances.
    let vault_arc = Arc::new(vault.vault_path().to_path_buf());
    let _ = std::fs::create_dir_all(vault.vault_path().join("_mailboxes/relay"));

    let mut tasks = TaskGuard::default();
    // Watch scheduler: re-dispatches due recurring watch turns (kind='watch')
    // through the shared native-hq path so each firing detaches and delivers
    // like a normal turn. Restart-safe by construction: due watches fire on
    // the first poll after startup.
    {
        let sched_db = db.clone();
        let sender_http = Arc::clone(&client.http);
        let file_http = Arc::clone(&client.http);
        let surface = crate::watch_scheduler::WatchSurface {
            platform: "discord",
            threads: Arc::clone(&threads),
            system_prompt: Arc::new(system_prompt.clone()),
            progress_chars: DC_PROGRESS_CHARS,
            identity: hq_core::identity::RequestIdentity::from_discord,
            sender: Arc::new(move |channel: u64| {
                dc_sender(sender_http.clone(), ChannelId::new(channel))
            }),
            files: Some(Arc::new(move |channel: u64| {
                dc_file_target(file_http.clone(), ChannelId::new(channel))
            })),
            // Only the owner's allowed users reach the Discord relay, so every chat is the owner's.
            owner_chat: Arc::new(|_| true),
        };
        tasks.add(tokio::spawn(
            crate::subagent_followup::run_subagent_followups(surface.clone(), sched_db.clone()),
        ));
        let (dispatch, notify) = crate::watch_scheduler::watch_callbacks(surface);
        tasks.add(tokio::spawn(crate::watch_scheduler::run_watch_scheduler(
            sched_db,
            "discord",
            std::time::Duration::from_secs(crate::watch_scheduler::DEFAULT_POLL_SECS),
            dispatch,
            notify,
        )));
        info!("discord: watch scheduler spawned");
    }

    tasks.add(tokio::spawn(crate::relay_common::run_mailbox_drain(
        vault_arc,
    )));

    // Whatever the last run left in the status file is not true yet.
    standing.down("connecting to Discord");
    let shards = client.shard_manager.runners.clone();
    tasks.add(tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(HEARTBEAT_SECS)).await;
            // What the library already knows, so this costs no traffic.
            let shards = shards.lock().await;
            let connected = shards
                .values()
                .any(|s| s.stage == serenity::gateway::ConnectionStage::Connected);
            drop(shards);
            if connected {
                standing.up();
            } else {
                standing.down("could not reach Discord");
            }
        }
    }));

    info!("discord: connecting to gateway...");
    client.start().await.context("Discord client error")
}
