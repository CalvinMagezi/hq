//! The `edge:` section of `config.yaml`. Everything is off unless `enabled` is set.

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use figment::{
    Figment,
    providers::{Env, Format, Yaml},
};
use serde::{Deserialize, Serialize};

use crate::LABEL_BYTES;

const MIB: u64 = 1024 * 1024;
/// The most connections any one count may allow (a semaphore cannot hold more, and a million
/// descriptors is far past what a machine gives one process).
const MAX_COUNT: u64 = 1_000_000;
const MAX_SECONDS: u64 = 24 * 60 * 60;
const MAX_BYTES: u64 = 1024 * 1024 * MIB;
/// Most devices one name may list: enough for a chain, few enough that a visitor is not kept
/// waiting through all of them.
const MAX_CHAIN: usize = 5;
const HOSTNAME_MAX: usize = 253;
const LABEL_MAX: usize = 63;
/// The default UDP port for the iroh relay's address discovery (QUIC).
const RELAY_QUIC_PORT: u16 = 7842;

/// What `hq edge run` needs. Unknown keys are refused, so a typo in a security setting is an error
/// and not a silently ignored line.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EdgeConfig {
    /// Master switch. `hq edge run` refuses to start while it is false.
    pub enabled: bool,
    /// The edge domain. A device is reached at `<label>.<domain>`; every name under it must
    /// resolve to this machine.
    pub domain: String,
    /// The one TCP listener. Port 443 needs `CAP_NET_BIND_SERVICE` (the systemd unit grants it).
    pub listen: SocketAddr,
    /// Where the edge keeps its identity key, the device allowlist and the relay's certificate
    /// cache.
    pub dir: PathBuf,
    /// The UDP address of the edge's iroh endpoint. Set a fixed port to open it in a firewall.
    pub iroh_bind: SocketAddr,
    /// The relay URL the edge dials devices through. Left empty it is the co-hosted relay when
    /// that is on, and n0's public relays otherwise (development only: they are rate limited and
    /// not for production).
    pub relay_url: Option<String>,
    /// The relay the edge can host for the household.
    pub relay: RelayHostConfig,
    /// Relays other than the edge's own that a device may be dialed through. A device that
    /// registers can name its home relay, and the edge will connect to whatever is recorded, so
    /// only a relay named here is recorded; any other is ignored and the device is dialed through
    /// the edge's own relay. Empty by default.
    pub device_relays: Vec<String>,
    /// The owner's other forwarders, by the id `hq edge id` prints on each. The co-hosted relay
    /// lets them connect, so that each can reach a device whose home relay is this one. List each
    /// one's relay in `device_relays` too. Empty by default.
    pub other_edges: Vec<String>,
    /// Where `hq edge invite` listens while an invitation is open (UDP). The edge's own relay
    /// admits only registered devices, so the device that scans the QR code reaches the
    /// invitation directly: open this port in the firewall while inviting, or leave it at port 0
    /// and the one printed with the QR code.
    pub invite_bind: SocketAddr,
    /// Addresses to put in the invitation when the machine's own are not the ones a device can
    /// reach (a cloud machine behind NAT: its public `ip:port`, with `invite_bind` fixed).
    pub invite_advertise: Vec<SocketAddr>,
    /// Names of the owner's own, each sent to a device: `example.org` to that device's label (the
    /// first part of the name `hq edge list` shows), or to a list of labels, most preferred first.
    /// With a list, a device that does not answer, or closes without a byte, hands the visitor to
    /// the next one, so every device listed must serve the same site. The name must resolve to
    /// this machine, and each device ends TLS for it with its own certificate. Empty by default.
    pub domains: BTreeMap<String, Devices>,
    /// The edge's part in the hub lease: a voter, and one stable name for whichever device leads.
    pub hub: HubConfig,
    pub limits: LimitsConfig,
}

/// Where a name of the owner's own goes: one device, or several in the order they are preferred.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Devices {
    One(String),
    Chain(Vec<String>),
}

impl Devices {
    pub fn labels(&self) -> &[String] {
        match self {
            Self::One(label) => std::slice::from_ref(label),
            Self::Chain(labels) => labels,
        }
    }
}

impl From<&str> for Devices {
    fn from(label: &str) -> Self {
        Self::One(label.into())
    }
}

impl From<String> for Devices {
    fn from(label: String) -> Self {
        Self::One(label)
    }
}

