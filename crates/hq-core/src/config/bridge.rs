use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, net::SocketAddr};

use super::mcp_connector::{DoorListen, DoorTarget};

/// Longest service name a stream may ask for.
pub const MAX_SERVICE_NAME: usize = 32;

/// The service a hub offers for its web app, and the one a laptop offers for its coding-agent
/// host (`docs/PAIRING.md`, "Services and forwards").
pub const HUB_WEB_SERVICE: &str = "web";
pub const HUB_GATE_SERVICE: &str = "gate";
/// The service a machine offers its model on, to its hubs only, when it shares the model.
pub const SHARED_MODEL_SERVICE: &str = "llm";
/// The service a machine offers its quick model on to a talk its hub is having, one talk at a time
/// (`hq_talk::loan`).
pub const TALK_MODEL_SERVICE: &str = "talk";
/// What the hub's socket to a machine's [`TALK_MODEL_SERVICE`] ends with, after the machine's name,
/// in the bridge folder.
pub const TALK_SOCKET_SUFFIX: &str = "-talk.sock";
/// Where the desktop app answers for its quick model, in the bridge folder. The socket is there only
/// while the owner has the switch in the talk window on.
pub const TALK_MODEL_SOCKET: &str = "talk-model.sock";
/// The most phones that may show one HQ.
pub const MAX_FOLLOWERS: usize = 4;

/// Where Ollama listens unless told otherwise.
pub const DEFAULT_MODEL_SERVER: &str = "127.0.0.1:11434";

/// What this machine offers its paired devices over the bridge, and which of theirs it reaches
/// through local ports. Empty by default: nothing is offered and nothing is forwarded.
/// Docs: `docs/PAIRING.md` ("Services and forwards").
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BridgeServicesConfig {
    /// Where the web server opens a second door for paired devices: a loopback `ip:port` that
    /// serves the web app, `/api`, `/ws` and `/mcp`, and never the connector's OAuth paths. Unset:
    /// no such door. The web server refuses to open it unless the web token is set.
    #[serde(default)]
    pub web_listen: Option<String>,

    /// Named services a paired device may open, each to a fixed loopback `ip:port` or an absolute
    /// unix socket path on this machine. The device names a service; it never names an address.
    #[serde(default)]
    pub services: BTreeMap<String, ServiceEntry>,

    /// Local ports that reach a paired device's service.
    #[serde(default)]
    pub forwards: Vec<BridgeForward>,

    /// Paired phones the owner lets show this HQ: each is handed the web sign-in as the service
    /// `hub-follow` (`docs/plans/hub-follow-and-failover.md`). Machine ids, as `hq bridge peers`
    /// lists them. Empty: nobody. Removing an id stops new asks; the token a follower already holds
    /// is ended by turning the web token over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub followers: Vec<String>,

    /// Paired devices that may keep a live copy of this hub's vault and database, ready to take
    /// over (`docs/plans/hub-follow-and-failover.md`, "Live copy"), as the service `hub-replica`.
    /// The copy is readable on that device, so this is a list of its own and naming a follower is
    /// not enough. Machine ids, as `hq bridge peers` lists them. Empty: nobody.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub standbys: Vec<String>,

    /// On a computer: the hub whose vault this one keeps a live copy of, under
    /// `<config folder>/standby-copy/`. The hub has to list this machine in its `standbys`. A
    /// phone needs no setting: it keeps a copy of the hub it shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standby_of: Option<String>,

    /// Paired devices that may ask this device how it is (battery, storage, memory, heat, network),
    /// as the service `device-facts` (`docs/plans/host-state-tools.md`, slice S3). Numbers and fixed
    /// words only; no app list, no network name, no place. Machine ids, as `hq bridge peers` lists
    /// them. Empty: nobody. A device only reads a phone's facts when that phone lists it here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts_peers: Vec<String>,

    /// Paired devices that may ask which apps this phone has (recent or installed, by name), as the
    /// service `device-apps` (`docs/plans/host-state-tools.md`, slice S6). Its own list, apart from
    /// `facts_peers`, because an app list says more about a person than a battery does. The phone's
    /// app drops banks, wallets and password managers before it answers. Machine ids, as `hq bridge
    /// peers` lists them. Empty: nobody.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps_peers: Vec<String>,

    /// Paired devices that may switch this phone's hotspot on or off and ask how it stands, as the
    /// service `hotspot` (`docs/POWER_CUTS.md`). A list of its own, because this one changes
    /// something on the phone. Machine ids, as `hq bridge peers` lists them. Empty: nobody.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hotspot_peers: Vec<String>,

    /// Lend this machine's model server to its hubs: the bridge offers it as the `llm` service,
    /// which only a peer pairing set up as this machine's hub (or the peer of a configured
    /// forward to a hub's `web`) may open. Unset: nothing is shared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_model: Option<ShareModel>,
}

