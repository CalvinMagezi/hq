//! The web as a watch reads it (`watcher` tool and its daemon pass): a conditional read, so an
//! unchanged page costs next to no data, and a check that a site answers. Both go straight to the
//! site named, under the same private-network rules as `web_fetch`, and never through a third
//! party.

use hq_core::watch::{PageRead, WatchWeb};
use reqwest::{Response, StatusCode, header};

use super::fetch::{Fetcher, error_chain, is_binary_media_type, upgrade_url};
use super::*;

/// Asked when a site does not connect, to tell "the site is down" from "HQ is offline".
const CANARY: &str = "https://example.com/";
/// A page watch reads at most this much.
const MAX_WATCH_BYTES: usize = 3 * 1024 * 1024;

/// [`WatchWeb`] over the guarded fetch client. Its calls block on the async runtime, so make them
/// from a blocking thread.
pub struct WatchReach;

impl WatchWeb for WatchReach {
    fn page(
        &self,
        url: &str,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Result<PageRead, String> {
        block(read_page_for_watch(url, etag, last_modified)).map_err(|e| format!("{e:#}"))
    }

    fn site(&self, url: &str) -> Result<bool, String> {
        block(site_answers(url)).map_err(|e| format!("{e:#}"))
    }
}

fn block<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::runtime::Handle::try_current()
        .map_err(|_| anyhow::anyhow!("a watch read needs the runtime"))?
        .block_on(work)
}

fn header_of(response: &Response, name: header::HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.len() <= 300)
        .map(str::to_string)
}

async fn read_page_for_watch(
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> Result<PageRead> {
    let url = upgrade_url(url);
    validate_url(&url)?;
    let mut request = FETCH_CLIENT.get(&url);
    if let Some(tag) = etag {
        request = request.header(header::IF_NONE_MATCH, tag);
    }
    if let Some(date) = last_modified {
        request = request.header(header::IF_MODIFIED_SINCE, date);
    }
    let response = request
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("Fetch failed: {}", error_chain(&e)))?;
    if response.status() == StatusCode::NOT_MODIFIED {
        return Ok(PageRead {
            not_modified: true,
            ..PageRead::default()
        });
    }
    if !response.status().is_success() {
        bail!("HTTP {}", response.status());
    }
    let etag = header_of(&response, header::ETAG);
    let last_modified = header_of(&response, header::LAST_MODIFIED);
    let final_url = response.url().to_string();
    let content_type = header_of(&response, header::CONTENT_TYPE)
        .unwrap_or_default()
        .to_lowercase();
    if is_binary_media_type(&content_type) {
        bail!("that address is a {content_type} file, not a page");
    }
    let bytes = read_limited(response, MAX_WATCH_BYTES).await?;
    let fetcher = Fetcher {
        client: &FETCH_CLIENT,
        timeout: FETCH_TIMEOUT,
        jina_base: "",
        // A watch reads words; it saves no file.
        pictures: None,
    };
    let mut notes = Vec::new();
    let (text, _) = fetcher
        .extract(&url, &final_url, &content_type, &bytes, &mut notes)
        .await?;
    Ok(PageRead {
        not_modified: false,
        text: strip_invisible(&text),
        etag,
        last_modified,
    })
}

/// `false` for a server error or no connection; `Err` when HQ itself seems to be offline.
async fn site_answers(url: &str) -> Result<bool> {
    let url = upgrade_url(url);
    validate_url(&url)?;
    // The body is never read: the status line says whether the site is there.
    match FETCH_CLIENT.get(&url).send().await {
        Ok(response) => Ok(!response.status().is_server_error()),
        Err(e) if e.is_redirect() => Ok(true),
        Err(e) => {
            if FETCH_CLIENT.head(CANARY).send().await.is_err() {
                bail!("HQ cannot reach the web right now: {}", error_chain(&e));
            }
            Ok(false)
        }
    }
}
