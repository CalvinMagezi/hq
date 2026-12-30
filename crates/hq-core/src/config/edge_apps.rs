//! `edge_apps:` in `config.yaml`: apps on this computer that the internet reaches through the
//! owner's forwarder (`hq edge`), each at its own name and with its own certificate. Off until an
//! app is listed. Operation: `docs/EDGE.md`. Threat model: `docs/security/EDGE.md`.

use super::HqConfig;
use super::mcp_connector::{acme_directory_url, contact_address};
use crate::grants::PROTECTED_LOCAL_PORTS;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The longest app name. With `-` and the 16 characters of a device label it stays well inside
/// the 63 a DNS label may have.
pub const MAX_APP_NAME: usize = 32;
/// Apps one computer may serve. Every name needs its own certificate, and a CA limits how many a
/// domain gets in a week.
pub const MAX_APPS: usize = 16;
/// Names of the owner's own one app may also answer on.
pub const MAX_APP_DOMAINS: usize = 4;
/// Ports that hand over the device itself, so a mistyped app port must not publish one: adb over
/// the network, and the SSH server Termux runs on a phone.
const DEVICE_CONTROL_PORTS: [u16; 2] = [5555, 8022];
/// The app name HQ's own web app is served under (`edge_apps.hq`), so it is reached at
/// `hq-<this device's label>.<domain>`. An app of the owner's cannot take it while `hq` is on.
pub const PHONE_APP_NAME: &str = "hq";
/// Where the web server opens the door for the owner's phone, on loopback, unless
/// `edge_apps.hq_port` names another port.
pub const PHONE_DOOR_PORT: u16 = 47478;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdgeAppsConfig {
    /// The forwarder's domain (`edge.domain` on the forwarder). An app is reached at
    /// `<app>-<this device's label>.<domain>`.
    #[serde(default)]
    pub domain: Option<String>,

    /// The apps, by name.
    #[serde(default)]
    pub apps: BTreeMap<String, EdgeApp>,

    /// Agreement to the CA's subscriber agreement, which registering an ACME account accepts on
    /// the owner's behalf. Nothing is served until this is `true`.
    #[serde(default)]
    pub agree_to_ca_terms: bool,

    /// Where certificates come from: `letsencrypt` (the default), `letsencrypt-staging`, or the
    /// https URL of another ACME directory.
    #[serde(default)]
    pub acme_directory: Option<String>,

    /// An address the CA may write to about a certificate. Optional.
    #[serde(default)]
    pub contact_email: Option<String>,

    /// Serve HQ's own web app to the owner's signed-in phone at `hq-<label>.<domain>`. It goes
    /// through a door of its own that lets nothing in without a device sign-in
    /// (`docs/PHONE_WEB_APP.md`). Off by default; `hq phone on` turns it on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hq: bool,

    /// The loopback port of that door, when [`PHONE_DOOR_PORT`] is taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hq_port: Option<u16>,
}

impl EdgeAppsConfig {
    pub fn phone_door_port(&self) -> u16 {
        self.hq_port.unwrap_or(PHONE_DOOR_PORT)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdgeApp {
    /// The port the app listens on at `127.0.0.1`, speaking plain HTTP.
    pub port: u16,

    /// Names of the owner's own that also reach this app, such as `example.com`. Each must point
    /// at the forwarder and be listed under `edge.domains` there.
    #[serde(default)]
    pub domains: Vec<String>,

    /// Other computers serve this app's `domains` too (the forwarder lists several devices for
    /// each). While the app here is not answering, a visitor to one of those names is closed
    /// without a reply, so the forwarder tries the next computer instead of showing them an error
    /// from this one. Off by default.
    #[serde(default)]
    pub step_aside: bool,
}

/// The settings once checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeAppsSettings {
    pub domain: String,
    pub directory_url: String,
    pub contact_email: Option<String>,
    pub apps: Vec<EdgeAppSettings>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeAppSettings {
    pub name: String,
    pub port: u16,
    /// Lowercased.
    pub domains: Vec<String>,
    pub step_aside: bool,
}

impl EdgeAppsSettings {
    /// Every name `app` answers on for the device with this label: the forwarder's name first,
    /// then the owner's own.
    pub fn hosts(&self, app: &EdgeAppSettings, device_label: &str) -> Vec<String> {
        std::iter::once(format!("{}-{device_label}.{}", app.name, self.domain))
            .chain(app.domains.iter().cloned())
            .collect()
    }
}

/// Whether `name` can be an app's name: lowercase letters, digits and single hyphens inside it.
/// The forwarder applies the same rule (`hq_edge::is_app_name`).
pub fn is_app_name(name: &str) -> bool {
    (1..=MAX_APP_NAME).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
}

/// A DNS name with at least two labels, lowercased, or `None`.
fn domain_name(raw: &str) -> Option<String> {
    let name = raw.trim().to_ascii_lowercase();
    let label_ok = |l: &str| {
        (1..=63).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    let labels: Vec<&str> = name.split('.').collect();
    // An address is not a name a CA issues for.
    let numeric = labels
        .last()
        .is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit()));
    (name.len() <= 253 && labels.len() >= 2 && !numeric && labels.iter().all(|l| label_ok(l)))
        .then_some(name)
}

impl HqConfig {
    /// Ports on this machine that are never published: HQ's own doors, and what it forwards to
    /// other machines. An app that answers on one of them would hand a stranger something that
    /// trusts whoever reaches it from this computer.
    fn ports_never_published(&self) -> BTreeSet<u16> {
        let mut ports: BTreeSet<u16> = PROTECTED_LOCAL_PORTS.iter().copied().collect();
        ports.extend(DEVICE_CONTROL_PORTS);
        ports.insert(self.ws_port);
        ports.extend(self.bridge.web_listen().ok().flatten().map(|a| a.port()));
        ports.extend(
            self.agent_host
                .gate_listen
                .as_deref()
                .and_then(|g| g.parse::<std::net::SocketAddr>().ok())
                .map(|a| a.port()),
        );
        ports.extend(
            self.bridge
                .forwards()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|f| match f.listen {
                    super::DoorTarget::Tcp(addr) => Some(addr.port()),
                    super::DoorTarget::Unix(_) => None,
                }),
        );
        if let Ok(super::DoorListen::Tcp(addr)) =
            super::DoorListen::parse(self.mcp_connector.tls.door_listen.as_deref())
        {
            ports.insert(addr.port());
        }
        ports
    }

