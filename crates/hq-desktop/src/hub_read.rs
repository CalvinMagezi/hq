//! What the native window reads from this machine's own HQ: a closed list of GET routes, sent to
//! the local web server with this machine's web token, and only once that server has proved it
//! holds the token. Never a path the page chooses, never a write, never a paired hub (whose token
//! this app does not hold). See `docs/security/DESKTOP.md`, section "Reading HQ from the window".

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::net::SocketAddr;
use std::time::Duration;

/// What a read answers: HQ's own JSON, passed to the page as it came.
pub type Json = serde_json::Value;

const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// A larger answer is refused instead of held in memory: every route here lists a page of rows.
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

/// One read the window may ask for. The page names it; the path is decided here.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HubRead {
    /// Everything waiting in Sign-off.
    Inbox,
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