/// The hub lease on the edge (`docs/HUB_LEASE.md`). Off by default.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HubConfig {
    pub enabled: bool,
    /// The one name label that reaches the leader, so `hq` is `hq.<domain>`. Every device that
    /// may lead must be on the device list and serve a certificate for this name; the connector
    /// URL on claude.ai then survives every move of the hub.
    pub alias: String,
}

impl Default for HubConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            alias: "hq".into(),
        }
    }
}

/// The co-hosted `iroh-relay`. Off by default.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RelayHostConfig {
    pub enabled: bool,
    /// The name the relay answers on, for example `relay.example.com`. It must resolve to this
    /// machine. The edge routes this server name to the relay, which ends TLS itself, so a
    /// Let's Encrypt challenge for it arrives on port 443 like any other connection.
    pub hostname: String,
    /// Contact address for Let's Encrypt.
    pub acme_email: String,
    /// Use Let's Encrypt's production directory. Staging (the default) issues certificates no
    /// client trusts, which is the safe way to try a setup before the rate limits apply.
    pub acme_production: bool,
    /// UDP address of the relay's QUIC address discovery, which helps devices find direct paths.
    /// `null` turns it off.
    pub quic_bind: Option<SocketAddr>,
}

/// Caps. A connection that breaks one is closed, never queued.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LimitsConfig {
    /// Total time from accept to a complete ClientHello.
    pub hello_timeout_secs: u64,
    /// Connections that have not finished their ClientHello, across all sources.
    pub max_pending: usize,
    /// The same, from one source address (one /64 for IPv6).
    pub max_pending_per_source: usize,
    /// Concurrent forwarded connections per device.
    pub max_connections_per_device: usize,
    /// Sustained bytes per second per device, both directions together.
    pub bytes_per_second: u64,
    /// Bytes a device may move at once before the rate applies.
    pub burst_bytes: u64,
    /// A forwarded connection with no bytes either way for this long is closed.
    pub idle_timeout_secs: u64,
    /// How long to wait for the device to accept a stream, and in all to set up one forwarded
    /// connection, redialing included.
    pub dial_timeout_secs: u64,
    /// How long a connection the edge already holds has to answer a new client's first flight
    /// before it is replaced. A path that died (a phone changed network) leaves the connection
    /// looking alive until QUIC's own timeout, which is far longer than this. At most half of
    /// `dial_timeout_secs` is used, so a redial always has time left.
    pub reply_timeout_secs: u64,
    /// For a name sent to several devices: how long one of them has to answer before the next is
    /// tried. The last one that may still answer gets `dial_timeout_secs`.
    pub failover_secs: u64,
    /// Concurrent connections to the co-hosted relay.
    pub max_relay_connections: usize,
}

impl Default for EdgeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            domain: String::new(),
            listen: SocketAddr::from(([0, 0, 0, 0], 443)),
            dir: default_dir(),
            iroh_bind: SocketAddr::from(([0, 0, 0, 0], 0)),
            relay_url: None,
            relay: RelayHostConfig::default(),
            device_relays: Vec::new(),
            other_edges: Vec::new(),
            invite_bind: SocketAddr::from(([0, 0, 0, 0], 0)),
            invite_advertise: Vec::new(),
            domains: BTreeMap::new(),
            hub: HubConfig::default(),
            limits: LimitsConfig::default(),
        }
    }
}

impl Default for RelayHostConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            hostname: String::new(),
            acme_email: String::new(),
            acme_production: false,
            quic_bind: Some(SocketAddr::from(([0, 0, 0, 0], RELAY_QUIC_PORT))),
        }
    }
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            hello_timeout_secs: 10,
            max_pending: 256,
            max_pending_per_source: 16,
            max_connections_per_device: 16,
            bytes_per_second: 2 * MIB,
            burst_bytes: MIB,
            idle_timeout_secs: 120,
            dial_timeout_secs: 10,
            reply_timeout_secs: 3,
            failover_secs: 4,
            max_relay_connections: 128,
        }
    }
}

impl LimitsConfig {
    pub fn hello_timeout(&self) -> Duration {
        Duration::from_secs(self.hello_timeout_secs)
    }
    pub fn idle_timeout(&self) -> Duration {
        Duration::from_secs(self.idle_timeout_secs)
    }
    pub fn failover(&self) -> Duration {
        Duration::from_secs(self.failover_secs)
    }
    pub fn dial_timeout(&self) -> Duration {
        Duration::from_secs(self.dial_timeout_secs)
    }
    pub fn reply_timeout(&self) -> Duration {
        Duration::from_secs(self.reply_timeout_secs)
    }
}

