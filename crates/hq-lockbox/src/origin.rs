//! Where an item may be sent: a whole origin, compared exactly.

use std::net::{IpAddr, Ipv4Addr};

use url::{Host, Url};

use crate::error::{LockboxError, Result};

/// Checks and normalises a site to `scheme://host[:port]`. Only https, except to this machine or a
/// private address, where a tunnel or the machine itself keeps the line closed. No wildcard, no
/// path, no account in it.
pub fn parse_origin(text: &str) -> Result<String> {
    let bad = |why: &str| LockboxError::Invalid(format!("{text:?} is not a site: {why}"));
    let trimmed = text.trim();
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    if with_scheme.contains('*') {
        return Err(bad("name each site whole, without *"));
    }
    let url = Url::parse(&with_scheme).map_err(|_| bad("use the form https://api.example.com"))?;
    if !matches!(url.path(), "" | "/") || url.query().is_some() || url.fragment().is_some() {
        return Err(bad("leave out everything after the host"));
    }
    origin_of(&url).ok_or_else(|| bad("only https sites, or an address on your own network"))
}

/// The origin of a request's address, when it is one an item may ever be sent to.
pub(crate) fn origin_of(url: &Url) -> Option<String> {
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host()?;
    let ok = match url.scheme() {
        "https" => true,
        "http" => is_own_network(&host),
        _ => false,
    };
    if !ok {
        return None;
    }
    // `Url` drops a default port and lowercases the host, so equal origins are equal strings. A
    // trailing dot names the same host to DNS but not here: refused rather than guessed at.
    let host = host.to_string();
    if host.ends_with('.') {
        return None;
    }
    Some(match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    })
}

fn is_own_network(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(d) => *d == "localhost",
        Host::Ipv4(ip) => own_v4(*ip),
        Host::Ipv6(ip) => match IpAddr::V6(*ip).to_canonical() {
            IpAddr::V4(v4) => own_v4(v4),
            IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local(),
        },
    }
}

fn own_v4(ip: Ipv4Addr) -> bool {
    // 100.64.0.0/10 is what a private network such as Tailscale gives its machines.
    let shared = ip.octets()[0] == 100 && (ip.octets()[1] & 0xc0) == 64;
    ip.is_loopback() || ip.is_private() || shared
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_is_a_whole_https_origin() {
        assert_eq!(
            parse_origin("api.Example.com").unwrap(),
            "https://api.example.com"
        );
        assert_eq!(
            parse_origin("https://api.example.com:443/").unwrap(),
            "https://api.example.com"
        );
        assert_eq!(
            parse_origin("http://127.0.0.1:8080").unwrap(),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            parse_origin("http://100.100.1.2:5678").unwrap(),
            "http://100.100.1.2:5678"
        );
        for bad in [
            "",
            "*.example.com",
            "http://api.example.com",
            "http://100.1.1.1",
            "https://user@api.example.com",
            "https://api.example.com/v1",
            "https://api.example.com?x=1",
            "https://api.example.com.",
            "ftp://example.com",
            "file:///etc/passwd",
        ] {
            assert!(parse_origin(bad).is_err(), "{bad}");
        }
    }
}
