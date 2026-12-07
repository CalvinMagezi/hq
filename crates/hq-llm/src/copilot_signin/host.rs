//! Which GitHub a Copilot seat lives on: github.com, or a GitHub Enterprise Cloud instance with
//! data residency (`name.ghe.com`). The second is where some organisations keep their seats.

use super::words::{Failure, Reason};
use std::time::{Duration, Instant};

/// The two addresses a sign-in talks to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// Where the person signs in and the device code is asked for (`https://github.com`).
    pub web: String,
    /// The REST API (`https://api.github.com`), which also holds the Copilot token exchange.
    pub api: String,
    /// The `name.ghe.com` this came from, or `None` for github.com.
    pub host: Option<String>,
}

impl Endpoints {
    pub fn github() -> Self {
        Self {
            web: "https://github.com".into(),
            api: "https://api.github.com".into(),
            host: None,
        }
    }

    /// Explicit addresses, for tests that stand in for GitHub.
    pub fn custom(web: &str, api: &str) -> Self {
        Self {
            web: web.trim_end_matches('/').into(),
            api: api.trim_end_matches('/').into(),
            host: None,
        }
    }

    /// `None`, empty or `github.com` is github.com; `name.ghe.com` (with or without `https://`) is
    /// that instance; anything else is refused, because a self-hosted server has no Copilot sign-in
    /// of this kind and an arbitrary address would send the person's sign-in somewhere else.
    pub fn for_host(host: Option<&str>) -> Result<Self, Failure> {
        let Some(name) = normalize_host(host)? else {
            return Ok(Self::github());
        };
        Ok(Self {
            web: format!("https://{name}"),
            api: format!("https://api.{name}"),
            host: Some(name),
        })
    }

    /// The host as written to `config.yaml`: absent for github.com.
    pub fn host_setting(&self) -> Option<&str> {
        self.host.as_deref()
    }
}

/// The host name, lowercase, or `None` for github.com.
pub fn normalize_host(host: Option<&str>) -> Result<Option<String>, Failure> {
    let raw = host.unwrap_or("").trim();
    let raw = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(raw)
        .trim_end_matches('/')
        .to_ascii_lowercase();
    if raw.is_empty() || raw == "github.com" || raw == "www.github.com" {
        return Ok(None);
    }
    let label = raw.strip_suffix(".ghe.com");
    let ok = label.is_some_and(|l| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    });
    if ok {
        Ok(Some(raw))
    } else {
        Err(Failure::with(Reason::BadHost, raw))
    }
}

static CACHE: std::sync::Mutex<Option<(Instant, Endpoints)>> = std::sync::Mutex::new(None);

/// The host HQ is set up for: `COPILOT_GITHUB_HOST`, else `github_copilot.host` in the config
/// file. Looked up at most every half minute, because the token exchange asks on every refresh.
pub fn configured() -> Endpoints {
    let mut slot = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, ep)) = slot.as_ref()
        && at.elapsed() < Duration::from_secs(30)
    {
        return ep.clone();
    }
    let ep = read_configured();
    *slot = Some((Instant::now(), ep.clone()));
    ep
}

/// Forget the cached host, so a sign-in that just changed it is seen at once.
pub fn forget_cached() {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn read_configured() -> Endpoints {
    let from_env = std::env::var("COPILOT_GITHUB_HOST").ok();
    let setting = from_env.filter(|v| !v.trim().is_empty()).or_else(|| {
        hq_core::config::HqConfig::load_from_path(&hq_core::config::HqConfig::config_read_path())
            .ok()
            .and_then(|c| c.github_copilot.host)
    });
    Endpoints::for_host(setting.as_deref()).unwrap_or_else(|_| Endpoints::github())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_dot_com_is_the_default() {
        for h in [
            None,
            Some(""),
            Some(" github.com "),
            Some("https://github.com/"),
        ] {
            let ep = Endpoints::for_host(h).unwrap();
            assert_eq!(ep.web, "https://github.com");
            assert_eq!(ep.api, "https://api.github.com");
            assert_eq!(ep.host_setting(), None);
        }
    }

    #[test]
    fn a_data_residency_instance_gets_its_own_api_host() {
        let ep = Endpoints::for_host(Some("https://Acme.GHE.com/")).unwrap();
        assert_eq!(ep.web, "https://acme.ghe.com");
        assert_eq!(ep.api, "https://api.acme.ghe.com");
        assert_eq!(ep.host_setting(), Some("acme.ghe.com"));
    }

    #[test]
    fn other_addresses_are_refused() {
        for bad in [
            "evil.example.com",
            "ghe.com",
            "a.b.ghe.com",
            "acme.ghe.com.evil.io",
            "-x.ghe.com",
            "ac me.ghe.com",
            "acme.ghe.com/login",
            "user@acme.ghe.com",
        ] {
            let err = Endpoints::for_host(Some(bad)).unwrap_err();
            assert_eq!(err.reason, Reason::BadHost, "{bad}");
        }
    }
}