fn default_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".hq")
        .join("edge")
}

impl EdgeConfig {
    /// Reads the `edge:` section of the YAML file at `path` (a missing file is the defaults),
    /// with `HQ_EDGE__...` environment variables on top, as the rest of `hq` reads its config.
    pub fn load(path: &Path) -> Result<Self> {
        let mut figment = Figment::new();
        if path.exists() {
            figment = figment.merge(Yaml::file(path));
        }
        figment
            .merge(Env::prefixed("HQ_").split("__"))
            .focus("edge")
            .extract()
            .with_context(|| format!("reading the edge: section of {}", path.display()))
    }

    pub fn key_path(&self) -> PathBuf {
        self.dir.join("edge.key")
    }

    pub fn allowlist_path(&self) -> PathBuf {
        self.dir.join("devices.txt")
    }

    /// The edge's record of the newest hub term it promised.
    pub fn lease_path(&self) -> PathBuf {
        self.dir.join("hub-lease.json")
    }

    pub fn acme_cache_dir(&self) -> PathBuf {
        self.dir.join("relay-acme")
    }

    /// `edge.other_edges` as endpoint ids.
    pub fn other_edge_ids(&self) -> Result<Vec<iroh::EndpointId>> {
        self.other_edges
            .iter()
            .map(|id| {
                id.trim()
                    .parse()
                    .map_err(|_| anyhow::anyhow!("edge.other_edges: {id} is not an edge id"))
            })
            .collect()
    }

    /// Checks the settings `enabled: true` depends on. The listener never starts on a config this
    /// refuses.
    pub fn validate(&self) -> Result<()> {
        if !self.enabled {
            bail!("the edge is off: set edge.enabled: true to run it");
        }
        let domain = normalize_hostname(&self.domain).context(
            "edge.domain must be the domain devices are reached under, such as edge.example.com",
        )?;
        if domain.split('.').count() < 2 {
            bail!("edge.domain needs at least two labels, for example edge.example.com");
        }
        let limits = &self.limits;
        let counts = [
            ("max_pending", limits.max_pending as u64),
            (
                "max_pending_per_source",
                limits.max_pending_per_source as u64,
            ),
            (
                "max_connections_per_device",
                limits.max_connections_per_device as u64,
            ),
            ("max_relay_connections", limits.max_relay_connections as u64),
        ];
        for (name, value) in counts {
            if value == 0 || value > MAX_COUNT {
                bail!("edge.limits.{name} must be between 1 and {MAX_COUNT}");
            }
        }
        let seconds = [
            ("hello_timeout_secs", limits.hello_timeout_secs),
            ("idle_timeout_secs", limits.idle_timeout_secs),
            ("dial_timeout_secs", limits.dial_timeout_secs),
            ("reply_timeout_secs", limits.reply_timeout_secs),
            ("failover_secs", limits.failover_secs),
        ];
        for (name, value) in seconds {
            if value == 0 || value > MAX_SECONDS {
                bail!("edge.limits.{name} must be between 1 and {MAX_SECONDS}");
            }
        }
        for (name, value) in [
            ("bytes_per_second", limits.bytes_per_second),
            ("burst_bytes", limits.burst_bytes),
        ] {
            if value == 0 || value > MAX_BYTES {
                bail!("edge.limits.{name} must be between 1 and {MAX_BYTES}");
            }
        }
        self.validate_domains(&domain)?;
        self.other_edge_ids()?;
        for url in &self.device_relays {
            url.parse::<iroh::RelayUrl>()
                .with_context(|| format!("edge.device_relays: {url} is not a relay URL"))?;
        }
        if let Some(url) = &self.relay_url {
            url.parse::<iroh::RelayUrl>()
                .with_context(|| "edge.relay_url is not a relay URL")?;
        }
        if self.hub.enabled {
            let alias = self.hub.alias.trim();
            let label_ok = !alias.is_empty()
                && alias.len() <= LABEL_MAX
                && !alias.starts_with('-')
                && !alias.ends_with('-')
                && alias
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            if !label_ok {
                bail!("edge.hub.alias must be one lowercase name label, such as hq");
            }
            if looks_like_device_name(&format!("{alias}.{domain}"), &domain) {
                bail!("edge.hub.alias would look like a device name; choose a word such as hq");
            }
            if self.relay.enabled
                && normalize_hostname(&self.relay.hostname).ok().as_deref()
                    == Some(&format!("{alias}.{domain}"))
            {
                bail!("edge.hub.alias is the relay's name; choose another");
            }
        }
        if self.relay.enabled {
            let host = normalize_hostname(&self.relay.hostname)
                .context("edge.relay.hostname must be a name that resolves to this machine")?;
            if looks_like_device_name(&host, &domain) {
                bail!(
                    "edge.relay.hostname would shadow a device name; choose a name such as relay.{domain}"
                );
            }
            if self.relay.acme_email.trim().is_empty() || !self.relay.acme_email.contains('@') {
                bail!("edge.relay.acme_email must be an email address for Let's Encrypt");
            }
        }
        Ok(())
    }
}

