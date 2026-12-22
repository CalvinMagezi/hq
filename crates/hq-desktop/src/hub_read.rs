//! What the native window reads from this machine's own HQ: a closed list of GET routes, sent to
//! the local web server with this machine's web token, and only once that server has proved it
//! holds the token. Never a path the page chooses, never a write by the page, and no page command
//! reaches a paired hub. The app's own notices read what waits on a paired hub and send the
//! owner's Allow or Decline there (`crate::waiting`). See `docs/security/DESKTOP.md`, section
//! "Reading HQ from the window".

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::net::SocketAddr;
use std::time::Duration;

/// What a read answers: HQ's own JSON, passed to the page as it came.
pub type Json = serde_json::Value;

const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// A larger answer is refused instead of held in memory: every route here lists a page of rows.
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

/// A desk question can take a whole model turn, so it waits far longer than a read.
const ASK_TIMEOUT: Duration = Duration::from_secs(90);
/// The most a question, a screen and a label may add up to; the server trims the screen further.
const MAX_ASK_REQUEST_BYTES: usize = 64 * 1024;
/// The one route the window may write to.
const ASK_PATH: &str = "/api/desks/ask";

/// One read the window may ask for. The page names it; the path is decided here.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HubRead {
    /// Everything waiting in Sign-off.
    Inbox,
    /// What waits for the owner now (pending items only, at most fifty): what the desktop's notices look at.
    Pending,
    /// The harness sessions (desks) HQ knows about.
    Desks,
    /// Spend so far per desk, and each desk's cap.
    DeskSpend,
    /// What happened since a moment, for the shift report. Seconds since the epoch.
    Shift { since: i64 },
    /// The machines HQ can run desks on, and whether each is awake.
    Hosts,
}

impl HubRead {
    /// The path on HQ's web server. Every one is a GET.
    pub fn path(&self) -> String {
        match self {
            HubRead::Inbox => "/api/notifications".into(),
            HubRead::Pending => "/api/notifications?state=pending&limit=50".into(),
            HubRead::Desks => "/api/harness-sessions".into(),
            HubRead::DeskSpend => "/api/harness-sessions/spend".into(),
            HubRead::Shift { since } => {
                format!("/api/verification/briefing?since={}", utc_text(*since))
            }
            HubRead::Hosts => "/api/workbench/hosts".into(),
        }
    }
}

