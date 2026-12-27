//! What waits for the owner, for this computer's notices and menu bar. It comes from this
//! computer's own HQ with its web token, or from a paired hub (HQ on the phone) with the sign-in
//! the window itself uses (`hub_session`). A paired hub also says when something changes, on its
//! live socket, so an approval shows here in seconds without asking it again and again. The only
//! write is the owner's Allow or Decline from a notice, sent as `from: "desktop"` so HQ checks it
//! against what this computer's notice may offer. See `docs/security/DESKTOP.md`.

use crate::Desktop;
use crate::hub_read::{HubRead, SignInRefused};
use crate::talk::desk::NoDesk;
use crate::words::word;
use anyhow::{Context, Result, anyhow, bail};
use futures::StreamExt;
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// A socket with nothing on it for this long is opened again: a sleeping phone or a changed
/// network can leave it dead without saying so.
const QUIET_LIMIT: Duration = Duration::from_secs(10 * 60);
/// The waits between tries at the socket, doubling.
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_MOST: Duration = Duration::from_secs(60);
/// How often to look for a sign-in while the window has not given one.
const SIGN_IN_EVERY: Duration = Duration::from_secs(3);
/// The socket messages that mean the pending list may have changed.
const CHANGES: [&str; 3] = [
    "inbox:change",
    "notification:badge_count",
    "notification:resolved",
];

/// What a notice's button answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Allow,
    Decline,
}

impl Answer {
    fn action(self) -> &'static str {
        match self {
            Self::Allow => "approve",
            Self::Decline => "reject",
        }
    }
}

/// One line of the menu bar's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayRow {
    pub id: String,
    /// HQ's general words, never the request's own.
    pub label: String,
}

/// Whether a pending item holds work up until the owner answers: HQ says so (`waiting.blocks`),
/// and an older HQ that does not say has only plain approvals (`reach`).
pub(crate) fn blocks(item: &Value) -> bool {
    item.get("waiting")
        .and_then(|w| w.get("blocks"))
        .and_then(Value::as_bool)
        .unwrap_or_else(|| item.get("reach").is_some_and(Value::is_object))
}

pub(crate) fn pending(item: &Value) -> bool {
    item.get("state").and_then(Value::as_str) == Some("pending")
}

pub(crate) fn silenced(item: &Value) -> bool {
    item.get("silenced")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// What to call `item` on a shared screen: HQ's own general label when it has one, else words for
/// its kind. Never its title or description, which can quote a request or a model.
pub(crate) fn general_label(item: &Value) -> String {
    let own = item
        .get("notice_words")
        .and_then(|w| w.get("label"))
        .and_then(Value::as_str)
        .filter(|l| !l.trim().is_empty());
    if let Some(label) = own {
        return label.to_string();
    }
    let kind = item
        .get("waiting")
        .and_then(|w| w.get("kind"))
        .and_then(Value::as_str);
    word(match kind {
        Some("ask") => "ask_notice_title",
        Some("helper_prompt") => "hub_wait_helper",
        Some("sandbox_grant") => "hub_wait_access",
        Some("desk_cap") => "hub_wait_cap",
        Some("paused_helper") => "hub_wait_paused",
        Some("secret") => "hub_wait_secret",
        Some("sign_in") => "hub_wait_sign_in",
        Some("pairing") => "hub_wait_pairing",
        _ => "hub_wait_request",
    })
}

/// What the menu bar lists: everything that holds work up, in the order HQ sends it.
pub fn tray_rows(inbox: &Value) -> Vec<TrayRow> {
    let Some(items) = inbox.get("notifications").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|i| pending(i) && !silenced(i) && blocks(i))
        .filter_map(|i| {
            Some(TrayRow {
                id: i.get("id").and_then(Value::as_str)?.to_string(),
                label: general_label(i),
            })
        })
        .collect()
}

/// An id HQ made: nothing that could change which route a call reaches.
fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':'))
}

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(CALL_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .context("could not make the HTTP client")
}

/// A POST to HQ with the token, answering its JSON.
async fn post(upstream: SocketAddr, token: &str, path: &str, body: &Value) -> Result<Value> {
    let answer = client()?
        .post(format!("http://{upstream}{path}"))
        .bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(serde_json::to_vec(body)?)
        .send()
        .await
        .context("HQ did not answer")?;
    if answer.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(anyhow::Error::new(SignInRefused));
    }
    if !answer.status().is_success() {
        bail!("HQ answered {}", answer.status());
    }
    let bytes = answer.bytes().await.context("HQ's answer broke off")?;
    serde_json::from_slice(&bytes).context("HQ's answer was not JSON")
}

/// Sends the owner's answer to one waiting approval. `token` must belong to the HQ at `upstream`.
pub async fn send_answer(
    upstream: SocketAddr,
    token: &str,
    item: &str,
    answer: Answer,
) -> Result<()> {
    if !plain_id(item) {
        bail!("that is not an item of HQ's");
    }
    let path = format!("/api/notifications/{item}/action");
    let body = serde_json::json!({ "action": answer.action(), "from": "desktop" });
    let done = post(upstream, token, &path, &body).await?;
    if done.get("success").and_then(Value::as_bool) != Some(true) {
        bail!("HQ did not take the answer");
    }
    Ok(())
}