/// The model server a machine lends to its hubs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ShareModel {
    /// The server's loopback `ip:port` or socket path. Default: Ollama's `127.0.0.1:11434`.
    #[serde(default = "default_model_server")]
    pub to: String,
    /// The model hubs should use. Unset: the first one the server lists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

fn default_model_server() -> String {
    DEFAULT_MODEL_SERVER.to_string()
}

impl Default for ShareModel {
    fn default() -> Self {
        Self {
            to: default_model_server(),
            model: None,
        }
    }
}

/// Where a service leads and who may open it: `name: addr` lets every paired device in,
/// `name: {to: addr, peers: [id, ...]}` only the devices listed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum ServiceEntry {
    Addr(String),
    Limited(LimitedService),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LimitedService {
    pub to: String,
    /// The machine ids (`hq bridge peers`) that may open this service.
    pub peers: Vec<String>,
}

impl ServiceEntry {
    pub fn to(&self) -> &str {
        match self {
            Self::Addr(to) | Self::Limited(LimitedService { to, .. }) => to,
        }
    }
}

impl From<String> for ServiceEntry {
    fn from(to: String) -> Self {
        Self::Addr(to)
    }
}

impl From<&str> for ServiceEntry {
    fn from(to: &str) -> Self {
        Self::Addr(to.to_string())
    }
}

/// A service with its address and peers checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedService {
    pub target: DoorTarget,
    /// `None`: every paired device. Otherwise only these machine ids, lowercase hex.
    pub peers: Option<Vec<String>>,
}

/// A machine id as `hq bridge peers` prints it: 64 hex digits.
const MACHINE_ID_LEN: usize = 64;

fn machine_id(text: &str) -> Option<String> {
    let id = text.trim().to_ascii_lowercase();
    (id.len() == MACHINE_ID_LEN && id.bytes().all(|b| b.is_ascii_hexdigit())).then_some(id)
}

/// One local port that reaches a service on a paired device.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BridgeForward {
    /// The paired device's machine id (`hq bridge peers`).
    pub peer: String,
    /// The service name on that device.
    pub service: String,
    /// Where this machine listens: a loopback `ip:port`, which any local process can open, or an
    /// absolute unix socket path in a directory only this user can enter, which only this user's
    /// processes can open (use it on a phone, where every app shares the loopback).
    pub listen: String,
    /// Give up on the device after this many seconds, and while it stays unreachable close new
    /// connections at once, trying it again in the background. For a service with a fallback,
    /// such as a model the backend chain can replace with another; unset, a connection waits for
    /// the device as long as a dial may take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_fast_secs: Option<u64>,
    /// `direct`: open new connections to the device only over a direct path (the same network,
    /// or a hole punched through), and end them at once while only a relay reaches it, so a
    /// prompt does not cross a metered link. The dial's handshake, keepalives and a stream already
    /// open when the path falls back may still use the relay. `any`, the default, takes whichever
    /// path there is.
    #[serde(default, skip_serializing_if = "ForwardWhen::is_any")]
    pub when: ForwardWhen,
}

/// Which paths a forward may use to reach its device.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ForwardWhen {
    #[default]
    Any,
    Direct,
}

impl ForwardWhen {
    pub fn is_any(&self) -> bool {
        *self == Self::Any
    }
}

/// Longest `fail_fast_secs`: past this a forward already waits that long without the option.
pub const MAX_FAIL_FAST_SECS: u64 = 20;

