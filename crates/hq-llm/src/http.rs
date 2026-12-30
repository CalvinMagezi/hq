//! Global shared HTTP client for all LLM providers.
//!
//! A single `reqwest::Client` preserves TCP connection pools and TLS sessions
//! across all providers, eliminating per-request handshake overhead.

use std::sync::{LazyLock, PoisonError, RwLock};
use std::time::Duration;

/// Global HTTP client shared by all LLM providers.
///
/// Configuration:
/// - 10s connect timeout (fail fast on unreachable hosts)
/// - 300s total timeout — local Ollama inference can be slow (large models,
///   first-token latency). Cloud providers are typically fast; the generous
///   timeout here is dominated by the local case.
/// - Connection pooling enabled (reqwest default), except in this crate's
///   unit tests: each `#[tokio::test]` has its own runtime, and a pooled
///   connection left by a test whose runtime has shut down fails the next
///   request with a network error.
/// - TLS session reuse enabled (reqwest default)
pub static SHARED_HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    builder()
        .build()
        .expect("failed to build global HTTP client")
});

/// The client chat replies are asked over. It is apart from [`SHARED_HTTP_CLIENT`] only so that its
/// connections can be thrown away (see [`drop_chat_connections`]).
static CHAT_HTTP_CLIENT: LazyLock<RwLock<reqwest::Client>> = LazyLock::new(|| {
    RwLock::new(
        builder()
            .build()
            .expect("failed to build the chat HTTP client"),
    )
});

/// The client for a provider that is about to be asked for a chat reply.
pub(crate) fn chat_client() -> reqwest::Client {
    CHAT_HTTP_CLIENT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Forget every open chat connection, so the next request opens its own. For a connection that
/// stopped answering: a phone that changed networks keeps one that looks open and is not.
pub fn drop_chat_connections() {
    if let Ok(fresh) = builder().build() {
        *CHAT_HTTP_CLIENT
            .write()
            .unwrap_or_else(PoisonError::into_inner) = fresh;
    }
}

fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .pool_max_idle_per_host(if cfg!(test) { 0 } else { 10 })
        // A phone changes networks and loses signal all day, and a pooled connection that
        // was open before is then dead without saying so. A short idle life keeps few of them
        // around, and the keep-alives (TCP for HTTP/1, PING frames for HTTP/2, only while a
        // request is in flight) make a dead one fail in seconds instead of at the next timeout.
        .pool_idle_timeout(Duration::from_secs(30))
        .tcp_keepalive(Duration::from_secs(30))
        .http2_keep_alive_interval(Duration::from_secs(20))
        .http2_keep_alive_timeout(Duration::from_secs(10))
        .http2_keep_alive_while_idle(false)
}

/// A client with the shared settings whose every request goes to the unix socket at `path`, for
/// a backend reached through a bridge forward that listens on a socket. It cannot share the pool
/// of [`SHARED_HTTP_CLIENT`], since the socket replaces the network for the whole client.
#[cfg(unix)]
pub fn unix_socket_client(path: &std::path::Path) -> reqwest::Result<reqwest::Client> {
    builder().unix_socket(path).build()
}

// ─── Stalled-stream guard ───────────────────────────────────────────────────
//
// A streaming reply can outlive a bad mobile link without ever failing: the radio fades or the
// phone changes towers, the TCP connection stays "open", and the reader waits for bytes that
// never come. The 6 hour stream bound is the only thing that would end it. These two waits end
// it much sooner. Both count bytes, not words, so a provider's own keep-alive comments
// (OpenRouter sends them while a model thinks) keep a live stream alive.

/// How long a streaming request may wait for the provider's response headers.
pub const STREAM_START_TIMEOUT: Duration = Duration::from_secs(60);

/// How long an open stream may go without a single byte. Long enough for a model that thinks
/// silently before its first word, short enough that a dead link does not hold a chat for minutes.
pub const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(120);

/// A stream or request that sent nothing for [`Stalled::0`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stalled(pub Duration);

impl Stalled {
    /// The error a stalled reply becomes: a network failure, so the retry and fail-over rules for
    /// a dropped connection apply to it unchanged.
    pub fn into_error(self) -> crate::provider::LlmError {
        crate::provider::LlmError::Network(format!(
            "stalled: the AI service sent nothing for {} s",
            self.0.as_secs()
        ))
    }
}