/// One connection to HQ's live socket. Tells `changed` when it opens and on every message that
/// can mean the pending list moved; returns when the connection ends or goes quiet.
pub async fn listen(
    upstream: SocketAddr,
    token: &str,
    changed: &Notify,
    quiet: Duration,
) -> Result<()> {
    let got = post(upstream, token, "/api/ws-ticket", &serde_json::json!({})).await?;
    let ticket = got
        .get("ticket")
        .and_then(Value::as_str)
        .filter(|t| plain_id(t))
        .ok_or_else(|| anyhow!("HQ gave no ticket"))?;
    let request =
        format!("ws://{upstream}/ws?only=waiting&ticket={ticket}").into_client_request()?;
    let (mut socket, _) =
        tokio::time::timeout(CALL_TIMEOUT, tokio_tungstenite::connect_async(request))
            .await
            .context("HQ's socket did not open")??;
    changed.notify_one();
    while let Ok(Some(message)) = tokio::time::timeout(quiet, socket.next()).await {
        let Message::Text(text) = message? else {
            continue;
        };
        let kind = serde_json::from_str::<Value>(&text).ok();
        let kind = kind.as_ref().and_then(|v| v.get("type")?.as_str());
        if kind.is_some_and(|k| CHANGES.contains(&k)) {
            changed.notify_one();
        }
    }
    Ok(())
}

impl Desktop {
    /// Whether HQ runs on a paired hub, so what waits comes from there.
    pub fn waits_on_a_hub(&self) -> bool {
        self.hub_target().is_some()
    }

    /// The hub and the sign-in to use with it now, if both may be used.
    fn hub_sign_in(&self) -> Result<Option<(SocketAddr, String)>> {
        let Some((upstream, may)) = self.hub_target() else {
            return Ok(None);
        };
        if !may {
            bail!("another program holds the hub's port, so the sign-in is not sent there");
        }
        let token = self
            .hub_session()
            .token()
            .context("the window has not signed in to the hub yet")?;
        Ok(Some((upstream, token)))
    }

    fn drop_refused<T>(&self, token: &str, result: Result<T>) -> Result<T> {
        if let Err(e) = &result
            && e.is::<SignInRefused>()
        {
            self.hub_session().forget(token);
        }
        result
    }

    /// The HQ a talk is with, and the sign-in for it.
    pub(crate) async fn talk_hub(&self) -> Result<(SocketAddr, String), NoDesk> {
        match self.hub_sign_in() {
            Ok(Some(hub)) => Ok(hub),
            Err(_) => Err(NoDesk::SignIn),
            Ok(None) => match self.own_hq().await {
                Ok((upstream, token)) => Ok((upstream, token.to_string())),
                Err(_) => Err(NoDesk::NoHq),
            },
        }
    }

    /// What is pending for the owner now, as HQ lists it.
    pub async fn waiting_list(&self) -> Result<Value> {
        match self.hub_sign_in()? {
            Some((upstream, token)) => {
                let got = crate::hub_read::read(upstream, &token, &HubRead::Pending).await;
                self.drop_refused(&token, got)
            }
            None => self.hub_read(&HubRead::Pending).await,
        }
    }

    /// The owner's press of a notice's button.
    pub async fn answer_waiting(&self, item: &str, answer: Answer) -> Result<()> {
        match self.hub_sign_in()? {
            Some((upstream, token)) => {
                let sent = send_answer(upstream, &token, item, answer).await;
                self.drop_refused(&token, sent)
            }
            None => {
                let (upstream, token) = self.own_hq().await?;
                send_answer(upstream, token, item, answer).await
            }
        }
    }

    /// Keeps a socket to the paired hub for as long as the app runs, telling `changed` when what
    /// waits may have moved. Returns at once when HQ is this computer's own.
    pub async fn follow_hub(self: Arc<Self>, changed: Arc<Notify>) {
        if !self.waits_on_a_hub() {
            return;
        }
        let mut retry = RETRY_FIRST;
        loop {
            let Ok(Some((upstream, token))) = self.hub_sign_in() else {
                tokio::time::sleep(SIGN_IN_EVERY).await;
                continue;
            };
            let opened = Instant::now();
            let ran = listen(upstream, &token, &changed, QUIET_LIMIT).await;
            if let Err(e) = self.drop_refused(&token, ran) {
                tracing::debug!("the hub's live socket ended: {e:#}");
            }
            if opened.elapsed() > RETRY_MOST {
                retry = RETRY_FIRST;
            }
            tokio::time::sleep(retry).await;
            retry = (retry * 2).min(RETRY_MOST);
        }
    }
}

#[cfg(test)]
mod tests;
