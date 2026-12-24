//! SSRF guard for model-chosen URLs: a syntactic URL check and a DNS resolver
//! that only ever returns public addresses (`hq_core::public_ip`).
//!
//! The SearxNG URL (`searxng_url`) is deliberately outside this guard. It is
//! operator configuration, not model input, and is usually a loopback or LAN
//! address. Nothing a model supplies may reach `get_client()`. The built-in
//! search engines use the guarded client (`NATIVE_CLIENT`) instead.
//!
//! A proxy set through `HTTP_PROXY`/`HTTPS_PROXY` resolves names itself, so
//! with one in place the proxy's egress policy is the control, not this guard.

use anyhow::{Result, bail};
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;

use hq_core::public_ip::is_non_public_ip;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::{Host, Url};

type LookupFuture = Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>>;
type Lookup = Arc<dyn Fn(String) -> LookupFuture + Send + Sync>;

/// Reject URLs whose scheme is not http(s) or whose host is, as written,
/// a loopback name or a non-public IP. Hostnames that merely resolve to a
/// private address are caught later by [`GuardedResolver`].
///
/// The `url` crate already folds decimal, octal and hex IPv4 spellings
/// (`2130706433`, `0177.0.0.1`, `0x7f.1`) into dotted form, so they arrive
/// here as `Host::Ipv4`.
pub(super) fn validate_url(url: &str) -> Result<()> {
    let parsed = Url::parse(url).map_err(|e| anyhow::anyhow!("Invalid URL: {}", e))?;

    match parsed.scheme() {
        "http" | "https" => {}
        scheme => bail!(
            "URL scheme '{}' not allowed. Only http and https are permitted. Ask the owner for the page text, or search with `web_search`.",
            scheme
        ),
    }

    match parsed.host() {
        None => bail!("URL has no host."),
        Some(Host::Domain(name)) if is_local_name(name) => {
            bail!(
                "Fetching localhost URLs is not permitted (SSRF protection). Ask the owner for the page text."
            )
        }
        Some(Host::Domain(_)) => {}
        Some(Host::Ipv4(v4)) => reject_ip(IpAddr::V4(v4))?,
        Some(Host::Ipv6(v6)) => reject_ip(IpAddr::V6(v6))?,
    }
    Ok(())
}

fn reject_ip(ip: IpAddr) -> Result<()> {
    if is_non_public_ip(&ip) {
        bail!(
            "Fetching private or reserved IP addresses is not permitted (SSRF protection): {ip}. Ask the owner for the page text."
        );
    }
    Ok(())
}

/// `localhost`, `*.localhost` (RFC 6761, resolves to loopback in many stacks),
/// each with an optional trailing root dot.
fn is_local_name(host: &str) -> bool {
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    name == "localhost" || name.ends_with(".localhost")
}

/// Resolves a hostname, refuses it if any answer is non-public, and returns
/// only the checked addresses. reqwest connects to exactly these, so a second
/// lookup (DNS rebinding) cannot send the socket elsewhere. It runs for every
/// request including each redirect hop; IP-literal URLs skip DNS and are
/// covered by [`validate_url`] in the redirect policy.
#[derive(Clone)]
pub(super) struct GuardedResolver {
    lookup: Lookup,
}

impl GuardedResolver {
    pub(super) fn system() -> Self {
        Self::with_lookup(Arc::new(|host: String| -> LookupFuture {
            Box::pin(async move {
                let addrs = tokio::net::lookup_host((host.as_str(), 0)).await?;
                Ok(addrs.map(|a| a.ip()).collect())
            })
        }))
    }

    pub(super) fn with_lookup(lookup: Lookup) -> Self {
        Self { lookup }
    }
}

