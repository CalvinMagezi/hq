//! Connecting a tool that has an MCP server (Notion, Linear and their like) from the Lockbox screen
//! (`docs/security/LOCKBOX.md`). The owner begins it here, signs in at the tool, and the browser
//! comes back to `/connect/return`. As with Google, that page carries no credential and does nothing
//! for a sign-in the owner did not begin. The sign-in goes into the Lockbox and the tool into the
//! settings (`remote_mcp`), under the same name.

use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hq_core::config::HqConfig;
use hq_lockbox::Lockbox;
use hq_lockbox::oauth::Returned;
use hq_tools::config_edit::{
    SignedInServer, check_server_name, check_signed_in, drop_signed_in, put_signed_in,
};
use hq_tools::github::app::message_page;
use hq_tools_web::remote_mcp::sign_in::{Begun, Flows, RETURN_PATH, Tool, server_of};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

use crate::WsState;
use crate::error::ApiError;
use crate::github_connect_api::page;
use crate::google_connect_api::{base, finished};
use crate::lockbox_api::{Chosen, Owner, add_callers, api_error, checked, picture};
use crate::lockbox_picks::PICKS;
use crate::secrets_api::require_owner;

static FLOWS: LazyLock<Flows> = LazyLock::new(Flows::default);

const MAX_NAME: usize = 32;

/// Tools whose address the owner need not look up, from each one's own documentation (December 2026).
const KNOWN: &[(&str, &str)] = &[
    ("Notion", "https://mcp.notion.com/mcp"),
    ("Linear", "https://mcp.linear.app/mcp"),
    ("Todoist", "https://ai.todoist.net/mcp"),
    ("Supabase", "https://mcp.supabase.com/mcp"),
    ("Canva", "https://mcp.canva.com/mcp"),
    ("Trello", "https://mcp.trello.com/v1"),
];

pub(crate) fn known_tools() -> Vec<Value> {
    KNOWN
        .iter()
        .map(|(label, url)| json!({"label": label, "url": url}))
        .collect()
}

pub(crate) fn routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route("/api/lockbox/tools/connect", post(connect))
        .route("/api/lockbox/tools/finish", post(finish))
        .route(RETURN_PATH, get(returned))
}

fn settings() -> PathBuf {
    HqConfig::config_file_path()
}

/// Takes the tool of a removed sign-in out of the settings. The sign-in itself is gone by now, so a
/// failure leaves an entry that opens nothing.
pub(crate) fn forget(item: &str) {
    if let Err(e) = drop_signed_in(&settings(), item) {
        tracing::warn!(error = %e, item, "the settings still name a tool whose sign-in was removed");
    }
}

#[derive(Deserialize)]
struct ConnectBody {
    /// The sign-in to renew. Empty for a new one.
    #[serde(default)]
    again: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    client_secret: String,
    #[serde(default)]
    on_its_own: bool,
    /// How far each caller may go with it once it is connected.
    #[serde(default)]
    agents: Vec<Chosen>,
}

impl Drop for ConnectBody {
    fn drop(&mut self) {
        self.client_secret.zeroize();
    }
}

/// What the owner calls it, as a word tools can start with: "My Notion" gives `my_notion`.
fn name_from(label: &str) -> String {
    let words: Vec<String> = label
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect();
    let name: String = words.join("_").chars().take(MAX_NAME).collect();
    name.trim_end_matches('_').to_string()
}

fn tool_of(lockbox: &Lockbox, body: &ConnectBody) -> anyhow::Result<Tool> {
    if !body.again.is_empty() {
        // Still as the owner set it.
        let on_its_own = HqConfig::load()?
            .remote_mcp
            .iter()
            .find(|s| s.name == body.again)
            .is_none_or(|s| !s.live_user_turn_only);
        return Ok(Tool {
            name: body.again.clone(),
            label: lockbox.meta(&body.again)?.label,
            url: server_of(lockbox, &body.again)?,
            client: None,
            on_its_own,
        });
    }
    let label = body.label.trim().to_string();
    let name = name_from(&label);
    if name.is_empty() {
        anyhow::bail!("give it a name with letters a to z");
    }
    check_server_name(&name)?;
    let typed = body.url.trim();
    let whole = if typed.contains("://") {
        typed.to_string()
    } else {
        format!("https://{typed}")
    };
    let url = Url::parse(&whole)
        .map_err(|_| anyhow::anyhow!("the address looks like https://mcp.example.com/mcp"))?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        anyhow::bail!("the address is only the tool's own, with no account in it");
    }
    let id = body.client_id.trim();
    Ok(Tool {
        name,
        label,
        url,
        client: (!id.is_empty()).then(|| {
            let secret = Zeroizing::new(body.client_secret.trim().to_string());
            (id.to_string(), secret)
        }),
        on_its_own: body.on_its_own,
    })
}

