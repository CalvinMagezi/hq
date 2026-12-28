//! Every five minutes: asks each computer for meetings the owner took notes of with the Chrome
//! extension's "Take notes" button, and files them (`hq_tools::intake::captions`). Pressing the
//! button is the consent, so there is nothing to switch on. A computer that is asleep, or runs an
//! older host, is simply asked again later.
//!
//! The pass runs on its own: asking each computer in turn and drafting a long meeting's minutes
//! outlasts the daemon's task timeout, which would cut the pass off every time.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use hq_core::config::{BackgroundWork, HqConfig, resolve_session_model};
use hq_core::types::{ChatMessage, MessageRole};
use hq_db::Database;
use hq_llm::{LlmProvider, provider::ChatRequest, router::LlmRouter};
use hq_tools::agent_host::{self, Host, HostBackend};
use hq_tools::intake::Router;
use hq_tools::intake::captions::{Computer, Minutes, pass};
use hq_vault::VaultClient;
use serde_json::Value;
use tracing::{debug, info, warn};

/// Room for a long meeting's minutes, and for a model that thinks before it answers.
const MAX_REPLY_TOKENS: u32 = 8_000;
const MODEL_TIMEOUT: Duration = Duration::from_secs(180);

static RUNNING: AtomicBool = AtomicBool::new(false);

struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

struct Remote(Host);

#[async_trait]
impl Computer for Remote {
    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let (host, method) = (self.0.clone(), method.to_string());
        Ok(tokio::task::spawn_blocking(move || host.browser(&method, &params)).await??)
    }
}

/// Drafts with the model the owner chats with (the `background` backend first, when one is set),
/// so a transcript goes nowhere their conversations do not.
struct Model<'a>(&'a HqConfig);

#[async_trait]
impl Minutes for Model<'_> {
    async fn ask(&self, system: &str, user: String) -> Result<String> {
        let message = |role, content: String| ChatMessage {
            image_parts: Vec::new(),
            role,
            content,
            tool_calls: vec![],
            tool_call_id: None,
            reasoning_content: None,
        };
        // No tools: whatever was said in the call, the worst it can do is bad minutes.
        let request = ChatRequest {
            model: if self.0.local_only {
                "fast".to_string()
            } else {
                resolve_session_model(self.0)
            },
            messages: vec![
                message(MessageRole::System, system.to_string()),
                message(MessageRole::User, user),
            ],
            tools: Vec::new(),
            max_tokens: Some(MAX_REPLY_TOKENS),
            ..Default::default()
        };
        let router = LlmRouter::from_env_for(Some(BackgroundWork::Background));
        let call = hq_llm::with_origin(hq_llm::origin::BACKGROUND, router.chat(&request));
        let reply = tokio::time::timeout(MODEL_TIMEOUT, call)
            .await
            .map_err(|_| anyhow!("the model took too long"))?
            .context("the model call failed")?;
        Ok(reply.message.content)
    }

    fn is_local(&self) -> bool {
        self.0.local_only
    }
}

pub async fn run_meet_captions(vault_path: &Path, db: &Database, config: &HqConfig) -> Result<()> {
    if RUNNING.swap(true, Ordering::SeqCst) {
        debug!("meet-captions: the previous pass is still running");
        return Ok(());
    }
    let guard = Running;
    let vault_path: PathBuf = vault_path.to_path_buf();
    let db = db.clone();
    let config = config.clone();
    tokio::spawn(async move {
        let _guard = guard;
        if let Err(e) = collect(&vault_path, &db, &config).await {
            warn!("meet-captions: pass failed: {e:#}");
        }
    });
    Ok(())
}

/// Each gate call and the model call have their own limits, so the pass needs none.
async fn collect(vault_path: &Path, db: &Database, config: &HqConfig) -> Result<()> {
    let router = Router::new(
        Arc::new(db.clone()),
        Arc::new(VaultClient::new(vault_path.to_path_buf())?),
    );
    let names = super::meeting_notes::owner_names(config);
    for host in agent_host::all_hosts()? {
        let name = host.name().to_string();
        let computer = Remote(host);
        match pass(
            &router,
            &computer,
            &Model(config),
            &names,
            chrono::Utc::now(),
        )
        .await
        {
            Ok(report) if report.landed + report.waiting > 0 => info!(
                computer = %name,
                landed = report.landed,
                proposed = report.proposed,
                waiting = report.waiting,
                "meet-captions: filed"
            ),
            Ok(_) => {}
            Err(e) => debug!(computer = %name, "meet-captions: not asked: {e:#}"),
        }
    }
    Ok(())
}
