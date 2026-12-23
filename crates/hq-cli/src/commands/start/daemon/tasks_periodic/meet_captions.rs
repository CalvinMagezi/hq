//! Every five minutes: asks each computer for meetings the owner took notes of with the Chrome
//! extension's "Take notes" button, and files them (`hq_tools::intake::captions`). Pressing the
//! button is the consent, so there is nothing to switch on. A computer that is asleep, or runs an
//! older host, is simply asked again later.

use std::path::Path;
use std::sync::Arc;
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
use tracing::{debug, info};

const MAX_REPLY_TOKENS: u32 = 2_000;
const MODEL_TIMEOUT: Duration = Duration::from_secs(180);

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
