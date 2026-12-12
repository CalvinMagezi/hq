//! What the egress proxy needs of a sandboxed agent: its rules from the plan, and the environment
//! beyond the usual variables.

use std::path::Path;

use crate::egress::Rule;
use crate::sandbox::Allow;

const MODEL_BASE_URL_ENV: &str = "ANTHROPIC_BASE_URL";

/// Java and Gradle ignore the proxy variables, so a build under the strict profile cannot resolve
/// a host even when the owner allowed it. Every JVM reads this one, so they use the sandbox's proxy.
pub(crate) const JAVA_OPTIONS_ENV: &str = "JAVA_TOOL_OPTIONS";

/// `JAVA_TOOL_OPTIONS` with the sandbox's egress proxy added to whatever the host already sets.
pub(crate) fn java_proxy_options(port: u16, existing: Option<&str>) -> String {
    let proxy = format!(
        "-Dhttp.proxyHost=127.0.0.1 -Dhttp.proxyPort={port} -Dhttps.proxyHost=127.0.0.1 \
         -Dhttps.proxyPort={port} -Dhttp.nonProxyHosts= -Djava.net.preferIPv4Stack=true"
    );
    match existing.map(str::trim).filter(|e| !e.is_empty()) {
        Some(e) => format!("{e} {proxy}"),
        None => proxy,
    }
}

/// The gateway a Claude account sends its model calls to. The account's settings win, as they do
/// in Claude Code, and the sandbox keeps that file read-only, so an agent cannot widen this itself.
/// Only public `https` hosts: the proxy still refuses private addresses.
pub(crate) fn model_gateway(env: &[(String, String)], config_dir: &Path) -> Option<Allow> {
    let from_settings = std::fs::read(config_dir.join("settings.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
        .and_then(|v| v["env"][MODEL_BASE_URL_ENV].as_str().map(str::to_string));
    let base = from_settings.or_else(|| {
        env.iter()
            .find(|(k, _)| k == MODEL_BASE_URL_ENV)
            .map(|(_, v)| v.clone())
    })?;
    let url = url::Url::parse(&base).ok()?;
    if url.scheme() != "https" {
        return None;
    }
    Some(Allow {
        host: url.host_str()?.to_string(),
        ports: vec![url.port_or_known_default()?],
        port_ranges: Vec::new(),
        private: false,
    })
}

pub(crate) fn rules(allow: &[Allow]) -> Vec<Rule> {
    allow
        .iter()
        .map(|a| {
            let mut rule = Rule::new(&a.host);
            rule.ports = a.ports.clone();
            rule.port_ranges = a.port_ranges.clone();
            rule.allow_private = a.private;
            rule
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claude_account_gateway_is_allowed_and_only_over_https() {
        let dir = tempfile::tempdir().unwrap();
        let env = |url: &str| vec![(MODEL_BASE_URL_ENV.to_string(), url.to_string())];
        let host = |e: &[(String, String)]| model_gateway(e, dir.path()).map(|a| (a.host, a.ports));

        assert_eq!(host(&[]), None);
        assert_eq!(host(&env("http://gateway.example.com")), None);
        assert_eq!(
            host(&env("https://gateway.example.com:8443/v1")),
            Some(("gateway.example.com".to_string(), vec![8443]))
        );
        let settings = r#"{"env":{"ANTHROPIC_BASE_URL":"https://account.example.com"}}"#;
        std::fs::write(dir.path().join("settings.json"), settings).unwrap();
        assert_eq!(
            host(&env("https://gateway.example.com")),
            Some(("account.example.com".to_string(), vec![443]))
        );
    }

    #[test]
    fn java_is_pointed_at_the_sandbox_proxy_and_keeps_what_the_host_set() {
        let plain = java_proxy_options(4321, None);
        assert!(
            plain.contains("-Dhttps.proxyHost=127.0.0.1")
                && plain.contains("-Dhttps.proxyPort=4321")
        );
        assert!(
            plain.contains("-Dhttp.nonProxyHosts="),
            "nothing bypasses the proxy"
        );
        assert!(
            plain.contains("-Djava.net.preferIPv4Stack=true"),
            "an IPv6 socket does not match the sandbox's rule for the proxy port"
        );
        let kept = java_proxy_options(4321, Some("  -Xmx2g "));
        assert!(kept.starts_with("-Xmx2g -Dhttp.proxyHost="), "{kept}");
        assert_eq!(java_proxy_options(1, Some("")), java_proxy_options(1, None));
    }
}
