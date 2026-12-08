//! The only network an update makes: GETs to the release host for the description, its signature
//! and the two tarballs. No headers beyond reqwest's defaults, no ids, nothing sent back.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

pub type Fut<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// What the updater needs from the network, so tests can serve a fake release.
pub trait Fetch: Send + Sync {
    /// The whole body of `url`, refused past `max` bytes.
    fn bytes<'a>(&'a self, url: &'a str, max: u64) -> Fut<'a, Vec<u8>>;
    /// Streams `url` into `dest`, refused past `max` bytes.
    fn to_file<'a>(&'a self, url: &'a str, dest: &'a Path, max: u64) -> Fut<'a, ()>;
}

pub struct Http {
    client: reqwest::Client,
}

impl Http {
    pub fn new() -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(15 * 60))
            .user_agent("hq-desktop")
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { client })
    }

    async fn get(&self, url: &str, max: u64) -> Result<reqwest::Response, String> {
        let resp = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("{url}: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("{url}: HTTP {}", resp.status().as_u16()));
        }
        if resp.content_length().is_some_and(|n| n > max) {
            return Err(format!("{url}: larger than {max} bytes"));
        }
        Ok(resp)
    }
}

impl Fetch for Http {
    fn bytes<'a>(&'a self, url: &'a str, max: u64) -> Fut<'a, Vec<u8>> {
        Box::pin(async move {
            let mut resp = self.get(url, max).await?;
            let mut out = Vec::new();
            while let Some(chunk) = resp.chunk().await.map_err(|e| format!("{url}: {e}"))? {
                out.extend_from_slice(&chunk);
                if out.len() as u64 > max {
                    return Err(format!("{url}: larger than {max} bytes"));
                }
            }
            Ok(out)
        })
    }

    fn to_file<'a>(&'a self, url: &'a str, dest: &'a Path, max: u64) -> Fut<'a, ()> {
        Box::pin(async move {
            use std::io::Write;
            let mut resp = self.get(url, max).await?;
            let mut file =
                std::fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            let mut written = 0u64;
            while let Some(chunk) = resp.chunk().await.map_err(|e| format!("{url}: {e}"))? {
                written += chunk.len() as u64;
                if written > max {
                    return Err(format!("{url}: larger than {max} bytes"));
                }
                file.write_all(&chunk)
                    .map_err(|e| format!("{}: {e}", dest.display()))?;
            }
            file.sync_all()
                .map_err(|e| format!("{}: {e}", dest.display()))
        })
    }
}