impl EdgeConfig {
    /// `domains` as the router reads it: lowercased names to lowercased device labels, in order.
    pub(crate) fn own_names(&self) -> BTreeMap<String, Vec<String>> {
        self.domains
            .iter()
            .map(|(name, devices)| {
                (
                    name.trim().to_ascii_lowercase(),
                    devices
                        .labels()
                        .iter()
                        .map(|l| l.trim().to_ascii_lowercase())
                        .collect(),
                )
            })
            .collect()
    }

    fn validate_domains(&self, domain: &str) -> Result<()> {
        let own = self.own_names();
        if own.len() != self.domains.len() {
            bail!("edge.domains lists one name twice");
        }
        let relay = normalize_hostname(&self.relay.hostname).ok();
        for (name, labels) in &own {
            let name = normalize_hostname(name)
                .with_context(|| format!("edge.domains: {name} is not a hostname"))?;
            if name.split('.').count() < 2 {
                bail!("edge.domains: {name} needs at least two labels");
            }
            if name == domain || name.ends_with(&format!(".{domain}")) {
                bail!("edge.domains: {name} is under edge.domain, which already routes by name");
            }
            if self.relay.enabled && relay.as_deref() == Some(name.as_str()) {
                bail!("edge.domains: {name} is the relay's name");
            }
            if labels.is_empty() || labels.len() > MAX_CHAIN {
                bail!("edge.domains: {name} must list between 1 and {MAX_CHAIN} devices");
            }
            for (at, label) in labels.iter().enumerate() {
                if label.len() != LABEL_BYTES * 2 || !label.bytes().all(|b| b.is_ascii_hexdigit()) {
                    bail!(
                        "edge.domains: {name} must be sent to a device label ({} hex characters), \
                         as `hq edge list` shows it",
                        LABEL_BYTES * 2
                    );
                }
                if labels[..at].contains(label) {
                    bail!("edge.domains: {name} lists a device twice");
                }
            }
        }
        Ok(())
    }
}

/// Lowercases and checks a hostname: letters, digits and hyphens in dot-separated labels, no
/// trailing dot, no IP literal.
pub(crate) fn normalize_hostname(name: &str) -> Result<String> {
    let name = name.trim().to_ascii_lowercase();
    if name.is_empty() || name.len() > HOSTNAME_MAX {
        bail!("not a hostname");
    }
    for label in name.split('.') {
        let ok = !label.is_empty()
            && label.len() <= LABEL_MAX
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !ok {
            bail!("{name:?} is not a hostname");
        }
    }
    if name.parse::<std::net::IpAddr>().is_ok()
        || name.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        bail!("{name:?} is an address, not a hostname");
    }
    Ok(name)
}