    /// The checked `edge_apps`, `None` when no app is listed, or why they cannot be served.
    pub fn edge_apps_settings(&self) -> Result<Option<EdgeAppsSettings>, String> {
        let cfg = &self.edge_apps;
        if cfg.apps.is_empty() && !cfg.hq {
            return Ok(None);
        }
        if self.profile.is_lite() {
            return Err("edge_apps is not available under profile: lite".into());
        }
        if !cfg.agree_to_ca_terms {
            return Err(
                "edge_apps needs agree_to_ca_terms: true, because getting a certificate registers \
                 an account that accepts the CA's subscriber agreement"
                    .into(),
            );
        }
        let domain =
            cfg.domain.as_deref().and_then(domain_name).ok_or(
                "edge_apps.domain must be the forwarder's domain, such as edge.example.com",
            )?;
        if cfg.apps.len() + usize::from(cfg.hq) > MAX_APPS {
            return Err(format!("edge_apps.apps holds more than {MAX_APPS} apps"));
        }
        let mut refused = self.ports_never_published();
        let under_edge = format!(".{domain}");
        let mut seen = BTreeSet::new();
        let mut apps = Vec::new();
        if cfg.hq {
            let port = cfg.phone_door_port();
            if port == 0 || refused.contains(&port) {
                return Err(format!(
                    "edge_apps.hq_port: port {port} is one HQ uses or protects; pick a free one"
                ));
            }
            // An app of the owner's must not point at the door under another name.
            refused.insert(port);
            apps.push(EdgeAppSettings {
                name: PHONE_APP_NAME.into(),
                port,
                domains: Vec::new(),
                step_aside: false,
            });
        }
        for (name, app) in &cfg.apps {
            if cfg.hq && name == PHONE_APP_NAME {
                return Err(format!(
                    "edge_apps.apps.{name}: that name is HQ's own while edge_apps.hq is on"
                ));
            }
            if !is_app_name(name) {
                return Err(format!(
                    "edge_apps.apps: {name:?} is not an app name (lowercase letters, digits and \
                     single hyphens, up to {MAX_APP_NAME})"
                ));
            }
            if app.port == 0 || refused.contains(&app.port) {
                return Err(format!(
                    "edge_apps.apps.{name}: port {} is one HQ uses or protects, and is never \
                     published",
                    app.port
                ));
            }
            if app.domains.len() > MAX_APP_DOMAINS {
                return Err(format!(
                    "edge_apps.apps.{name}: more than {MAX_APP_DOMAINS} domains"
                ));
            }
            let mut domains = Vec::new();
            for raw in &app.domains {
                let own = domain_name(raw).ok_or_else(|| {
                    format!("edge_apps.apps.{name}: {raw:?} is not a domain name")
                })?;
                if own == domain || own.ends_with(&under_edge) {
                    return Err(format!(
                        "edge_apps.apps.{name}: {own} is under the forwarder's own domain, which \
                         already names this app"
                    ));
                }
                if !seen.insert(own.clone()) {
                    return Err(format!("edge_apps: {own} is listed twice"));
                }
                domains.push(own);
            }
            apps.push(EdgeAppSettings {
                name: name.clone(),
                port: app.port,
                domains,
                step_aside: app.step_aside,
            });
        }
        // The connector's own door answers its name; an app must not claim it too.
        if let Some(public) = self.mcp_connector.public_url.as_deref()
            && let Some(host) = reqwest::Url::parse(public)
                .ok()
                .and_then(|u| u.domain().map(str::to_ascii_lowercase))
            && seen.contains(&host)
        {
            return Err(format!("edge_apps: {host} is the connector's public name"));
        }
        let directory_url = acme_directory_url("edge_apps", cfg.acme_directory.as_deref())?;
        let contact_email = cfg
            .contact_email
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map(|e| contact_address("edge_apps", e).map(str::to_string))
            .transpose()?;
        Ok(Some(EdgeAppsSettings {
            domain,
            directory_url,
            contact_email,
            apps,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(yaml: &str) -> HqConfig {
        HqConfig {
            edge_apps: serde_yaml::from_str(yaml).unwrap(),
            ..HqConfig::default()
        }
    }

    const BASE: &str = "domain: edge.example.com\nagree_to_ca_terms: true\n";

    fn refused(apps: &str) -> String {
        config(&format!("{BASE}apps: {apps}"))
            .edge_apps_settings()
            .unwrap_err()
    }

    #[test]
    fn nothing_is_served_until_an_app_is_listed() {
        assert_eq!(HqConfig::default().edge_apps_settings(), Ok(None));
        assert_eq!(config(BASE).edge_apps_settings(), Ok(None));
    }

    #[test]
    fn a_listed_app_gets_the_forwarders_name_and_the_owners_own() {
        let cfg = config(&format!(
            "{BASE}apps:\n  site: {{ port: 3000, domains: [Example.org, www.example.org] }}\n"
        ));
        let settings = cfg.edge_apps_settings().unwrap().unwrap();
        assert_eq!(
            settings.hosts(&settings.apps[0], "0123456789abcdef"),
            [
                "site-0123456789abcdef.edge.example.com",
                "example.org",
                "www.example.org"
            ]
        );
    }

    #[test]
    fn the_terms_the_domain_and_the_edition_are_required() {
        let apps = "apps: { site: { port: 3000 } }\n";
        let no_terms = config(&format!("domain: edge.example.com\n{apps}"));
        assert!(no_terms.edge_apps_settings().is_err());
        for domain in ["", "domain: localhost\n", "domain: 192.0.2.7\n"] {
            let cfg = config(&format!("{domain}agree_to_ca_terms: true\n{apps}"));
            assert!(cfg.edge_apps_settings().is_err(), "{domain:?}");
        }
        let mut lite = config(&format!("{BASE}{apps}"));
        lite.profile = super::super::Profile::Lite;
        assert!(lite.edge_apps_settings().unwrap_err().contains("lite"));
    }

    #[test]
    fn hqs_own_ports_are_never_published() {
        for port in [0, 22, 5555, 5678, 8022, 11434] {
            assert!(refused(&format!("{{ a: {{ port: {port} }} }}")).contains("never published"));
        }
        let mut moved = config(&format!("{BASE}apps: {{ a: {{ port: 6000 }} }}"));
        moved.ws_port = 6000;
        assert!(moved.edge_apps_settings().is_err(), "the web port moved");
    }

    #[test]
    fn hqs_own_app_is_served_only_when_asked_for_and_keeps_its_name_and_port() {
        let on = config(&format!("{BASE}hq: true\n"));
        let settings = on.edge_apps_settings().unwrap().unwrap();
        assert_eq!(
            settings.hosts(&settings.apps[0], "0123456789abcdef"),
            ["hq-0123456789abcdef.edge.example.com"]
        );
        assert_eq!(settings.apps[0].port, PHONE_DOOR_PORT);

        let refused = |yaml: &str| {
            config(&format!("{BASE}hq: true\n{yaml}"))
                .edge_apps_settings()
                .unwrap_err()
        };
        assert!(refused("apps: { hq: { port: 3000 } }\n").contains("HQ's own"));
        assert!(
            refused(&format!("apps: {{ a: {{ port: {PHONE_DOOR_PORT} }} }}\n"))
                .contains("never published")
        );
        assert!(refused("hq_port: 5678\n").contains("pick a free one"));
        // Off, nothing is written for an older build to choke on.
        let off = serde_yaml::to_string(&EdgeAppsConfig::default()).unwrap();
        assert!(!off.contains("hq"), "{off}");
    }

    #[test]
    fn names_and_domains_are_checked() {
        for name in ["Site", "-a", "a-", "a--b", "a.b", "a_b", ""] {
            assert!(!is_app_name(name), "{name:?}");
        }
        assert!(is_app_name("k-breeders2"));
        assert!(!is_app_name(&"a".repeat(MAX_APP_NAME + 1)));
        for domain in ["localhost", "192.0.2.7", "a b.example.org", "-.example.org"] {
            let apps = format!("{{ a: {{ port: 3000, domains: [\"{domain}\"] }} }}");
            assert!(refused(&apps).contains("domain name"), "{domain}");
        }
        assert!(
            refused("{ a: { port: 3000, domains: [x.edge.example.com] } }")
                .contains("forwarder's own")
        );
        assert!(
            refused(
                "{ a: { port: 3000, domains: [example.org] }, b: { port: 3001, domains: [example.org] } }"
            )
            .contains("twice")
        );
    }

    #[test]
    fn a_misspelled_key_is_an_error_and_not_a_silent_default() {
        assert!(serde_yaml::from_str::<EdgeAppsConfig>("agree_to_terms: true").is_err());
        assert!(serde_yaml::from_str::<EdgeAppsConfig>("apps: { a: { prot: 1 } }").is_err());
    }
}