/// A forward with its address checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedForward {
    pub peer: String,
    pub service: String,
    pub listen: DoorTarget,
    pub fail_fast: Option<std::time::Duration>,
    pub direct_only: bool,
}

/// An empty list would shut the service to everyone, which is almost surely a mistake: say so.
fn checked_peers(name: &str, peers: &[String]) -> Result<Vec<String>, String> {
    if peers.is_empty() {
        return Err(format!(
            "bridge.services.{name}.peers: list at least one machine id, or use the `{name}: addr` form to let every paired device in"
        ));
    }
    peers
        .iter()
        .map(|p| {
            machine_id(p).ok_or_else(|| {
                format!("bridge.services.{name}.peers: {p:?} is not a machine id (64 hex digits, `hq bridge peers`)")
            })
        })
        .collect()
}

/// A service name is short lowercase ASCII, so it never needs escaping in logs or on the wire.
pub fn valid_service_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_SERVICE_NAME
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn loopback_port(text: &str, what: &str) -> Result<SocketAddr, String> {
    match DoorListen::parse(Some(text)) {
        Ok(DoorListen::Tcp(addr)) => Ok(addr),
        Ok(_) => Err(format!("{what}: {text:?} must be a loopback ip:port")),
        Err(e) => Err(format!("{what}: {e}")),
    }
}

impl BridgeServicesConfig {
    /// The paired-devices web door's address, checked.
    pub fn web_listen(&self) -> Result<Option<SocketAddr>, String> {
        self.web_listen
            .as_deref()
            .map(|t| loopback_port(t, "bridge.web_listen"))
            .transpose()
    }

    /// The services, checked: valid names, each target a loopback port or a socket path, and each
    /// peers list a non-empty list of machine ids.
    pub fn services(&self) -> Result<BTreeMap<String, CheckedService>, String> {
        let mut out = BTreeMap::new();
        for (name, entry) in &self.services {
            if !valid_service_name(name) {
                return Err(format!(
                    "bridge.services: {name:?} is not a service name (lowercase letters, digits and -, at most {MAX_SERVICE_NAME})"
                ));
            }
            let target = match DoorListen::parse(Some(entry.to())) {
                Ok(DoorListen::Default) => {
                    return Err(format!("bridge.services.{name}: an address is required"));
                }
                Ok(DoorListen::Tcp(addr)) => DoorTarget::Tcp(addr),
                Ok(DoorListen::Unix(path)) => DoorTarget::Unix(path),
                Err(e) => return Err(format!("bridge.services.{name}: {e}")),
            };
            let peers = match entry {
                ServiceEntry::Addr(_) => None,
                ServiceEntry::Limited(limited) => Some(checked_peers(name, &limited.peers)?),
            };
            out.insert(name.clone(), CheckedService { target, peers });
        }
        Ok(out)
    }