fn looks_like_device_name(host: &str, domain: &str) -> bool {
    let Some(label) = host.strip_suffix(domain).and_then(|h| h.strip_suffix('.')) else {
        return false;
    };
    label.len() == LABEL_BYTES * 2 && label.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> EdgeConfig {
        EdgeConfig {
            enabled: true,
            domain: "edge.example.com".into(),
            ..EdgeConfig::default()
        }
    }

    #[test]
    fn everything_is_off_by_default() {
        let config = EdgeConfig::default();
        assert!(!config.enabled);
        assert!(!config.relay.enabled);
        assert!(
            config.validate().is_err(),
            "a default config must not start"
        );
    }

    #[test]
    fn a_minimal_config_validates() {
        on().validate().unwrap();
    }

    #[test]
    fn a_relay_that_would_shadow_a_device_is_refused() {
        let mut config = on();
        config.relay.enabled = true;
        config.relay.acme_email = "owner@example.com".into();
        config.relay.hostname = "0123456789abcdef.edge.example.com".into();
        assert!(config.validate().is_err());
        config.relay.hostname = "relay.edge.example.com".into();
        config.validate().unwrap();
    }

    #[test]
    fn a_name_of_the_owners_own_must_be_a_hostname_sent_to_a_device_label() {
        const LABEL: &str = "0123456789abcdef";
        let with = |name: &str, label: &str| {
            let mut config = on();
            config.domains.insert(name.into(), label.into());
            config.validate()
        };
        with("example.org", LABEL).unwrap();
        with("Www.Example.Org", LABEL).unwrap();
        for name in [
            "localhost",
            "192.0.2.7",
            "a b.org",
            "x.edge.example.com",
            "edge.example.com",
        ] {
            assert!(with(name, LABEL).is_err(), "{name}");
        }
        for label in ["", "0123", "zz23456789abcdef"] {
            assert!(with("example.org", label).is_err(), "{label:?}");
        }
        let mut twice = on();
        twice.domains.insert("example.org".into(), LABEL.into());
        twice.domains.insert("Example.org".into(), LABEL.into());
        assert!(twice.validate().is_err());
    }

    #[test]
    fn a_name_may_list_several_devices_in_order() {
        let chain = |labels: &str| {
            let yaml = format!(
                "enabled: true\ndomain: edge.example.com\ndomains:\n  example.org: {labels}\n"
            );
            let config: EdgeConfig = serde_yaml::from_str(&yaml).unwrap();
            config.validate().map(|()| config.own_names())
        };
        let own = chain("[aaaaaaaaaaaaaaaa, BBBBBBBBBBBBBBBB]").unwrap();
        assert_eq!(own["example.org"], ["aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb"]);
        // One label still reads as it always did.
        assert_eq!(chain("aaaaaaaaaaaaaaaa").unwrap()["example.org"].len(), 1);
        assert!(chain("[]").is_err());
        assert!(chain("[aaaaaaaaaaaaaaaa, AAAAAAAAAAAAAAAA]").is_err());
        assert!(chain("[aaaaaaaaaaaaaaaa, not-a-label]").is_err());
        let many: Vec<String> = (0..=MAX_CHAIN).map(|i| format!("{i:016x}")).collect();
        assert!(chain(&format!("[\"{}\"]", many.join("\", \""))).is_err());
    }

    #[test]
    fn zero_limits_and_bad_names_are_refused() {
        let mut config = on();
        config.limits.max_pending = 0;
        assert!(config.validate().is_err());
        let mut config = on();
        config.limits.max_connections_per_device = usize::MAX;
        assert!(
            config.validate().is_err(),
            "an absurd cap must not reach a semaphore"
        );
        let mut config = on();
        config.limits.hello_timeout_secs = u64::MAX;
        assert!(config.validate().is_err());
        for bad in [
            "",
            "edge",
            "10.0.0.1",
            "a..b.com",
            "-a.example.com",
            "a b.example.com",
        ] {
            let mut config = on();
            config.domain = bad.into();
            assert!(config.validate().is_err(), "{bad:?} should be refused");
        }
    }

    #[test]
    fn the_hub_is_off_by_default_and_its_alias_must_be_a_plain_label() {
        assert!(!on().hub.enabled);
        on().validate().unwrap();
        let hub = |alias: &str| {
            let mut config = on();
            config.hub.enabled = true;
            config.hub.alias = alias.into();
            config
        };
        hub("hq").validate().unwrap();
        hub("my-hq-2").validate().unwrap();
        for bad in [
            "",
            "HQ",
            "a.b",
            "-hq",
            "hq-",
            "h q",
            "0123456789abcdef",
            &"a".repeat(64),
        ] {
            assert!(hub(bad).validate().is_err(), "{bad:?} should be refused");
        }
        let mut shadow = hub("relay");
        shadow.relay.enabled = true;
        shadow.relay.acme_email = "owner@example.com".into();
        shadow.relay.hostname = "relay.edge.example.com".into();
        assert!(
            shadow.validate().is_err(),
            "the alias may not be the relay's name"
        );
    }

    #[test]
    fn unknown_keys_and_the_yaml_section_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(
            &path,
            "other: 1\nedge:\n  enabled: true\n  domain: edge.example.com\n  limits:\n    max_pending: 7\n",
        )
        .unwrap();
        let config = EdgeConfig::load(&path).unwrap();
        assert!(config.enabled);
        assert_eq!(config.limits.max_pending, 7);
        assert_eq!(config.limits.max_pending_per_source, 16);

        std::fs::write(&path, "edge:\n  enabeld: true\n").unwrap();
        assert!(EdgeConfig::load(&path).is_err(), "a typo must be an error");
    }
}