fn entry(tool: &Tool, signed_in: bool) -> SignedInServer<'_> {
    SignedInServer {
        name: &tool.name,
        url: tool.url.as_str(),
        item: signed_in.then_some(tool.name.as_str()),
        on_its_own: tool.on_its_own,
    }
}

/// The address to open; none when the tool wanted no sign-in and is connected.
async fn begin(
    lockbox: &Lockbox,
    body: &ConnectBody,
    base: &str,
) -> anyhow::Result<Option<String>> {
    let tool = tool_of(lockbox, body)?;
    check_signed_in(&settings(), &entry(&tool, true))?;
    let name = tool.name.clone();
    match FLOWS.begin(lockbox, tool, base).await? {
        Begun::SignIn(url) => {
            PICKS.wait(&name, &body.agents);
            Ok(Some(url))
        }
        Begun::Open(tool) => {
            put_signed_in(&settings(), &entry(&tool, false))?;
            Ok(None)
        }
    }
}

async fn done(lockbox: &Lockbox, back: &Returned) -> anyhow::Result<Tool> {
    let tool = FLOWS.finish(lockbox, back).await?;
    put_signed_in(&settings(), &entry(&tool, true))?;
    PICKS.give(lockbox, &tool.name)?;
    Ok(tool)
}

async fn connect(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    // Text and not `Json`, whose error could quote a piece of what was typed into a log.
    body: String,
) -> Response {
    let body = Zeroizing::new(body);
    if let Some(refused) = require_owner(&state, &headers, who.as_ref().map(|e| &e.0)).await {
        return refused;
    }
    let Ok(body) = serde_json::from_str::<ConnectBody>(&body) else {
        return ApiError::Unprocessable("this form was not understood".into()).into_response();
    };
    let lockbox = match hq_lockbox::installed() {
        Ok(b) => b,
        Err(e) => return api_error(e).into_response(),
    };
    if let Err(e) = checked(&state.db, &body.agents) {
        return api_error(e).into_response();
    }
    match begin(&lockbox, &body, &base(&state, &headers)).await {
        Ok(url) => Json(json!({"url": url})).into_response(),
        Err(e) => ApiError::Unprocessable(e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct FinishBody {
    address: String,
}

async fn finish(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    who: Owner,
    Json(body): Json<FinishBody>,
) -> Response {
    if let Some(refused) = require_owner(&state, &headers, who.as_ref().map(|e| &e.0)).await {
        return refused;
    }
    let lockbox = match hq_lockbox::installed() {
        Ok(b) => b,
        Err(e) => return api_error(e).into_response(),
    };
    let end = async { done(&lockbox, &Returned::read(&body.address)?).await };
    match end.await {
        Ok(_) => {
            let mut now = picture(&lockbox);
            add_callers(&state.db, &lockbox, &mut now);
            Json(now).into_response()
        }
        Err(e) => ApiError::Unprocessable(e.to_string()).into_response(),
    }
}

async fn returned(headers: HeaderMap, Query(back): Query<Returned>) -> Response {
    let end = async { done(&*hq_lockbox::installed()?, &back).await };
    match end.await {
        Ok(tool) => {
            let words = format!("HQ can use {} now. Go back to HQ.", tool.label);
            finished(&headers, &format!("{} is connected", tool.label), &words)
        }
        Err(e) => page(
            StatusCode::FORBIDDEN,
            message_page("The tool is not connected", &e.to_string()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_made_from_what_the_owner_calls_it() {
        for (label, name) in [
            ("Notion", "notion"),
            ("My Notion, work", "my_notion_work"),
            ("  Böser Käse ", "b_ser_k_se"),
            ("日本", ""),
        ] {
            assert_eq!(name_from(label), name);
        }
        assert!(name_from(&"long word ".repeat(9)).len() <= MAX_NAME);
        for (label, url) in KNOWN {
            assert!(check_server_name(&name_from(label)).is_ok());
            assert!(url.starts_with("https://"));
        }
    }
}