/// The briefing takes a UTC time as text (`hq_db::tasks::normalize_since`), not epoch seconds. A time
/// chrono cannot hold falls back to the epoch, which only widens the report.
fn utc_text(secs: i64) -> String {
    chrono::DateTime::from_timestamp(secs, 0)
        .unwrap_or_default()
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

/// HQ answered 401: the token is no longer good.
#[derive(Debug, thiserror::Error)]
#[error("HQ answered 401: it refused the sign-in")]
pub struct SignInRefused;

/// Reads one route. `token` must already be proven to belong to the server at `upstream`.
pub async fn read(upstream: SocketAddr, token: &str, what: &HubRead) -> Result<serde_json::Value> {
    let client = reqwest::Client::builder()
        .timeout(READ_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .context("could not make the HTTP client")?;
    let url = format!("http://{upstream}{}", what.path());
    let mut answer = client
        .get(&url)
        .bearer_auth(token)
        .send()
        .await
        .context("HQ did not answer")?;
    if answer.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(anyhow::Error::new(SignInRefused));
    }
    if !answer.status().is_success() {
        bail!("HQ answered {} for {}", answer.status(), what.path());
    }
    let mut body = Vec::new();
    while let Some(chunk) = answer.chunk().await.context("HQ's answer broke off")? {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            bail!("HQ's answer for {} was too large", what.path());
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).context("HQ's answer was not JSON")
}

/// Asks HQ one question about a desk, with the desk's visible text. The only write the window
/// makes: it goes to [`ASK_PATH`] and nowhere else, and HQ never types anything into the desk.
/// `token` must already be proven to belong to the server at `upstream`.
pub async fn ask(
    upstream: SocketAddr,
    token: &str,
    question: &str,
    screen: &str,
    label: &str,
) -> Result<String> {
    let body = serde_json::to_vec(&serde_json::json!({
        "question": question, "screen": screen, "label": label,
    }))?;
    if body.len() > MAX_ASK_REQUEST_BYTES {
        bail!("that question and screen are too large to send");
    }
    let client = reqwest::Client::builder()
        .timeout(ASK_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .context("could not make the HTTP client")?;
    let mut answer = client
        .post(format!("http://{upstream}{ASK_PATH}"))
        .bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .context("HQ did not answer")?;
    let status = answer.status();
    let mut bytes = Vec::new();
    while let Some(chunk) = answer.chunk().await.context("HQ's answer broke off")? {
        if bytes.len() + chunk.len() > MAX_BODY_BYTES {
            bail!("HQ's answer was too large");
        }
        bytes.extend_from_slice(&chunk);
    }
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    if !status.is_success() {
        let why = json["error"].as_str().unwrap_or("it could not answer");
        bail!("HQ answered {status}: {why}");
    }
    json["answer"]
        .as_str()
        .map(str::to_string)
        .context("HQ's answer had no text")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_names_a_read_and_never_a_path() {
        let shift: HubRead =
            serde_json::from_str(r#"{"kind":"shift","since":1700000000}"#).unwrap();
        assert_eq!(
            shift.path(),
            "/api/verification/briefing?since=2023-11-14T22:13:20Z"
        );
        assert_eq!(HubRead::Hosts.path(), "/api/workbench/hosts");
        assert!(
            serde_json::from_str::<HubRead>(r#"{"kind":"path","path":"/api/secrets"}"#).is_err()
        );
        assert!(
            serde_json::from_str::<HubRead>(r#"{"kind":"inbox","path":"/x"}"#)
                .is_ok_and(|r| r.path() == "/api/notifications")
        );
    }

    #[test]
    fn every_read_is_an_api_path_on_the_local_server() {
        for r in [
            HubRead::Inbox,
            HubRead::Pending,
            HubRead::Desks,
            HubRead::DeskSpend,
            HubRead::Shift { since: 0 },
            HubRead::Hosts,
        ] {
            let p = r.path();
            assert!(p.starts_with("/api/") && !p.contains(".."), "{p}");
        }
    }

    #[tokio::test]
    async fn an_ask_posts_only_to_the_desk_route_and_returns_the_answer() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = s.read(&mut buf).await.unwrap();
            let reply = r#"{"answer":"All good."}"#;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}",
                reply.len()
            );
            s.write_all(head.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&buf[..n]).to_string()
        });
        let got = ask(addr, "tok", "Is it stuck?", "$ ls", "api")
            .await
            .unwrap();
        assert_eq!(got, "All good.");
        let request = seen.await.unwrap();
        assert!(request.starts_with("POST /api/desks/ask "), "{request}");
        assert!(request.to_lowercase().contains("bearer tok"));
        let big = "x".repeat(MAX_ASK_REQUEST_BYTES);
        let err = ask(addr, "tok", "q", &big, "api").await.unwrap_err();
        assert!(format!("{err:#}").contains("too large"));
    }

    #[tokio::test]
    async fn a_large_or_failed_answer_is_refused() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for big in [true, false] {
                let (mut s, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf).await;
                let reply = if big {
                    let body = "x".repeat(MAX_BODY_BYTES + 1);
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                } else {
                    "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n".to_string()
                };
                let _ = s.write_all(reply.as_bytes()).await;
            }
        });
        let big = read(addr, "t", &HubRead::Inbox).await.unwrap_err();
        assert!(format!("{big:#}").contains("too large"), "{big:#}");
        let denied = read(addr, "t", &HubRead::Inbox).await.unwrap_err();
        assert!(format!("{denied:#}").contains("401"), "{denied:#}");
    }
}