impl Resolve for GuardedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let lookup = self.lookup.clone();
        Box::pin(async move {
            let host = name.as_str().to_string();
            if is_local_name(&host) {
                return Err(blocked(format!("{host} is a loopback name")));
            }
            let ips = lookup(host.clone()).await?;
            if ips.is_empty() {
                return Err(blocked(format!("{host} did not resolve")));
            }
            if let Some(bad) = ips.iter().find(|ip| is_non_public_ip(ip)) {
                return Err(blocked(format!(
                    "{host} resolves to non-public address {bad}"
                )));
            }
            let addrs: Addrs = Box::new(ips.into_iter().map(|ip| SocketAddr::new(ip, 0)));
            Ok(addrs)
        })
    }
}

fn blocked(reason: String) -> Box<dyn std::error::Error + Send + Sync> {
    format!("Fetching non-public hosts is not permitted (SSRF protection): {reason}. Ask the owner for the page text.").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternate_ipv4_spellings_are_blocked_after_url_parsing() {
        for u in [
            "http://2130706433/",   // decimal 127.0.0.1
            "http://0x7f000001/",   // hex
            "http://0x7f.0.0.1/",   // dotted hex
            "http://0177.0.0.1/",   // octal
            "http://017700000001/", // octal integer
            "http://127.1/",        // short form
            "http://0/",            // 0.0.0.0
            "http://2852039166/",   // decimal 169.254.169.254
            "http://0xa9.0xfe.0xa9.0xfe/",
            "http://[::ffff:127.0.0.1]/",
            "http://[::ffff:7f00:1]/",
            "http://[0:0:0:0:0:ffff:a9fe:a9fe]/",
            "http://[::1]:8080/",
            "http://[fd00::1]/",
            "http://localhost./",
            "http://LOCALHOST/",
            "http://app.localhost/",
            "http://a.b.LocalHost./",
            "http://100.64.0.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://user:pw@127.0.0.1/",
        ] {
            assert!(validate_url(u).is_err(), "{u} must be blocked");
        }
    }

    #[test]
    fn ordinary_public_urls_pass_syntactic_validation() {
        for u in [
            "https://example.com/",
            "http://8.8.8.8/x",
            "https://[2606:4700::1111]/",
            "https://localhost.example.com/",
        ] {
            assert!(validate_url(u).is_ok(), "{u} must pass");
        }
        assert!(validate_url("ftp://example.com/").is_err());
        assert!(validate_url("file:///etc/passwd").is_err());
    }

    fn fake(answer: &'static [&'static str]) -> GuardedResolver {
        GuardedResolver::with_lookup(Arc::new(move |_host| {
            Box::pin(async move { Ok(answer.iter().map(|s| s.parse().unwrap()).collect()) })
        }))
    }

    async fn resolve(r: &GuardedResolver, host: &str) -> Result<Vec<SocketAddr>, String> {
        let name: Name = host.parse().unwrap();
        r.resolve(name)
            .await
            .map(|a| a.collect())
            .map_err(|e| e.to_string())
    }

    #[tokio::test]
    async fn resolver_returns_only_validated_public_addresses() {
        let addrs = resolve(
            &fake(&["93.184.216.34", "2606:2800:220:1::1"]),
            "example.com",
        )
        .await
        .unwrap();
        assert_eq!(addrs.len(), 2);
    }

    #[tokio::test]
    async fn resolver_rejects_a_name_with_any_non_public_answer() {
        for bad in [
            "127.0.0.1",
            "::1",
            "169.254.169.254",
            "10.1.2.3",
            "100.64.1.1",
            "::ffff:127.0.0.1",
            "fd00::1",
            "224.0.0.1",
        ] {
            let answer: &'static [&'static str] =
                Box::leak(vec!["93.184.216.34", bad].into_boxed_slice());
            let err = resolve(&fake(answer), "mixed.example").await.unwrap_err();
            assert!(err.contains("SSRF protection"), "{bad}: {err}");
        }
    }

    #[tokio::test]
    async fn resolver_rejects_empty_answers_and_local_names_without_lookup() {
        assert!(resolve(&fake(&[]), "nothing.example").await.is_err());
        let r = GuardedResolver::with_lookup(Arc::new(|_| panic!("lookup must not run")));
        assert!(resolve(&r, "evil.localhost").await.is_err());
    }
}