    /// The followers, checked: each a machine id, lowercased, without repeats, at most
    /// [`MAX_FOLLOWERS`].
    pub fn followers(&self) -> Result<Vec<String>, String> {
        if self.followers.len() > MAX_FOLLOWERS {
            return Err(format!(
                "bridge.followers: at most {MAX_FOLLOWERS} devices may show this HQ"
            ));
        }
        let mut out: Vec<String> = Vec::new();
        for p in &self.followers {
            let id = machine_id(p).ok_or_else(|| {
                format!(
                    "bridge.followers: {p:?} is not a machine id (64 hex digits, `hq bridge peers`)"
                )
            })?;
            if !out.contains(&id) {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// The devices that may keep a live copy, checked like [`Self::followers`].
    pub fn standbys(&self) -> Result<Vec<String>, String> {
        if self.standbys.len() > MAX_FOLLOWERS {
            return Err(format!(
                "bridge.standbys: at most {MAX_FOLLOWERS} devices may keep a copy"
            ));
        }
        let mut out: Vec<String> = Vec::new();
        for p in &self.standbys {
            let id = machine_id(p).ok_or_else(|| {
                format!(
                    "bridge.standbys: {p:?} is not a machine id (64 hex digits, `hq bridge peers`)"
                )
            })?;
            if !out.contains(&id) {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// The hub this machine keeps a copy of, checked.
    pub fn standby_of(&self) -> Result<Option<String>, String> {
        self.standby_of
            .as_deref()
            .map(|p| {
                machine_id(p).ok_or_else(|| {
                    format!(
                        "bridge.standby_of: {p:?} is not a machine id (64 hex digits, `hq bridge \
                         peers`)"
                    )
                })
            })
            .transpose()
    }

    /// The devices that may ask for this device's facts, checked like [`Self::followers`].
    pub fn facts_peers(&self) -> Result<Vec<String>, String> {
        if self.facts_peers.len() > MAX_FOLLOWERS {
            return Err(format!(
                "bridge.facts_peers: at most {MAX_FOLLOWERS} devices may ask how this one is"
            ));
        }
        let mut out: Vec<String> = Vec::new();
        for p in &self.facts_peers {
            let id = machine_id(p).ok_or_else(|| {
                format!(
                    "bridge.facts_peers: {p:?} is not a machine id (64 hex digits, `hq bridge peers`)"
                )
            })?;
            if !out.contains(&id) {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// The devices that may ask which apps this device has, checked like [`Self::followers`].
    pub fn apps_peers(&self) -> Result<Vec<String>, String> {
        if self.apps_peers.len() > MAX_FOLLOWERS {
            return Err(format!(
                "bridge.apps_peers: at most {MAX_FOLLOWERS} devices may ask which apps this one has"
            ));
        }
        let mut out: Vec<String> = Vec::new();
        for p in &self.apps_peers {
            let id = machine_id(p).ok_or_else(|| {
                format!(
                    "bridge.apps_peers: {p:?} is not a machine id (64 hex digits, `hq bridge peers`)"
                )
            })?;
            if !out.contains(&id) {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// The devices that may switch this phone's hotspot, checked like [`Self::followers`].
    pub fn hotspot_peers(&self) -> Result<Vec<String>, String> {
        if self.hotspot_peers.len() > MAX_FOLLOWERS {
            return Err(format!(
                "bridge.hotspot_peers: at most {MAX_FOLLOWERS} devices may switch its hotspot"
            ));
        }
        let mut out: Vec<String> = Vec::new();
        for p in &self.hotspot_peers {
            let id = machine_id(p).ok_or_else(|| {
                format!(
                    "bridge.hotspot_peers: {p:?} is not a machine id (64 hex digits, `hq bridge peers`)"
                )
            })?;
            if !out.contains(&id) {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// The shared model server's address, checked, when this machine shares its model. It may
    /// not also be configured by hand under `services`.
    pub fn shared_model(&self) -> Result<Option<DoorTarget>, String> {
        let Some(share) = &self.share_model else {
            return Ok(None);
        };
        if self.services.contains_key(SHARED_MODEL_SERVICE) {
            return Err(format!(
                "bridge.share_model and bridge.services.{SHARED_MODEL_SERVICE} both offer the model; keep one"
            ));
        }
        if share.model.as_deref().is_some_and(|m| m.trim().is_empty()) {
            return Err("bridge.share_model.model: leave it out or name a model".into());
        }
        match DoorListen::parse(Some(&share.to)) {
            Ok(DoorListen::Tcp(addr)) => Ok(Some(DoorTarget::Tcp(addr))),
            Ok(DoorListen::Unix(path)) => Ok(Some(DoorTarget::Unix(path))),
            Ok(DoorListen::Default) => Err("bridge.share_model.to: an address is required".into()),
            Err(e) => Err(format!("bridge.share_model.to: {e}")),
        }
    }

    /// The machine ids of configured forwards to a hub's `web`: hubs set up by hand.
    pub fn configured_hubs(&self) -> Vec<String> {
        self.forwards
            .iter()
            .filter(|f| f.service == HUB_WEB_SERVICE)
            .map(|f| f.peer.trim().to_string())
            .collect()
    }

    /// Where this machine reaches a paired hub's web app: the loopback address of the first
    /// forward to the `web` service. `None` when there is no such forward or the forwards are
    /// not valid.
    pub fn hub_web_listen(&self) -> Option<SocketAddr> {
        self.forwards()
            .ok()?
            .into_iter()
            .find_map(|f| match f.listen {
                DoorTarget::Tcp(addr) if f.service == HUB_WEB_SERVICE => Some(addr),
                _ => None,
            })
    }

    /// Whether this machine serves a hub: it offers its host gate and reaches the hub's web app,
    /// so HQ itself runs elsewhere (on the phone) and only coding agents run here.
    pub fn serves_hub(&self) -> bool {
        self.services.contains_key(HUB_GATE_SERVICE) && self.hub_web_listen().is_some()
    }

    /// The forwards, checked: valid service names, loopback listen ports or socket paths, none used
    /// twice.
    pub fn forwards(&self) -> Result<Vec<CheckedForward>, String> {
        let mut out: Vec<CheckedForward> = Vec::new();
        for f in &self.forwards {
            if !valid_service_name(&f.service) {
                return Err(format!(
                    "bridge.forwards: {:?} is not a service name",
                    f.service
                ));
            }
            if f.peer.trim().is_empty() {
                return Err("bridge.forwards: peer is required".into());
            }
            let listen = match DoorListen::parse(Some(&f.listen)) {
                Ok(DoorListen::Tcp(addr)) => DoorTarget::Tcp(addr),
                Ok(DoorListen::Unix(path)) => DoorTarget::Unix(path),
                Ok(DoorListen::Default) => {
                    return Err("bridge.forwards: listen is required".into());
                }
                Err(e) => return Err(format!("bridge.forwards: {e}")),
            };
            if out.iter().any(|o| o.listen == listen) {
                return Err(format!("bridge.forwards: {listen} is listed twice"));
            }
            let fail_fast = match f.fail_fast_secs {
                None => None,
                Some(secs @ 1..=MAX_FAIL_FAST_SECS) => Some(std::time::Duration::from_secs(secs)),
                Some(secs) => {
                    return Err(format!(
                        "bridge.forwards: fail_fast_secs {secs} must be between 1 and {MAX_FAIL_FAST_SECS}"
                    ));
                }
            };
            out.push(CheckedForward {
                fail_fast,
                direct_only: f.when == ForwardWhen::Direct,
                peer: f.peer.trim().to_string(),
                service: f.service.clone(),
                listen,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(yaml: &str) -> BridgeServicesConfig {
        serde_yaml::from_str(yaml).unwrap()
    }

    #[test]
    fn empty_by_default() {
        let c = BridgeServicesConfig::default();
        assert_eq!(c.web_listen().unwrap(), None);
        assert!(c.services().unwrap().is_empty());
        assert!(c.forwards().unwrap().is_empty());
    }

    #[test]
    fn services_point_at_loopback_ports_or_socket_paths_only() {
        let ok = parse("services:\n  web: 127.0.0.1:5690\n  gate: /run/hq/gate.sock\n");
        let s = ok.services().unwrap();
        assert_eq!(
            s["web"].target,
            DoorTarget::Tcp("127.0.0.1:5690".parse().unwrap())
        );
        assert_eq!(
            s["gate"].target,
            DoorTarget::Unix("/run/hq/gate.sock".into())
        );
        assert_eq!(s["web"].peers, None);
        for bad in [
            "services:\n  web: 0.0.0.0:5690\n",
            "services:\n  web: 192.168.1.2:80\n",
            "services:\n  web: 127.0.0.1:0\n",
            "services:\n  web: relative.sock\n",
            "services:\n  web: \"\"\n",
            "services:\n  Web: 127.0.0.1:5690\n",
            "services:\n  \"a b\": 127.0.0.1:5690\n",
        ] {
            assert!(parse(bad).services().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_service_may_name_the_peers_that_open_it() {
        let id = "ab".repeat(32);
        let yaml = format!(
            "services:\n  web: 127.0.0.1:5690\n  llm:\n    to: 127.0.0.1:11434\n    peers: [\"{}\"]\n",
            id.to_uppercase()
        );
        let config = parse(&yaml);
        let s = config.services().unwrap();
        assert_eq!(
            s["web"].peers, None,
            "the plain form still admits every peer"
        );
        assert_eq!(s["llm"].peers, Some(vec![id.clone()]), "ids are lowercased");
        assert_eq!(
            serde_yaml::from_str::<BridgeServicesConfig>(&serde_yaml::to_string(&config).unwrap())
                .unwrap(),
            config,
            "both forms survive a write"
        );
        for bad in [
            "services:\n  llm:\n    to: 127.0.0.1:11434\n    peers: []\n".to_string(),
            "services:\n  llm:\n    to: 127.0.0.1:11434\n    peers: [abc]\n".to_string(),
            format!("services:\n  llm:\n    to: 0.0.0.0:11434\n    peers: [\"{id}\"]\n"),
        ] {
            assert!(parse(&bad).services().is_err(), "{bad}");
        }
        for unparsable in [
            format!("services:\n  llm:\n    to: 127.0.0.1:11434\n    peer: [\"{id}\"]\n"),
            "services:\n  llm:\n    to: 127.0.0.1:11434\n".to_string(),
        ] {
            assert!(
                serde_yaml::from_str::<BridgeServicesConfig>(&unparsable).is_err(),
                "{unparsable}"
            );
        }
    }

    #[test]
    fn a_forward_takes_any_path_unless_told_direct() {
        let with = |when: &str| {
            parse(&format!(
                "forwards:\n  - peer: abc\n    service: llm\n    listen: 127.0.0.1:47600\n{when}"
            ))
        };
        assert!(!with("").forwards().unwrap()[0].direct_only);
        assert!(!with("    when: any\n").forwards().unwrap()[0].direct_only);
        let direct = with("    when: direct\n");
        assert!(direct.forwards().unwrap()[0].direct_only);
        assert!(
            serde_yaml::to_string(&direct)
                .unwrap()
                .contains("when: direct")
        );
        assert!(!serde_yaml::to_string(&with("")).unwrap().contains("when"));
        assert!(serde_yaml::from_str::<BridgeServicesConfig>(
            "forwards:\n  - peer: abc\n    service: llm\n    listen: 127.0.0.1:47600\n    when: lan\n"
        )
        .is_err());
    }

    #[test]
    fn a_shared_model_defaults_to_ollama_and_is_not_offered_twice() {
        let plain = parse("share_model: {}\n");
        assert_eq!(
            plain.shared_model().unwrap(),
            Some(DoorTarget::Tcp(DEFAULT_MODEL_SERVER.parse().unwrap()))
        );
        assert_eq!(plain.share_model.as_ref().unwrap().model, None);
        assert_eq!(parse("").shared_model().unwrap(), None);
        for bad in [
            "share_model:\n  to: 0.0.0.0:11434\n",
            "share_model:\n  model: \" \"\n",
            "share_model: {}\nservices:\n  llm: 127.0.0.1:11434\n",
        ] {
            assert!(parse(bad).shared_model().is_err(), "{bad}");
        }
        let hubs = parse(
            "forwards:\n  - peer: \" abc \"\n    service: web\n    listen: 127.0.0.1:47480\n  - peer: def\n    service: gate\n    listen: 127.0.0.1:47490\n",
        );
        assert_eq!(hubs.configured_hubs(), vec!["abc".to_string()]);
    }

    #[test]
    fn fail_fast_is_off_unless_set_and_bounded_when_it_is() {
        let with = |secs: &str| {
            parse(&format!(
                "forwards:\n  - peer: abc\n    service: llm\n    listen: 127.0.0.1:47600\n{secs}"
            ))
            .forwards()
        };
        assert_eq!(with("").unwrap()[0].fail_fast, None);
        assert_eq!(
            with("    fail_fast_secs: 3\n").unwrap()[0].fail_fast,
            Some(std::time::Duration::from_secs(3))
        );
        for bad in ["0", "21"] {
            assert!(
                with(&format!("    fail_fast_secs: {bad}\n")).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn forwards_listen_on_loopback_once_each() {
        let ok = parse(
            "forwards:\n  - peer: abc\n    service: web\n    listen: 127.0.0.1:47480\n  - peer: abc\n    service: llm\n    listen: /data/hq/bridge/llm.sock\n",
        );
        let forwards = ok.forwards().unwrap();
        assert_eq!(
            forwards[0].listen,
            DoorTarget::Tcp("127.0.0.1:47480".parse().unwrap())
        );
        assert_eq!(
            forwards[1].listen,
            DoorTarget::Unix("/data/hq/bridge/llm.sock".into())
        );
        assert_eq!(
            ok.hub_web_listen(),
            Some("127.0.0.1:47480".parse().unwrap())
        );
        for bad in [
            "forwards:\n  - peer: abc\n    service: web\n    listen: 0.0.0.0:47480\n",
            "forwards:\n  - peer: abc\n    service: web\n    listen: x.sock\n",
            "forwards:\n  - peer: abc\n    service: web\n    listen: \"\"\n",
            "forwards:\n  - {peer: a, service: web, listen: /s/a.sock}\n  - {peer: b, service: llm, listen: \"unix:/s/a.sock\"}\n",
            "forwards:\n  - peer: \" \"\n    service: web\n    listen: 127.0.0.1:1\n",
            "forwards:\n  - peer: a\n    service: WEB\n    listen: 127.0.0.1:1\n",
            "forwards:\n  - {peer: a, service: web, listen: \"127.0.0.1:1\"}\n  - {peer: b, service: gate, listen: \"127.0.0.1:1\"}\n",
        ] {
            assert!(parse(bad).forwards().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_laptop_serves_a_hub_when_it_offers_the_gate_and_reaches_the_web_app() {
        let hub = parse(
            "services:\n  gate: 127.0.0.1:7747\nforwards:\n  - peer: abc\n    service: web\n    listen: 127.0.0.1:47480\n",
        );
        assert!(hub.serves_hub());
        assert_eq!(
            hub.hub_web_listen(),
            Some("127.0.0.1:47480".parse().unwrap())
        );
        let no_forward = parse("services:\n  gate: 127.0.0.1:7747\n");
        assert!(!no_forward.serves_hub());
        let no_gate = parse("forwards:\n  - {peer: a, service: web, listen: \"127.0.0.1:1\"}\n");
        assert!(!no_gate.serves_hub());
        assert_eq!(
            no_gate.hub_web_listen(),
            Some("127.0.0.1:1".parse().unwrap())
        );
        assert!(!BridgeServicesConfig::default().serves_hub());
    }

    #[test]
    fn the_web_door_is_a_loopback_port() {
        assert!(parse("web_listen: 127.0.0.1:5690\n").web_listen().is_ok());
        assert!(parse("web_listen: 0.0.0.0:5690\n").web_listen().is_err());
        assert!(parse("web_listen: /tmp/web.sock\n").web_listen().is_err());
    }

    #[test]
    fn unknown_keys_are_refused() {
        assert!(serde_yaml::from_str::<BridgeServicesConfig>("servics: {}\n").is_err());
    }
    #[test]
    fn a_copy_is_named_apart_from_following() {
        let id = "a".repeat(64);
        let c = parse(&format!(
            "standbys: [\"{id}\", \"{}\"]\nstandby_of: \"{id}\"\n",
            id.to_uppercase()
        ));
        assert_eq!(c.standbys().unwrap(), vec![id.clone()]);
        assert_eq!(c.standby_of().unwrap(), Some(id.clone()));
        assert!(c.followers().unwrap().is_empty());
        assert!(parse("standbys: [nope]\n").standbys().is_err());
        assert!(parse("standby_of: nope\n").standby_of().is_err());
    }

    #[test]
    fn followers_are_checked_machine_ids_without_repeats() {
        let id = "ab".repeat(32);
        let c = parse(&format!(
            "followers: [\"{id}\", \"{}\"]\n",
            id.to_uppercase()
        ));
        assert_eq!(c.followers().unwrap(), vec![id.clone()]);
        assert!(
            BridgeServicesConfig::default()
                .followers()
                .unwrap()
                .is_empty()
        );
        assert!(parse("followers: [nope]\n").followers().is_err());
        let many = (0..=MAX_FOLLOWERS)
            .map(|n| format!("{n:064x}"))
            .collect::<Vec<_>>()
            .join(", ");
        assert!(
            parse(&format!("followers: [{many}]\n"))
                .followers()
                .is_err()
        );
    }
}