/// The next item of `stream`, or [`Stalled`] when nothing arrives within `idle`.
pub async fn next_within<S>(
    stream: &mut S,
    idle: Duration,
) -> Result<Option<<S as futures::Stream>::Item>, Stalled>
where
    S: futures::Stream + Unpin,
{
    use futures::StreamExt;
    tokio::time::timeout(idle, stream.next())
        .await
        .map_err(|_| Stalled(idle))
}

/// Send `request`, giving up with [`Stalled`] when the provider has not answered with headers
/// within `wait`. The inner result is the usual one from reqwest.
pub async fn send_within(
    request: reqwest::RequestBuilder,
    wait: Duration,
) -> Result<reqwest::Result<reqwest::Response>, Stalled> {
    tokio::time::timeout(wait, request.send())
        .await
        .map_err(|_| Stalled(wait))
}

/// Open a connection to `base_url` and leave it in `client`'s pool for the request that follows.
/// The request it takes to do that carries no key and nothing of the chat, and its answer is not
/// looked at. Only for servers across the internet: a local one is reached at once. False when
/// the server gave no answer at all.
pub(crate) async fn open_connection(client: &reqwest::Client, base_url: &str) -> bool {
    if !is_remote_host(base_url) {
        return true;
    }
    let head = client.head(base_url).timeout(Duration::from_secs(15));
    head.send().await.is_ok()
}

/// Whether `base_url` names a server across the internet, as opposed to this machine or a
/// private network. A local model can take minutes to read a long prompt before its first word,
/// so the idle guard is only for servers a weak mobile link sits in front of.
pub fn is_remote_host(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url) else {
        return true;
    };
    let Some(host) = url.host_str() else {
        return true;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        let o = ip.octets();
        let shared = o[0] == 100 && (64..=127).contains(&o[1]);
        return !(ip.is_loopback() || ip.is_private() || ip.is_link_local() || shared);
    }
    if let Ok(ip) = host.parse::<std::net::Ipv6Addr>() {
        return !(ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00);
    }
    let d = host.to_ascii_lowercase();
    !(d == "localhost"
        || d.ends_with(".localhost")
        || d.ends_with(".local")
        || d.ends_with(".internal")
        || d.ends_with(concat!(".ts", ".net"))
        || !d.contains('.'))
}

#[cfg(test)]
mod stall_tests {
    use super::*;

    #[tokio::test]
    async fn a_stream_that_goes_quiet_is_reported_as_stalled() {
        let mut s = futures::stream::pending::<u8>();
        let got = next_within(&mut s, Duration::from_millis(30)).await;
        assert_eq!(got, Err(Stalled(Duration::from_millis(30))));
    }

    #[tokio::test]
    async fn items_and_the_end_pass_through() {
        let mut s = futures::stream::iter([1u8, 2]);
        assert_eq!(
            next_within(&mut s, Duration::from_secs(1)).await,
            Ok(Some(1))
        );
        assert_eq!(
            next_within(&mut s, Duration::from_secs(1)).await,
            Ok(Some(2))
        );
        assert_eq!(next_within(&mut s, Duration::from_secs(1)).await, Ok(None));
    }

    #[test]
    fn only_servers_across_the_internet_get_the_idle_guard() {
        for remote in [
            "https://openrouter.ai/api/v1",
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "http://8.8.8.8:80",
            "not a url",
        ] {
            assert!(is_remote_host(remote), "{remote}");
        }
        for local in [
            "http://localhost:11434/v1",
            "http://127.0.0.1:8080",
            "http://[::1]:8080",
            "http://192.168.1.20:11434/v1",
            "http://10.0.0.5/v1",
            "http://100.101.102.103:11434",
            "http://my-mac.local:1234",
            "http://hq.example.ts.net:11434",
            "http://ollama:11434",
        ] {
            assert!(!is_remote_host(local), "{local}");
        }
    }

    #[test]
    fn a_stall_is_a_network_error_the_retry_rules_already_know() {
        let e = Stalled(Duration::from_secs(120)).into_error();
        assert!(e.is_transient() && e.fails_over());
        assert!(e.to_string().contains("stalled"));
    }
}
