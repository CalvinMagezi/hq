//! What every call to GitHub goes through, whoever makes it: the address, a client that follows no
//! redirect, and a cap on what is read back.

use std::sync::OnceLock;
use std::time::Duration;

use anyhow::Result;

pub(crate) const API_HOST_URL: &str = "https://api.github.com/";
pub(crate) const TRUNCATED_MARK: &str = "\n[output truncated]";
pub(crate) const USER_AGENT: &str = "hq-github-read";

pub(crate) fn cap_to(mut s: String, max_chars: usize) -> String {
    if s.chars().count() > max_chars {
        s = s.chars().take(max_chars).collect();
        s.push_str(TRUNCATED_MARK);
    }
    s
}

/// The one client in `cell`, built by `build` the first time. A `reqwest::Client` is a shared
/// handle, so the copy returned shares the pool.
pub(crate) fn shared_client(
    cell: &'static OnceLock<reqwest::Client>,
    build: impl FnOnce() -> reqwest::Result<reqwest::Client>,
) -> Result<reqwest::Client> {
    if let Some(client) = cell.get() {
        return Ok(client.clone());
    }
    let built = build()?;
    Ok(cell.get_or_init(|| built).clone())
}

/// A client that never follows a redirect, for calls that carry a token: `timeout` is how long
/// one request may take. Shared by the GitHub App and the write path, one per timeout.
pub(crate) fn pinned_client(timeout: Duration) -> Result<reqwest::Client> {
    static SHORT: OnceLock<reqwest::Client> = OnceLock::new();
    static LONG: OnceLock<reqwest::Client> = OnceLock::new();
    let cell = if timeout <= Duration::from_secs(30) {
        &SHORT
    } else {
        &LONG
    };
    shared_client(cell, || {
        reqwest::Client::builder()
            .timeout(timeout)
            .user_agent(USER_AGENT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
    })
}

/// The response body as text, reading no more than `max_chars` worth of it. A UTF-8 character is
/// at most four bytes, so four bytes a character is the most the cap can need; a huge answer
/// (a diff of a whole repository) is dropped after that instead of being held in memory first.
pub(crate) async fn read_capped(mut resp: reqwest::Response, max_chars: usize) -> Result<String> {
    let max_bytes = max_chars.saturating_mul(4);
    let mut bytes: Vec<u8> = Vec::new();
    let mut cut = false;
    while let Some(chunk) = resp.chunk().await? {
        if bytes.len() + chunk.len() > max_bytes {
            bytes.extend_from_slice(&chunk[..max_bytes - bytes.len()]);
            cut = true;
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let mut text = cap_to(text, max_chars);
    if cut && !text.ends_with(TRUNCATED_MARK) {
        text.push_str(TRUNCATED_MARK);
    }
    Ok(text)
}
