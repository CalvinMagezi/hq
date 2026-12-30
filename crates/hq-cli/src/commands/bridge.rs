//! `hq bridge`: pair this machine with another by QR code and reach it by key afterwards
//! (`docs/PAIRING.md`). Built only with the `bridge` feature, and nothing here runs at start-up:
//! a command opens a listener when it is run and closes it when it ends.

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Subcommand};
use hq_bridge::{
    Bridge, BridgeConfig, EdgeDoor, EndpointId, JoinResult, RelayMode, Role, SetupConfig, Ticket,
    Tuning,
    code::printable,
    echo, echo_handler, qr,
    setup::{SVC_GATE, SVC_WEB},
};
use hq_core::config::{DoorListen, DoorTarget, HqConfig};
use hq_db::{Database, bridge as peers};
use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const DEFAULT_BIND: &str = "0.0.0.0:0";
const KEY_FILE: &str = "bridge.key";
const BRIDGE_SUBDIR: &str = "bridge";
/// How long one question to the lent model server may take: it is on this machine.
const MODEL_SERVER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// How often the lent model server is asked again.
const MODEL_SERVER_RECHECK: std::time::Duration = std::time::Duration::from_secs(60);
const DEFAULT_NAME: &str = "hq";
const DEFAULT_PINGS: usize = 5;
const SHOWN_CHARS: usize = 120;
const MIN_TTL_SECS: u64 = 10;
const MAX_TTL_SECS: u64 = 3_600;
/// A pasted link is a few hundred characters; this is far more than any ticket.
const LINK_READ_MAX: u64 = 4_096;
/// How long a hub that just paired waits for the machine's setup.
const SETUP_WAIT: Duration = Duration::from_secs(60);
/// Any host name: only the directory of `gate_key_path` is wanted.
const KEY_DIR_PROBE: &str = "probe";

/// This machine's part in setup after pairing (`docs/PAIRING.md`, "What pairing sets up").
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum RoleArg {
    /// Runs coding agents for a hub: offers its host gate, and sets itself up with the hub
    Machine,
    /// Holds HQ, like the phone app: offers its web app and `/mcp`, and answers setup
    Hub,
}

#[derive(Args, Clone, Default)]
pub struct NetArgs {
    /// How the two machines find each other besides a direct path: auto (the default: the relay
    /// of the edge this device registered with, else the relay the paired devices were paired
    /// through, else none), none, default (n0's public relays, meant for development and testing
    /// only) or a relay URL
    #[arg(long)]
    relay: Option<String>,
    /// Where the registered edge's streams are piped when this machine serves: a unix socket path
    /// or a loopback ip:port. By default the connector door (`mcp_connector.tls.door_listen`, else
    /// a private socket under the vault's `_data/connector_door`). `off` does not accept the edge
    /// protocol at all
    #[arg(long, value_name = "PATH|ADDR|off")]
    edge_door: Option<String>,
    /// Where this machine listens (repeatable; default: every address, any port)
    #[arg(long)]
    bind: Vec<SocketAddr>,
    /// This machine's long-term key (default: ~/.hq/bridge/bridge.key)
    #[arg(long, hide = true)]
    key: Option<PathBuf>,
    /// What this machine is called to the machines it pairs with
    #[arg(long)]
    name: Option<String>,
    /// Leave this machine's IP addresses out of tickets and cards: smaller, and they show no
    /// address, but the other side then needs a relay to find the direct path
    #[arg(long)]
    no_addrs: bool,
    /// This machine's part in setup after pairing: machine (the default, except for `run`) or
    /// hub (the default for `run`, the phone app's helper)
    #[arg(long = "as", value_enum)]
    role: Option<RoleArg>,
}

impl NetArgs {
    fn relay_or<'a>(&'a self, default: &'a str) -> &'a str {
        self.relay.as_deref().unwrap_or(default)
    }

    fn role_or(&self, default: Role) -> Role {
        match self.role {
            Some(RoleArg::Machine) => Role::Machine,
            Some(RoleArg::Hub) => Role::Hub,
            None => default,
        }
    }
}

#[derive(Subcommand)]
pub enum BridgeAction {
    /// Show a pairing link and QR code and wait for one device. Type the six digits the other
    /// device shows; it is paired only if they match
    Pair {
        #[command(flatten)]
        net: NetArgs,
        /// How long the ticket works, in seconds
        #[arg(long, default_value_t = hq_bridge::code::DEFAULT_TTL.as_secs(),
              value_parser = clap::value_parser!(u64).range(MIN_TTL_SECS..=MAX_TTL_SECS))]
        ttl: u64,
        /// Set this computer up to run helpers for the phone, all in one go: turn on the host's
        /// gate on loopback, run the host and then `hq bridge serve` as login services, name this
        /// computer after itself and use the phone app's relay unless --relay names another.
        /// This is the default for a computer (not for `--as hub`); `--no-setup` turns it off
        #[arg(long)]
        setup: bool,
        /// Only pair: leave the host, its gate and the login services as they are
        #[arg(long, conflicts_with = "setup")]
        no_setup: bool,
    },
    /// Pair with the machine that shows a link (from its QR code or copied text)
    Join {
        /// The link. Leave it out, or give -, to paste it on standard input: a link on the
        /// command line is visible to every user of this machine for as long as the command runs
        link: Option<String>,
        #[command(flatten)]
        net: NetArgs,
        /// Set this computer up to run helpers, as `hq bridge pair --setup` does. This is the
        /// default for a computer (not for `--as hub`); `--no-setup` turns it off
        #[arg(long)]
        setup: bool,
        /// Only pair: leave the host, its gate and the login services as they are
        #[arg(long, conflicts_with = "setup")]
        no_setup: bool,
    },
    /// Register this device with an `hq edge`: scan or paste the link its `hq edge invite` shows.
    /// The person at the edge types the six digits this machine shows. Afterwards the edge can
    /// reach this device's connector door, and nothing else
    Register {
        /// The link. Leave it out, or give -, to paste it on standard input
        link: Option<String>,
        /// Replace the edge this device is already registered with. Without it, a registered
        /// device is left as it is: a pasted link must not swap the real edge for another
        #[arg(long, conflicts_with = "also")]
        replace: bool,
        /// Register with a further edge and keep the ones this device has, so that one edge
        /// stopping does not take its names down
        #[arg(long)]
        also: bool,
        #[command(flatten)]
        net: NetArgs,
    },
    /// Show the edges this device is registered with
    Edge {
        #[arg(long)]
        json: bool,
    },
    /// Forget every edge, or the one named. A running `serve` stops serving it at its next stream
    ForgetEdge {
        /// The edge's id, as `hq bridge edge` shows it
        id: Option<String>,
    },
    /// Keep this machine reachable by its paired peers until interrupted: the echo service, the
    /// services in `bridge.services` and the local ports in `bridge.forwards`
    Serve {
        #[command(flatten)]
        net: NetArgs,
    },
    /// How old the standby copy of the vault is: the one kept here, and the ones other devices
    /// keep of this HQ
    Standby {
        /// Write the copy kept here out as a vault in this new folder, to take over from it
        #[arg(long)]
        export: Option<PathBuf>,
    },
    /// Connect to a paired peer by its key and time a few round trips
    Ping {
        /// The peer's id, from `hq bridge peers`
        peer: String,
        #[arg(long, default_value_t = DEFAULT_PINGS)]
        count: usize,
        #[command(flatten)]
        net: NetArgs,
    },
    /// Walk the chain that makes this computer a working helper host (paired, set up, gate, host,
    /// service, hub reachable) and stop at the first layer that fails, with the command that fixes
    /// it. Exits 1 when a layer fails
    Doctor,
    /// List the paired machines
    Peers {
        /// Include revoked ones
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// The phone app's helper: keep this machine reachable by its paired peers and take commands
    /// as JSON lines on standard input, answering on standard output (`docs/HQ_MOBILE.md`). It
    /// ends when its input does. Not meant to be typed by hand
    Run {
        #[command(flatten)]
        net: NetArgs,
    },
    /// Finish taking HQ over on this phone, on the hub's restored vault before it is swapped in
    /// (the phone app runs it): keep this phone's own pairings, claim HQ, let the old hub show it
    TakeOver {
        /// The vault this phone is about to replace
        #[arg(long)]
        from: PathBuf,
        /// The device id of the phone that held HQ
        #[arg(long)]
        hub: Option<String>,
        /// Let that phone keep a live copy of this HQ once it is back (the app passes it when the
        /// take-over is from the live copy)
        #[arg(long, requires = "hub")]
        keep_copy: bool,
        #[command(flatten)]
        net: NetArgs,
    },
    /// Revoke a peer. A running `serve` stops serving it at its next request; the bridge of a
    /// running daemon closes its connections at once when it revokes through its own API
    Revoke { id: String },
}

fn key_path(net: &NetArgs) -> Result<PathBuf> {
    if let Some(key) = &net.key {
        return Ok(key.clone());
    }
    let dir = dirs::home_dir()
        .ok_or_else(|| anyhow!("no home directory; pass --key"))?
        .join(".hq")
        .join(BRIDGE_SUBDIR);
    std::fs::create_dir_all(&dir)?;
    set_private(&dir)?;
    Ok(dir.join(KEY_FILE))
}

#[cfg(unix)]
fn set_private(dir: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// What the relay flag means when it is not given: `auto`.
const DEFAULT_RELAY: &str = "auto";

/// `auto` becomes the registered edge's relay; else the relay the paired peers were paired
/// through (the one most of them list, the most recently paired winning a tie); else `none`.
/// Everything else is as given, so `--relay none` still means no relay.
///
/// A machine that is started with no flag used to run with no relay at all, so a hub that came
/// back on a new port (an update, a changed network) could not be found again although the peer
/// row already listed the relay it had been paired through.
fn resolve_relay(text: &str, db: &Database) -> Result<String> {
    if text != "auto" {
        return Ok(text.to_string());
    }
    if let Some(relay) = edge_relays(db)?.into_iter().next() {
        return Ok(relay);
    }
    Ok(peer_relay(&peers::list(db, false)?).unwrap_or_else(|| "none".to_string()))
}

/// The relay URL the most active peers list. A peer's relay list is the home relay it was
/// reachable through when it paired, so it is a relay that peer chose, not one picked here.
fn peer_relay(peers: &[peers::Peer]) -> Option<String> {
    let mut seen: Vec<(&str, usize, i64)> = Vec::new();
    for peer in peers.iter().filter(|p| p.is_active()) {
        for url in peer.relays.iter().filter(|u| u.starts_with("http")) {
            match seen.iter_mut().find(|(u, ..)| u == url) {
                Some(entry) => {
                    entry.1 += 1;
                    entry.2 = entry.2.max(peer.paired_at);
                }
                None => seen.push((url, 1, peer.paired_at)),
            }
        }
    }
    seen.into_iter()
        .max_by_key(|(_, count, paired)| (*count, *paired))
        .map(|(url, ..)| url.to_string())
}

/// [`relay_mode`], except that naming one edge's relay means every registered edge's relay: the
/// bridge then stays on whichever of them answers, so a device is still found when one edge stops.
fn edge_relay_mode(text: &str, db: &Database) -> Result<RelayMode> {
    let relays = edge_relays(db)?;
    let named = text.trim_end_matches('/');
    if relays.len() < 2 || !relays.iter().any(|r| r.trim_end_matches('/') == named) {
        return relay_mode(text);
    }
    let urls = relays
        .iter()
        .map(|r| r.parse().context("an edge's relay is not a relay URL"))
        .collect::<Result<Vec<_>>>()?;
    Ok(RelayMode::custom(urls))
}

/// The relays the registered edges offer, the first edge's first, each once.
fn edge_relays(db: &Database) -> Result<Vec<String>> {
    let mut relays: Vec<String> = peers::edges(db)?
        .into_iter()
        .filter_map(|e| e.relay)
        .collect();
    let mut seen = std::collections::HashSet::new();
    relays.retain(|r| seen.insert(r.trim_end_matches('/').to_string()));
    Ok(relays)
}

pub(crate) fn relay_mode(text: &str) -> Result<RelayMode> {
    match text {
        "none" => Ok(RelayMode::Disabled),
        "default" => {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "note: n0's public relays are for development and testing, not for production."
            );
            Ok(RelayMode::Default)
        }
        url => Ok(RelayMode::custom([url
            .parse()
            .context("--relay is none, default or a relay URL")?])),
    }
}

fn device_name(net: &NetArgs) -> String {
    net.name
        .clone()
        .unwrap_or_else(|| std::env::var("HOSTNAME").unwrap_or_else(|_| DEFAULT_NAME.to_string()))
}

/// Where a serving machine pipes the registered edge's streams: `--edge-door`, else the connector
/// door's address from the config, else its default (a private socket under the vault). Only the
/// connector's door: a socket path or a loopback address with a fixed port, nothing else on this
/// machine or beyond it.
fn edge_door(net: &NetArgs) -> Result<Option<EdgeDoor>> {
    edge_door_with(net, HqConfig::load().ok().as_ref())
}

/// [`edge_door`] with the configuration given, so a test does not read the machine's own.
fn edge_door_with(net: &NetArgs, config: Option<&HqConfig>) -> Result<Option<EdgeDoor>> {
    if net.edge_door.as_deref() == Some("off") {
        return Ok(None);
    }
    let asked = net
        .edge_door
        .clone()
        .or_else(|| config.and_then(|c| c.mcp_connector.tls.door_listen.clone()));
    let listen = DoorListen::parse(asked.as_deref()).map_err(|e| anyhow!("--edge-door: {e}"))?;
    let vault = config.map(|c| c.vault_path.clone()).unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_default()
            .join(".hq")
            .join("vault")
    });
    let target = match listen.resolve(&vault) {
        DoorTarget::Unix(path) => hq_bridge::DoorTarget::Unix(path),
        DoorTarget::Tcp(addr) => hq_bridge::DoorTarget::Tcp(addr),
    };
    Ok(Some(EdgeDoor::new(target)))
}

/// The services in `bridge.services`, checked, or `None` when there are none. A service may not
/// lead to the main web port: paired devices get the web app through `bridge.web_listen`, the door
/// that keeps the connector's paths and credentials out.
fn bridge_services(
    config: Option<&HqConfig>,
    role: Option<Role>,
) -> Result<Option<hq_bridge::Services>> {
    let Some(config) = config else {
        return Ok(None);
    };
    // What setup offers, unless the config names that service itself; the shared check then
    // validates both alike.
    let offered = match role {
        Some(Role::Machine) => loopback_gate(config).map(|a| (SVC_GATE, a)),
        Some(Role::Hub) => config
            .bridge
            .web_listen()
            .ok()
            .flatten()
            .map(|a| (SVC_WEB, a)),
        None => None,
    };
    let mut bridge = config.bridge.clone();
    if let Some((name, addr)) = offered {
        bridge
            .services
            .entry(name.to_string())
            .or_insert_with(|| addr.to_string().into());
    }
    let services = hq_bridge::services_from_config(&bridge, config.ws_port)?;
    if role != Some(Role::Machine) {
        return Ok(services);
    }
    let dir = HqConfig::hq_dir().join(BRIDGE_SUBDIR);
    Ok(Some(hq_bridge::offer_talk_model(services, &dir, &bridge)))
}

/// The host gate's address when the hub can use it through the bridge: on loopback, and admitting
/// that loopback address (bridge traffic arrives from it). The owner's gate is never moved here.
fn loopback_gate(config: &HqConfig) -> Option<SocketAddr> {
    let host = &config.agent_host;
    let addr: SocketAddr = host.gate_listen.as_deref()?.parse().ok()?;
    let admitted = host
        .gate_allowed_sources
        .iter()
        .any(|a| a.parse::<std::net::IpAddr>().ok() == Some(addr.ip()));
    (addr.ip().is_loopback() && addr.port() != 0 && admitted).then_some(addr)
}

/// What this machine brings to setup, from the config. Every path is the one HQ already uses.
/// Where a hub keeps its gate keys, one per machine.
fn gate_key_dir() -> PathBuf {
    hq_tools::agent_host::gate_key_path(KEY_DIR_PROBE)
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default()
}

fn setup_config(config: Option<&HqConfig>, role: Role) -> SetupConfig {
    let fallback = HqConfig::default();
    let config = config.unwrap_or(&fallback);
    let host = &config.agent_host;
    let mut cfg = SetupConfig::new(
        role,
        hq_tools::agent_host::gate_authorized_keys_path(host),
        gate_key_dir(),
    );
    cfg.gate = role == Role::Machine && loopback_gate(config).is_some();
    cfg.web = role == Role::Hub && matches!(config.bridge.web_listen(), Ok(Some(_)));
    cfg.reserved_names = host.hosts.keys().cloned().collect();
    cfg.reserved_names
        .extend(config.remote_mcp.iter().map(|s| s.name.clone()));
    let forwards = config.bridge.forwards().unwrap_or_default();
    cfg.reserved_ports = forwards
        .iter()
        .filter_map(|f| match f.listen {
            DoorTarget::Tcp(addr) => Some(addr.port()),
            DoorTarget::Unix(_) => None,
        })
        .collect();
    cfg.configured_forwards = forwards
        .into_iter()
        .map(|f| (hq_bridge::setup::canonical_id(&f.peer), f.service))
        .collect();
    cfg
}

/// One line on what a machine without a usable gate is missing, so the hub can reach it.
fn gate_hint(config: Option<&HqConfig>, role: Role) {
    if role == Role::Machine && config.and_then(loopback_gate).is_none() {
        eprintln!(
            "note: the host gate is not offered to the hub. Set agent_host.gate_listen to a loopback address (127.0.0.1:<port>) with that address in agent_host.gate_allowed_sources, and run `hq host serve`."
        );
    }
}

/// Opens every forward in `bridge.forwards` on this bridge. A port that cannot be bound fails the
/// whole start, so a half-working setup is never mistaken for a working one.
async fn start_forwards(bridge: &Bridge, config: Option<&HqConfig>) -> Result<()> {
    let Some(config) = config else {
        return Ok(());
    };
    let forwards = hq_bridge::start_forwards(bridge, &config.bridge).await?;
    for f in &forwards.status {
        if f.running_elsewhere {
            bail!(
                "bridge.forwards: could not listen on {}: already in use",
                f.listen
            );
        }
        eprintln!("Forwarding {} to {} on {}.", f.listen, f.service, f.peer);
    }
    Ok(())
}

/// Undoes what setup made outside the bridge for `peer`, while its setup row still says what:
/// Claude's entries for a hub, the gate key for a machine. Returns what Claude's part did.
fn cleanup_outside_bridge(db: &Database, peer: &str) -> Result<Option<hq_bridge::claude::Report>> {
    hq_bridge::setup::remove_machine_gate_key(db, &gate_key_dir(), peer);
    super::claude::remove_for_revoke(db, peer)
}

/// For a revoke the peer told us of. Standard output may be the phone app's channel, so the
/// outcome goes to the log only.
fn cleanup_learned_revoke(db: &Database, peer: &str) {
    match cleanup_outside_bridge(db, peer) {
        Ok(Some(report)) => report.lines().iter().for_each(|l| tracing::info!("{l}")),
        Ok(None) => {}
        Err(e) => tracing::warn!("could not remove HQ from Claude: {e:#}"),
    }
}

/// Starts this machine's bridge. With `setup`, it takes part in setup after pairing in that role.
async fn start(net: &NetArgs, db: Database, serve: bool, setup: Option<Role>) -> Result<Bridge> {
    let bind: Vec<SocketAddr> = if net.bind.is_empty() {
        vec![DEFAULT_BIND.parse()?]
    } else {
        net.bind.clone()
    };
    let relay = edge_relay_mode(&resolve_relay(net.relay_or(DEFAULT_RELAY), &db)?, &db)?;
    let mut door = if serve { edge_door(net)? } else { None };
    let config = HqConfig::load().ok();
    let edge_apps = if serve {
        super::bridge_edge_apps::plan(config.as_ref(), &mut door)
    } else {
        None
    };
    let mut services = if serve {
        bridge_services(config.as_ref(), setup)?
    } else {
        None
    };
    let hook = Arc::new(super::bridge_control::HandoverHook::default());
    let replica = if serve && setup == Some(Role::Hub) {
        super::bridge_standby::offer(config.as_ref(), &mut services)?
    } else {
        None
    };
    let lease = if serve && setup == Some(Role::Hub) {
        offer_lease(config.as_ref(), &mut services, db.clone()).await?
    } else {
        None
    };
    let hotspot = if serve && setup == Some(Role::Hub) {
        offer_hotspot(config.as_ref(), &mut services).await?
    } else {
        None
    };
    let (follow, state, handover, facts, apps) = if serve && setup == Some(Role::Hub) {
        (
            offer_follow(config.as_ref(), &mut services).await?,
            offer_state(config.as_ref(), &mut services).await?,
            offer_handover(config.as_ref(), &mut services, hook.clone()).await?,
            offer_facts(config.as_ref(), &mut services, db.clone()).await?,
            offer_apps(config.as_ref(), &mut services).await?,
        )
    } else {
        (None, None, None, None, None)
    };
    let setup = setup.map(|role| setup_config(config.as_ref(), role));
    let bridge = Bridge::start_with_setup(
        BridgeConfig {
            key: key_path(net)?,
            bind,
            relay,
            name: device_name(net),
            with_addrs: !net.no_addrs,
            advertise: Vec::new(),
        },
        db.clone(),
        serve.then(echo_handler),
        door,
        services,
        setup,
    )
    .await?;
    bridge.set_on_revoked(Arc::new(move |peer: &str| {
        cleanup_learned_revoke(&db, peer)
    }));
    if let Some(listener) = follow {
        bridge.hold(listener);
    }
    if let Some(listener) = replica {
        bridge.hold(listener);
    }
    if let Some(listener) = state {
        bridge.hold(listener);
    }
    if let Some(listener) = handover {
        bridge.hold(listener);
    }
    if let Some(listener) = facts {
        bridge.hold(listener);
    }
    if let Some(listener) = apps {
        bridge.hold(listener);
    }
    if let Some(listener) = hotspot {
        bridge.hold(listener);
    }
    if let Some(listener) = lease {
        bridge.hold(listener);
    }
    if let Some(planned) = edge_apps {
        planned.start(&bridge)?;
    }
    bridge.share(hook);
    Ok(bridge)
}

/// Offers the web sign-in to the phones in `bridge.followers`, as the service `hub-follow`. Nothing
/// is offered while the list is empty or the hub has no web token to give. The token is read from
/// the config at every ask, so a turned-over token reaches a follower on its next one.
async fn offer_follow(
    config: Option<&HqConfig>,
    services: &mut Option<hq_bridge::Services>,
) -> Result<Option<hq_bridge::follow::FollowListener>> {
    let Some(config) = config else {
        return Ok(None);
    };
    let ids = config.bridge.followers().map_err(|e| anyhow!(e))?;
    if ids.is_empty() {
        return Ok(None);
    }
    if config
        .web_auth_token
        .as_deref()
        .is_none_or(|t| t.trim().is_empty())
    {
        eprintln!(
            "note: bridge.followers is set, but this HQ has no web token to give, so nothing is offered"
        );
        return Ok(None);
    }
    let peers = ids
        .iter()
        .map(|id| id.parse::<EndpointId>())
        .collect::<Result<std::collections::BTreeSet<_>, _>>()
        .map_err(|_| anyhow!("bridge.followers: not a machine id"))?;
    let source: hq_bridge::follow::TokenSource =
        Arc::new(|| HqConfig::load().ok().and_then(|c| c.web_auth_token));
    let listener = hq_bridge::follow::FollowListener::serve(source);
    let services =
        services.get_or_insert_with(|| hq_bridge::Services::new(std::collections::BTreeMap::new()));
    listener.offer(services, peers);
    Ok(Some(listener))
}

/// The file the app writes this phone's battery and charger readings to, beside `config.yaml`.
pub(crate) fn device_power_file() -> std::path::PathBuf {
    HqConfig::config_file_path().with_file_name("device-power.json")
}

/// This phone's own state from that file, read at every ask. A missing file is all unknown.
pub(crate) fn own_state() -> hq_bridge::state::State {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    match std::fs::read(device_power_file()) {
        Ok(body) => hq_bridge::state::State::from_report(&body, now),
        Err(_) => hq_bridge::state::State::unknown(),
    }
}

/// Offers this phone's battery, charger and goodbye to the phones in `bridge.followers`, as the
/// service `hub-state`, so the other phone can decide whether a move of HQ is safe. Nothing is
/// offered while the list is empty.
async fn offer_state(
    config: Option<&HqConfig>,
    services: &mut Option<hq_bridge::Services>,
) -> Result<Option<hq_bridge::state::StateListener>> {
    let Some(config) = config else {
        return Ok(None);
    };
    let ids = config.bridge.followers().map_err(|e| anyhow!(e))?;
    if ids.is_empty() {
        return Ok(None);
    }
    let peers = ids
        .iter()
        .map(|id| id.parse::<EndpointId>())
        .collect::<Result<std::collections::BTreeSet<_>, _>>()
        .map_err(|_| anyhow!("bridge.followers: not a machine id"))?;
    let listener = hq_bridge::state::StateListener::serve(Arc::new(own_state));
    let services =
        services.get_or_insert_with(|| hq_bridge::Services::new(std::collections::BTreeMap::new()));
    listener.offer(services, peers);
    Ok(Some(listener))
}

/// This device's own facts as the report another device is told: the phone's own row after a fresh
/// join of what its app said, or the built-in host's row on a computer. Empty when nothing is known.
pub(crate) fn own_facts_report(db: &Database) -> Vec<u8> {
    let now = chrono::Utc::now().timestamp();
    let phone = hq_tools::machines::on_phone_hub();
    if phone {
        hq_tools::machines::own_device::look(db, now);
    }
    hq_db::machines::get(db, hq_tools::device_state::this_device(phone))
        .ok()
        .flatten()
        .and_then(|m| m.facts)
        .map(String::into_bytes)
        .unwrap_or_default()
}

/// Offers this device's facts (battery, storage, memory, heat, network) to the devices in
/// `bridge.facts_peers`, as the service `device-facts`. Nothing is offered while the list is empty.
async fn offer_facts(
    config: Option<&HqConfig>,
    services: &mut Option<hq_bridge::Services>,
    db: Database,
) -> Result<Option<hq_bridge::facts::FactsListener>> {
    let Some(config) = config else {
        return Ok(None);
    };
    let ids = config.bridge.facts_peers().map_err(|e| anyhow!(e))?;
    if ids.is_empty() {
        return Ok(None);
    }
    let peers = ids
        .iter()
        .map(|id| id.parse::<EndpointId>())
        .collect::<Result<std::collections::BTreeSet<_>, _>>()
        .map_err(|_| anyhow!("bridge.facts_peers: not a machine id"))?;
    let listener = hq_bridge::facts::FactsListener::serve(Arc::new(move || own_facts_report(&db)));
    let services =
        services.get_or_insert_with(|| hq_bridge::Services::new(std::collections::BTreeMap::new()));
    listener.offer(services, peers);
    Ok(Some(listener))
}

/// Offers this phone's app list (recent or installed apps, by name) to the devices in
/// `bridge.apps_peers`, as the service `device-apps`. A list of its own, apart from the facts one.
/// The phone's own app answers, after dropping banks, wallets and password managers. Nothing is
/// offered while the list is empty.
async fn offer_apps(
    config: Option<&HqConfig>,
    services: &mut Option<hq_bridge::Services>,
) -> Result<Option<hq_bridge::apps::AppsListener>> {
    let Some(config) = config else {
        return Ok(None);
    };
    let ids = config.bridge.apps_peers().map_err(|e| anyhow!(e))?;
    if ids.is_empty() {
        return Ok(None);
    }
    let peers = ids
        .iter()
        .map(|id| id.parse::<EndpointId>())
        .collect::<Result<std::collections::BTreeSet<_>, _>>()
        .map_err(|_| anyhow!("bridge.apps_peers: not a machine id"))?;
    let listener = hq_bridge::apps::AppsListener::serve(Arc::new(|kind: &str| {
        hq_tools::device_apps::ask_app_raw(kind)
    }));
    let services =
        services.get_or_insert_with(|| hq_bridge::Services::new(std::collections::BTreeMap::new()));
    listener.offer(services, peers);
    Ok(Some(listener))
}

/// Lets the devices in `bridge.hotspot_peers` switch this phone's hotspot, as the service
/// `hotspot`. The phone's own app does the switching. Nothing is offered while the list is empty.
async fn offer_hotspot(
    config: Option<&HqConfig>,
    services: &mut Option<hq_bridge::Services>,
) -> Result<Option<hq_bridge::hotspot::HotspotListener>> {
    let Some(config) = config else {
        return Ok(None);
    };
    let ids = config.bridge.hotspot_peers().map_err(|e| anyhow!(e))?;
    if ids.is_empty() {
        return Ok(None);
    }
    let peers = ids
        .iter()
        .map(|id| id.parse::<EndpointId>())
        .collect::<Result<std::collections::BTreeSet<_>, _>>()
        .map_err(|_| anyhow!("bridge.hotspot_peers: not a machine id"))?;
    let listener = hq_bridge::hotspot::HotspotListener::serve(Arc::new(|verb: &str| {
        hq_tools::phone_hotspot::ask_app_raw(verb)
    }));
    let services =
        services.get_or_insert_with(|| hq_bridge::Services::new(std::collections::BTreeMap::new()));
    listener.offer(services, peers);
    Ok(Some(listener))
}

/// Offers this phone's voter (which term it last heard of, and who holds it) to the phones in
/// `bridge.followers`, as the service `hub-lease`, so a phone that held HQ can learn it moved.
/// Nothing is offered while the list is empty.
async fn offer_lease(
    config: Option<&HqConfig>,
    services: &mut Option<hq_bridge::Services>,
    db: Database,
) -> Result<Option<hq_bridge::lease::LeaseListener>> {
    let Some(config) = config else {
        return Ok(None);
    };
    let ids = config.bridge.followers().map_err(|e| anyhow!(e))?;
    if ids.is_empty() {
        return Ok(None);
    }
    let peers = ids
        .iter()
        .map(|id| id.parse::<EndpointId>())
        .collect::<Result<std::collections::BTreeSet<_>, _>>()
        .map_err(|_| anyhow!("bridge.followers: not a machine id"))?;
    let listener = hq_bridge::lease::LeaseListener::serve(hq_bridge::lease::open_voter(&db)?);
    let services =
        services.get_or_insert_with(|| hq_bridge::Services::new(std::collections::BTreeMap::new()));
    listener.offer(services, peers);
    Ok(Some(listener))
}

/// Offers a planned move of HQ to the phones in `bridge.followers`, as the service `hub-handover`.
/// Nothing is offered while the list is empty.
async fn offer_handover(
    config: Option<&HqConfig>,
    services: &mut Option<hq_bridge::Services>,
    hook: Arc<super::bridge_control::HandoverHook>,
) -> Result<Option<hq_bridge::handover::HandoverListener>> {
    let Some(config) = config else {
        return Ok(None);
    };
    let ids = config.bridge.followers().map_err(|e| anyhow!(e))?;
    if ids.is_empty() {
        return Ok(None);
    }
    let peers = ids
        .iter()
        .map(|id| id.parse::<EndpointId>())
        .collect::<Result<std::collections::BTreeSet<_>, _>>()
        .map_err(|_| anyhow!("bridge.followers: not a machine id"))?;
    let listener = hq_bridge::handover::HandoverListener::serve(
        super::bridge_control::handover_responder(hook),
    );
    let services =
        services.get_or_insert_with(|| hq_bridge::Services::new(std::collections::BTreeMap::new()));
    listener.offer(services, peers);
    Ok(Some(listener))
}

pub async fn run(config: &HqConfig, action: BridgeAction) -> Result<()> {
    // Writing the copy out needs no database: this device's own is about to be replaced.
    if let BridgeAction::Standby { export: Some(into) } = &action {
        return super::bridge_standby::export(into);
    }
    let db = Database::open(&config.db_path())?;
    match action {
        BridgeAction::Pair {
            net,
            ttl,
            setup,
            no_setup,
        } => {
            let ttl = Duration::from_secs(ttl);
            if !wants_setup(&net, setup, no_setup) {
                return pair(&net, db, ttl).await.map(|_| ());
            }
            let net = setup_net(&net)?;
            if pair(&net, db, ttl).await? {
                super::bridge_setup::finish(net.relay_or(super::bridge_setup::SETUP_RELAY));
            }
            Ok(())
        }
        BridgeAction::Join {
            link,
            net,
            setup,
            no_setup,
        } => {
            let link = read_link(link)?;
            if !wants_setup(&net, setup, no_setup) {
                return join(&net, db, &link).await;
            }
            let net = setup_net(&net)?;
            join(&net, db, &link).await?;
            super::bridge_setup::finish(net.relay_or(super::bridge_setup::SETUP_RELAY));
            Ok(())
        }
        BridgeAction::Register {
            link,
            replace,
            also,
            net,
        } => register(&net, db, &read_link(link)?, replace, also).await,
        BridgeAction::Edge { json } => show_edge(&db, json),
        BridgeAction::ForgetEdge { id } => forget_edge(&db, id.as_deref()),
        BridgeAction::Serve { net } => serve(&net, db).await,
        BridgeAction::Run { net } => run_control(&net, db).await,
        BridgeAction::Ping { peer, count, net } => ping(&net, db, &peer, count).await,
        BridgeAction::TakeOver {
            from,
            hub,
            keep_copy,
            net,
        } => {
            let me = hq_bridge::key::load_or_create_key(&key_path(&net)?)?
                .public()
                .to_string();
            let own = HqConfig {
                vault_path: from,
                ..config.clone()
            }
            .db_path();
            let done = super::bridge_control::take_over(
                &db,
                &own,
                &me,
                super::bridge_control::OldHub {
                    id: hub.as_deref(),
                    keeps_copy: keep_copy,
                },
                &HqConfig::config_file_path(),
            )?;
            println!("{}", serde_json::to_string(&done)?);
            Ok(())
        }
        BridgeAction::Doctor => {
            if !super::bridge_doctor::run(&db, config).await? {
                std::process::exit(1);
            }
            Ok(())
        }
        BridgeAction::Peers { all, json } => list(&db, all, json),
        BridgeAction::Standby { .. } => super::bridge_standby::status(&db),
        BridgeAction::Revoke { id } => revoke(&db, &id),
    }
}

/// The person types the digits shown on the other device, so a habitual "y" cannot pair it.
pub(crate) async fn typed_digits_match(expected: &str) -> bool {
    use std::io::Write;
    print!(
        "Type the {} digits shown on the other device (empty to decline): ",
        expected.len()
    );
    let _ = std::io::stdout().flush();
    let expected = expected.to_string();
    tokio::task::spawn_blocking(move || {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).ok();
        line.trim() == expected
    })
    .await
    .unwrap_or(false)
}

/// Whether pairing also sets this computer up as a helper host. A computer that pairs without
/// that is paired but inert (no gate, no login service, and the hub is told it offers no gate),
/// which is never what the person meant, so setup is the default for a machine; `--as hub` and
/// `--no-setup` pair only.
fn wants_setup(net: &NetArgs, setup: bool, no_setup: bool) -> bool {
    setup || (!no_setup && net.role != Some(RoleArg::Hub))
}

/// `--setup`: a machine only. Prepares this computer, and names the relay and the computer so the
/// service written after pairing uses the same ones.
fn setup_net(net: &NetArgs) -> Result<NetArgs> {
    if net.role == Some(RoleArg::Hub) {
        bail!("--setup sets up a computer that runs helpers; it cannot be used with --as hub");
    }
    super::bridge_setup::prepare()?;
    let mut net = net.clone();
    net.relay
        .get_or_insert_with(|| super::bridge_setup::SETUP_RELAY.to_string());
    if net.name.is_none() {
        net.name = super::bridge_setup::computer_name();
    }
    Ok(net)
}

/// Shows a ticket and pairs one device. True when a device was paired.
async fn pair(net: &NetArgs, db: Database, ttl: Duration) -> Result<bool> {
    let role = net.role_or(Role::Machine);
    let bridge = start(net, db, false, Some(role)).await?;
    let mut open = bridge
        .open_ticket(Tuning {
            ttl,
            ..Tuning::default()
        })
        .await?;
    let link = open.ticket.link();
    println!("This machine: {}", bridge.id());
    println!(
        "\nScan this on the other machine, or give it the text below ({} s, one use):\n",
        ttl.as_secs()
    );
    if let Some(art) = qr::render(&link) {
        println!("{art}");
    }
    println!("{link}\n");
    // The channel closes when the ticket is spent, expired or burned and nothing is running.
    let request = tokio::select! {
        request = open.requests.recv() => request,
        _ = tokio::signal::ctrl_c() => None,
    };
    let Some(request) = request else {
        println!("No device paired: the ticket ended.");
        bridge.shutdown().await;
        return Ok(false);
    };
    println!(
        "\"{}\" ({}) wants to pair.",
        printable(&request.name, SHOWN_CHARS),
        request.joiner
    );
    let accept = typed_digits_match(&request.sas).await;
    match request.decide.send(accept) {
        Ok(()) if accept => println!("Paired {}.", request.joiner),
        Ok(()) => println!("Declined {}.", request.joiner),
        Err(_) => println!("Too late: the other device gave up waiting. Nothing was paired."),
    }
    // The first ctrl-c handler stays installed for the life of the process, so this wait has to
    // listen for it too or the person could not stop it.
    tokio::select! {
        _ = open.closed() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    let joiner = request.joiner.to_string();
    let paired = accept && peers::is_paired(bridge.db(), &joiner).unwrap_or(false);
    if paired {
        after_pairing(&bridge, &joiner, role).await;
    }
    bridge.shutdown().await;
    Ok(paired)
}

/// Setup right after a pairing: a machine runs it, a hub waits for the machine to. A failure
/// leaves the pairing as it is; the next `hq bridge serve` tries again.
async fn after_pairing(bridge: &Bridge, peer: &str, role: Role) {
    if role == Role::Hub {
        return match bridge.wait_setup(peer, SETUP_WAIT).await {
            Some(s) => println!(
                "Set up \"{}\": it is a host here, and its agents can reach this HQ.",
                printable(&s.peer_name, SHOWN_CHARS)
            ),
            None => println!(
                "The machine has not set itself up yet; it does when it next runs `hq bridge serve`."
            ),
        };
    }
    match bridge.set_up(peer).await {
        Ok(outcome) => {
            let config = HqConfig::load().ok();
            report_setup(&outcome, config.as_ref().map(|c| &c.bridge));
            if !outcome.key_missing()
                && let Some(config) = config
            {
                super::claude::offer(&config, &outcome.setup.peer_name).await;
            }
        }
        Err(e) => println!(
            "Paired, but not set up yet: {e:#}. `hq bridge serve` tries again when the other device is serving."
        ),
    }
}

fn report_setup(
    outcome: &hq_bridge::SetupOutcome,
    bridge: Option<&hq_core::config::BridgeServicesConfig>,
) {
    let s = &outcome.setup;
    let name = printable(&s.peer_name, SHOWN_CHARS);
    let default_bridge = hq_core::config::BridgeServicesConfig::default();
    let bridge = bridge.unwrap_or(&default_bridge);
    match hq_bridge::setup::effective_forward(s, bridge).port() {
        Some(port) => println!(
            "Set up with \"{name}\": its web app and /mcp are at http://127.0.0.1:{port}/ while `hq bridge serve` runs here."
        ),
        None => println!(
            "Set up with \"{name}\": no TCP forward is opened for it because `bridge.forwards` suppresses port {}.",
            s.local_port
        ),
    }
    if !s.peer_offers {
        println!(
            "note: \"{name}\" does not offer its web app yet (bridge.web_listen is unset there)."
        );
    }
    if outcome.key_missing() {
        println!(
            "note: \"{name}\" kept the key it made for this machine earlier and this machine has no copy. Pair again to get a new one."
        );
    }
}

pub(crate) fn read_link(arg: Option<String>) -> Result<String> {
    use std::io::{BufRead, Read};
    match arg.as_deref() {
        Some(link) if link != "-" => Ok(link.to_string()),
        _ => {
            // One line: a person pastes the link and presses Enter, without an end of input.
            eprintln!("Paste the pairing link, then press Enter:");
            let mut text = String::new();
            std::io::stdin()
                .lock()
                .take(LINK_READ_MAX)
                .read_line(&mut text)?;
            Ok(text)
        }
    }
}

async fn join(net: &NetArgs, db: Database, link: &str) -> Result<()> {
    let ticket = Ticket::parse(link)?;
    let role = net.role_or(Role::Machine);
    let bridge = start(net, db, false, Some(role)).await?;
    let result = bridge
        .join(&ticket, &Tuning::default(), |sas| {
            println!(
                "Digits: {sas}   (type them on the other machine; it pairs only if they match)"
            );
        })
        .await;
    let outcome = match result {
        Ok(JoinResult::Paired(joined)) => {
            println!(
                "Paired with \"{}\" ({}).",
                printable(&joined.card.name, SHOWN_CHARS),
                joined.card.id
            );
            after_pairing(&bridge, &joined.card.id, role).await;
            Ok(())
        }
        Ok(JoinResult::Refused(why)) => Err(anyhow!(
            "refused: {why}. Ask the other side for a new pairing and try again"
        )),
        Ok(JoinResult::Declined { .. }) => Err(anyhow!(
            "the other machine did not accept; ask them to try the pairing again"
        )),
        Err(e) => Err(e),
    };
    // Close the endpoint on every path, so a failure does not end in a second, noisy error.
    bridge.shutdown().await;
    outcome
}

/// Registers with an edge and says what that gives this device, and what it does not yet.
pub(super) async fn register(
    net: &NetArgs,
    db: Database,
    link: &str,
    replace: bool,
    also: bool,
) -> Result<()> {
    let ticket = Ticket::parse(link)?;
    if let Some(current) = peers::edge_get(&db)?
        && !replace
        && !also
    {
        bail!(
            "this device is already registered with {} ({}). To be reached through another edge as well, run this again with --also; to move to another one, --replace; `hq bridge forget-edge` removes it",
            printable(&current.domain, SHOWN_CHARS),
            current.id
        );
    }
    let bridge = start(net, db.clone(), false, None).await?;
    let show = |sas: &str| {
        println!(
            "Digits: {sas}   (type them on the edge machine; it registers this device only if they match)"
        );
    };
    let tuning = Tuning::default();
    let result = if also {
        bridge.register_also(&ticket, &tuning, show).await
    } else {
        bridge.register(&ticket, &tuning, show).await
    };
    bridge.shutdown().await;
    match result? {
        JoinResult::Paired(joined) => {
            let edge = peers::edges(&db)?
                .into_iter()
                .find(|e| e.id == joined.card.id)
                .ok_or_else(|| anyhow!("the edge was accepted but is not recorded"))?;
            println!(
                "Registered with the edge \"{}\" ({}).",
                printable(&joined.card.name, SHOWN_CHARS),
                edge.id
            );
            println!("This device is reached at https://{}.", edge.hostname);
            println!(
                "To let Claude connect, enable the connector's TLS door for that name: see docs/CLAUDE_CONNECTOR.md. Run `hq bridge serve --relay auto` to stay reachable."
            );
            if also {
                println!("Restart the bridge so that it uses this edge's relay too.");
            }
        }
        JoinResult::Refused(why) => {
            bail!("refused: {why}. Ask the other side for a new pairing and try again")
        }
        JoinResult::Declined { .. } => {
            bail!("the edge did not accept; check the pairing with its owner and try again")
        }
    }
    Ok(())
}

fn show_edge(db: &Database, json: bool) -> Result<()> {
    let edges = peers::edges(db)?;
    if json {
        let out = |e: &peers::EdgeRecord| {
            serde_json::json!({
                "id": e.id, "domain": e.domain, "hostname": e.hostname,
                "relay": e.relay, "registered_at": e.registered_at,
            })
        };
        // The first edge as before, and any further ones under `also`.
        let value = edges.split_first().map(|(first, rest)| {
            let mut value = out(first);
            value["also"] = rest.iter().map(out).collect();
            value
        });
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    if edges.is_empty() {
        println!("Not registered with an edge.");
    }
    for e in edges {
        println!(
            "Registered with {} ({}); reached at https://{}",
            printable(&e.domain, SHOWN_CHARS),
            e.id,
            e.hostname
        );
    }
    Ok(())
}

fn forget_edge(db: &Database, id: Option<&str>) -> Result<()> {
    let forgot = match id {
        Some(id) => peers::edge_remove(db, id)?,
        None => peers::edge_clear(db)?,
    };
    if forgot {
        println!("Forgot the edge. A machine serving it stops at its next stream.");
    } else if id.is_some() {
        println!("No edge with that id is registered.");
    } else {
        println!("Not registered with an edge.");
    }
    Ok(())
}

async fn serve(net: &NetArgs, db: Database) -> Result<()> {
    hq_core::open_files::raise();
    let role = net.role_or(Role::Machine);
    let bridge = start(net, db, true, Some(role)).await?;
    start_set_up(&bridge, role).await?;
    keep_holder_record();
    println!("Serving paired peers as {}; ctrl-c to stop.", bridge.id());
    let standby_of = HqConfig::load()
        .ok()
        .map(|c| c.bridge.standby_of().map_err(|e| anyhow!(e)))
        .transpose()?
        .flatten();
    match standby_of {
        Some(peer) => tokio::select! {
            stopped = tokio::signal::ctrl_c() => stopped?,
            () = super::bridge_standby::keep(&bridge, peer) => {}
        },
        None => tokio::signal::ctrl_c().await?,
    }
    hq_bridge::holder::remove_own(&HqConfig::hq_dir());
    bridge.shutdown().await;
    Ok(())
}

/// Names the loopback ports this process now holds for `bridge.forwards`, so HQ Hub can tell
/// HQ's own bridge from another program on them. `start_forwards` has already failed the start
/// if any of them was taken.
fn keep_holder_record() {
    let listens = HqConfig::load()
        .ok()
        .and_then(|c| c.bridge.forwards().ok())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|f| match f.listen {
            hq_core::config::DoorTarget::Tcp(addr) => Some(addr),
            _ => None,
        })
        .collect();
    if let Err(e) = hq_bridge::holder::write(&HqConfig::hq_dir(), listens) {
        eprintln!("Could not note the forwards for HQ Hub: {e:#}");
    }
}

/// The forwards, configured and set up, and on a machine setup with every paired peer that has
/// none yet (a peer that is not a hub, or not serving, is tried again at the next start).
async fn start_set_up(bridge: &Bridge, role: Role) -> Result<()> {
    let config = HqConfig::load().ok();
    start_forwards(bridge, config.as_ref()).await?;
    bridge.keep_setup()?;
    // HQ reads the models machines lend from here (`HqConfig::backends_in_force`).
    if role == Role::Hub {
        bridge.keep_shared_models(HqConfig::hq_dir().join(BRIDGE_SUBDIR))?;
    }
    // A machine always keeps its hubs told, "nothing" included, so dropping
    // `bridge.share_model` from the config takes the model off them too.
    if role == Role::Machine
        || config
            .as_ref()
            .is_some_and(|c| c.bridge.share_model.is_some())
    {
        lend_model(bridge, config.as_ref());
    }
    gate_hint(config.as_ref(), role);
    if role != Role::Machine {
        return Ok(());
    }
    for (peer, result) in bridge.set_up_all().await? {
        match result {
            Ok(outcome) => report_setup(&outcome, config.as_ref().map(|c| &c.bridge)),
            Err(e) => tracing::info!(%peer, "bridge setup not done: {e:#}"),
        }
    }
    Ok(())
}

/// Tells this machine's hubs about `bridge.share_model`: the model named there, or the first
/// one the model server lists, with what the server says about it. The server is asked again
/// every [`MODEL_SERVER_RECHECK`], so a server that was down at start, or a model pulled later,
/// is picked up; while it cannot answer, hubs are told nothing is lent.
fn lend_model(bridge: &Bridge, config: Option<&HqConfig>) {
    let share = config.and_then(|c| c.bridge.share_model.clone());
    let also = config
        .map(|c| c.bridge.configured_hubs())
        .unwrap_or_default();
    let lent: Arc<std::sync::Mutex<Option<hq_bridge::share::Offered>>> = Arc::default();
    if let Some(share) = share {
        let fill = lent.clone();
        tokio::spawn(async move {
            let mut said: Option<String> = None;
            loop {
                let offer = share_offer(&share).await;
                let now = match &offer {
                    Ok(o) => format!("Lending {} to this machine's hubs.", o.model),
                    Err(e) => format!("bridge.share_model: {e:#}; hubs are told nothing is lent"),
                };
                if said.as_deref() != Some(now.as_str()) {
                    tracing::info!("{now}");
                    said = Some(now);
                }
                *fill.lock().unwrap() = offer.ok();
                tokio::time::sleep(MODEL_SERVER_RECHECK).await;
            }
        });
    }
    bridge.announce_shared_model(Arc::new(move || lent.lock().unwrap().clone()), also);
}

/// What `share` lends, as the model server says now.
async fn share_offer(share: &hq_core::config::ShareModel) -> Result<hq_bridge::share::Offered> {
    #[derive(serde::Deserialize)]
    struct Named {
        name: String,
    }
    #[derive(serde::Deserialize)]
    struct Models {
        #[serde(default)]
        models: Vec<Named>,
    }
    #[derive(serde::Deserialize)]
    struct Show {
        #[serde(default)]
        capabilities: Vec<String>,
    }
    let base = format!("http://{}", share.to);
    let client = reqwest::Client::builder()
        .timeout(MODEL_SERVER_TIMEOUT)
        .no_proxy()
        .build()?;
    let model = match &share.model {
        Some(model) => model.clone(),
        None => {
            let tags: Models = client
                .get(format!("{base}/api/tags"))
                .send()
                .await?
                .json()
                .await?;
            // The copies HQ made of the others are not a model of their own.
            tags.models
                .into_iter()
                .map(|m| m.name)
                .find(|name| !name.starts_with(hq_core::model_server::ALIAS_PREFIX))
                .ok_or_else(|| anyhow!("the model server at {} has no models", share.to))?
        }
    };
    if !hq_bridge::share::valid_model(&model) {
        bail!("{model:?} is not a model name");
    }
    let show: Option<Show> = match client
        .post(format!("{base}/api/show"))
        .json(&serde_json::json!({ "model": model }))
        .send()
        .await
    {
        Ok(resp) => resp.json().await.ok(),
        Err(_) => None,
    };
    // Lend HQ's copy of the model with the context HQ needs: the hub reaches the server through
    // Ollama's `/v1` route, which cannot ask for a context, so a model lent as it is would be
    // cut short at the server's default without anyone being told.
    let lend = hq_core::model_server::lendable(&client, &base, &model).await;
    Ok(hq_bridge::share::Offered {
        tools: show.map(|s| s.capabilities.iter().any(|c| c == "tools")),
        context: lend.context,
        model: lend.name,
    })
}

async fn run_control(net: &NetArgs, db: Database) -> Result<()> {
    let relay = resolve_relay(net.relay_or(DEFAULT_RELAY), &db)?;
    // The phone app's helper: a hub unless told otherwise.
    let role = net.role_or(Role::Hub);
    let bridge = start(net, db, true, Some(role)).await?;
    start_set_up(&bridge, role).await?;
    let input = tokio::io::BufReader::new(tokio::io::stdin());
    super::bridge_control::serve(bridge, relay, device_name(net), input, tokio::io::stdout()).await
}

async fn ping(net: &NetArgs, db: Database, peer: &str, count: usize) -> Result<()> {
    let bridge = start(net, db, false, None).await?;
    let result = ping_peer(&bridge, peer, count).await;
    bridge.shutdown().await;
    result
}

async fn ping_peer(bridge: &Bridge, peer: &str, count: usize) -> Result<()> {
    let started = Instant::now();
    // A peer that revoked us is heard by the bridge, which revokes it here as well.
    let conn = bridge.connect(peer).await?;
    println!("Connected in {:?}.", started.elapsed());
    let mut times = Vec::new();
    for _ in 0..count.max(1) {
        let t = Instant::now();
        echo(&conn, b"ping").await?;
        times.push(t.elapsed());
    }
    times.sort();
    println!(
        "{} round trips: fastest {:?}, median {:?}, slowest {:?}",
        times.len(),
        times[0],
        times[times.len() / 2],
        times[times.len() - 1]
    );
    Ok(())
}

fn list(db: &Database, all: bool, json: bool) -> Result<()> {
    let rows = peers::list(db, all)?;
    if json {
        let out: Vec<_> = rows
            .iter()
            .map(|p| {
                serde_json::json!({
                    "id": p.id, "name": p.label, "paired_at": p.paired_at,
                    "last_seen_at": p.last_seen_at, "revoked_at": p.revoked_at,
                    "quantum_safe": p.quantum_safe,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    if rows.is_empty() {
        println!("No paired machines.");
    }
    for p in rows {
        let state = match (p.is_active(), p.quantum_safe) {
            (false, _) => "  (revoked)",
            (true, Some(true)) => "  quantum-safe link",
            (true, Some(false)) => "  older link: update HQ on it",
            (true, None) => "",
        };
        println!("{}  {}{state}", p.id, printable(&p.label, SHOWN_CHARS));
    }
    Ok(())
}

fn revoke(db: &Database, id: &str) -> Result<()> {
    let id: EndpointId = id
        .parse()
        .map_err(|_| anyhow!("{id} is not a machine id (see `hq bridge peers`)"))?;
    let id = id.to_string();
    // Before the revoke deletes the setup that names the hub or machine.
    match cleanup_outside_bridge(db, &id) {
        Ok(Some(report)) => {
            super::claude::print(&report);
        }
        Ok(None) => {}
        Err(e) => eprintln!("warning: could not remove HQ from Claude: {e:#}"),
    }
    if peers::revoke(db, &id)? {
        println!("Revoked {id}. A machine serving it stops at its next request.");
    } else {
        println!("{id} is not an active peer.");
    }
    // The revoke removed the setup row; the hub's gate line written for it goes too.
    let authorized = setup_config(HqConfig::load().ok().as_ref(), Role::Machine).authorized_keys;
    match hq_bridge::setup::prune_gate_lines(db, &authorized) {
        Ok(0) => {}
        Ok(_) => println!("Removed its key from {}.", authorized.display()),
        Err(e) => eprintln!(
            "warning: its key is still in {}: {e:#}. A running `hq bridge serve` removes it.",
            authorized.display()
        ),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::config::TALK_MODEL_SERVICE;
    use std::collections::BTreeMap;

    fn net(relay: &str, edge_door: Option<&str>) -> NetArgs {
        NetArgs {
            relay: Some(relay.into()),
            edge_door: edge_door.map(Into::into),
            bind: Vec::new(),
            key: None,
            name: None,
            no_addrs: false,
            role: None,
        }
    }

    #[test]
    fn the_edge_and_the_device_agree_on_the_protocol_name_and_the_label() {
        assert_eq!(hq_bridge::EDGE_ALPN, hq_edge::EDGE_ALPN);
        assert_eq!(hq_bridge::LABEL_BYTES, hq_edge::LABEL_BYTES);
        let dir = tempfile::tempdir().unwrap();
        let id = hq_bridge::key::load_or_create_key(&dir.path().join("k"))
            .unwrap()
            .public();
        assert_eq!(hq_bridge::device_label(&id), hq_edge::device_label(&id));
    }

    #[test]
    fn a_service_may_not_lead_to_the_main_web_port() {
        let mut config = HqConfig::default();
        assert!(bridge_services(Some(&config), None).unwrap().is_none());
        config.ws_port = 5678;
        config.bridge.services = BTreeMap::from([("web".to_string(), "127.0.0.1:5678".into())]);
        assert!(bridge_services(Some(&config), None).is_err());
        config.bridge.services = BTreeMap::from([("web".to_string(), "127.0.0.1:5690".into())]);
        assert!(bridge_services(Some(&config), None).unwrap().is_some());
        config.bridge.services = BTreeMap::from([("web".to_string(), "0.0.0.0:5690".into())]);
        assert!(bridge_services(Some(&config), None).is_err());
    }

    #[tokio::test]
    async fn followers_are_offered_the_sign_in_only_with_a_list_and_a_token() {
        let phone = iroh::SecretKey::generate().public().to_string();
        let mut config = HqConfig::default();
        let mut services = None;
        // No list: nothing offered, nothing opened.
        assert!(
            offer_follow(Some(&config), &mut services)
                .await
                .unwrap()
                .is_none()
        );
        assert!(services.is_none());
        // A list but no token to give: said, and nothing offered.
        config.bridge.followers = vec![phone.clone()];
        assert!(
            offer_follow(Some(&config), &mut services)
                .await
                .unwrap()
                .is_none()
        );
        assert!(services.is_none());
        // A list and a token: offered to exactly that phone.
        config.web_auth_token = Some("a-web-token".into());
        let listener = offer_follow(Some(&config), &mut services).await.unwrap();
        assert!(listener.is_some());
        let services = services.expect("services were made for the offer");
        let named = services.peers.get(hq_bridge::follow::SERVICE).unwrap();
        assert_eq!(named.len(), 1);
        assert!(named.iter().any(|id| id.to_string() == phone));
        // A bad id is an error, not a silent skip.
        config.bridge.followers = vec!["nope".into()];
        assert!(offer_follow(Some(&config), &mut None).await.is_err());
    }

    #[tokio::test]
    async fn followers_are_offered_the_phone_state_with_a_list_alone() {
        let phone = iroh::SecretKey::generate().public().to_string();
        let mut config = HqConfig::default();
        let mut services = None;
        assert!(
            offer_state(Some(&config), &mut services)
                .await
                .unwrap()
                .is_none()
        );
        assert!(services.is_none());
        // No web token is needed to say how the phone is.
        config.bridge.followers = vec![phone.clone()];
        let listener = offer_state(Some(&config), &mut services).await.unwrap();
        assert!(listener.is_some());
        let named = services
            .expect("services were made for the offer")
            .peers
            .get(hq_bridge::state::SERVICE)
            .cloned()
            .unwrap();
        assert!(named.iter().any(|id| id.to_string() == phone));
    }

    #[tokio::test]
    async fn apps_are_offered_only_to_the_devices_named_for_apps() {
        let phone = iroh::SecretKey::generate().public().to_string();
        let mut config = HqConfig::default();
        let mut services = None;
        // Seeing how the phone is, or showing its HQ, is not seeing its apps.
        config.bridge.followers = vec![phone.clone()];
        config.bridge.facts_peers = vec![phone.clone()];
        assert!(
            offer_apps(Some(&config), &mut services)
                .await
                .unwrap()
                .is_none()
        );
        assert!(services.is_none());
        config.bridge.apps_peers = vec![phone.clone()];
        let listener = offer_apps(Some(&config), &mut services).await.unwrap();
        assert!(listener.is_some());
        let named = services
            .expect("services were made for the offer")
            .peers
            .get(hq_bridge::apps::SERVICE)
            .cloned()
            .unwrap();
        assert!(named.iter().any(|id| id.to_string() == phone));
        config.bridge.apps_peers = vec!["nope".into()];
        assert!(offer_apps(Some(&config), &mut None).await.is_err());
    }

    #[tokio::test]
    async fn facts_are_offered_only_to_the_devices_named_for_them() {
        let phone = iroh::SecretKey::generate().public().to_string();
        let mut config = HqConfig::default();
        let mut services = None;
        let db = Database::open_memory().unwrap();
        // A follower is not a facts peer: the two lists are separate answers.
        config.bridge.followers = vec![phone.clone()];
        assert!(
            offer_facts(Some(&config), &mut services, db.clone())
                .await
                .unwrap()
                .is_none()
        );
        assert!(services.is_none());
        config.bridge.facts_peers = vec![phone.clone()];
        let listener = offer_facts(Some(&config), &mut services, db).await.unwrap();
        assert!(listener.is_some());
        let named = services
            .expect("services were made for the offer")
            .peers
            .get(hq_bridge::facts::SERVICE)
            .cloned()
            .unwrap();
        assert!(named.iter().any(|id| id.to_string() == phone));
    }

    #[tokio::test]
    async fn followers_are_offered_a_planned_move_with_a_list_alone() {
        let phone = iroh::SecretKey::generate().public().to_string();
        let mut config = HqConfig::default();
        let mut services = None;
        let hook = Arc::new(super::super::bridge_control::HandoverHook::default());
        assert!(
            offer_handover(Some(&config), &mut services, hook.clone())
                .await
                .unwrap()
                .is_none()
        );
        assert!(services.is_none());
        config.bridge.followers = vec![phone.clone()];
        let listener = offer_handover(Some(&config), &mut services, hook)
            .await
            .unwrap();
        assert!(listener.is_some());
        let named = services
            .expect("services were made for the offer")
            .peers
            .get(hq_bridge::handover::SERVICE)
            .cloned()
            .unwrap();
        assert!(named.iter().any(|id| id.to_string() == phone));
    }

    #[tokio::test]
    async fn followers_are_offered_the_hub_term_with_a_list_alone() {
        let phone = iroh::SecretKey::generate().public().to_string();
        let db = Database::open_memory().unwrap();
        let mut config = HqConfig::default();
        let mut services = None;
        assert!(
            offer_lease(Some(&config), &mut services, db.clone())
                .await
                .unwrap()
                .is_none()
        );
        config.bridge.followers = vec![phone.clone()];
        let listener = offer_lease(Some(&config), &mut services, db).await.unwrap();
        assert!(listener.is_some());
        let named = services
            .expect("services were made for the offer")
            .peers
            .get(hq_bridge::lease::SERVICE)
            .cloned()
            .unwrap();
        assert!(named.iter().any(|id| id.to_string() == phone));
    }

    #[test]
    fn the_edge_door_is_a_socket_path_or_a_loopback_port_or_off() {
        assert!(
            edge_door_with(&net("none", Some("off")), None)
                .unwrap()
                .is_none()
        );
        for ok in [
            "127.0.0.1:7001",
            "[::1]:7001",
            "/run/hq/door.sock",
            "unix:/run/hq/door.sock",
        ] {
            assert!(
                edge_door_with(&net("none", Some(ok)), None)
                    .unwrap()
                    .is_some(),
                "{ok}"
            );
        }
        for bad in [
            "0.0.0.0:5679",
            "192.168.1.9:5679",
            "[::]:5679",
            "127.0.0.1:0",
            "127.0.0.1",
            "localhost:5679",
            "relative.sock",
        ] {
            assert!(
                edge_door_with(&net("none", Some(bad)), None).is_err(),
                "{bad}"
            );
        }
        // Left alone it is the connector door's default: a private socket, the same one the web
        // server listens on.
        let default = edge_door_with(&net("none", None), None)
            .unwrap()
            .unwrap()
            .target;
        assert!(
            matches!(&default, hq_bridge::DoorTarget::Unix(p)
                if p.ends_with("connector_door/door.sock")),
            "{default:?}"
        );
    }

    #[test]
    fn relay_auto_follows_the_registered_edge_and_nothing_else_changes() {
        let db = Database::open_memory().unwrap();
        assert_eq!(resolve_relay("auto", &db).unwrap(), "none");
        peers::edge_set(&db, "ed01", "edge.example.com", "aa.edge.example.com", None).unwrap();
        assert_eq!(
            resolve_relay("auto", &db).unwrap(),
            "none",
            "an edge with no relay"
        );
        peers::edge_set(
            &db,
            "ed01",
            "edge.example.com",
            "aa.edge.example.com",
            Some("https://relay.edge.example.com/"),
        )
        .unwrap();
        assert_eq!(
            resolve_relay("auto", &db).unwrap(),
            "https://relay.edge.example.com/"
        );
        for as_given in ["none", "default", "https://other.example.org"] {
            assert_eq!(resolve_relay(as_given, &db).unwrap(), as_given);
        }
    }

    #[test]
    fn with_no_flag_a_machine_uses_the_relay_its_peers_were_paired_through() {
        let db = Database::open_memory().unwrap();
        let hub = "https://relay.hub.example.com/".to_string();
        let other = "https://relay.other.example.org/".to_string();
        assert_eq!(resolve_relay(DEFAULT_RELAY, &db).unwrap(), "none");
        // A peer that listed no relay, or a direct address only, changes nothing.
        peers::add_peer(&db, "aa01", "phone", &[], &["10.0.0.2:4000".into()]).unwrap();
        assert_eq!(resolve_relay(DEFAULT_RELAY, &db).unwrap(), "none");
        peers::add_peer(&db, "aa02", "pro", std::slice::from_ref(&other), &[]).unwrap();
        peers::add_peer(&db, "aa03", "hub", std::slice::from_ref(&hub), &[]).unwrap();
        peers::add_peer(&db, "aa04", "tab", std::slice::from_ref(&hub), &[]).unwrap();
        assert_eq!(resolve_relay(DEFAULT_RELAY, &db).unwrap(), hub);
        // A revoked peer's relay is not used.
        peers::revoke(&db, "aa03").unwrap();
        peers::revoke(&db, "aa04").unwrap();
        assert_eq!(resolve_relay(DEFAULT_RELAY, &db).unwrap(), other);
        // The registered edge wins, and an explicit choice is kept as given.
        peers::edge_set(
            &db,
            "ed01",
            "edge.example.com",
            "aa.edge.example.com",
            Some("https://relay.edge.example.com/"),
        )
        .unwrap();
        assert_eq!(
            resolve_relay(DEFAULT_RELAY, &db).unwrap(),
            "https://relay.edge.example.com/"
        );
        assert_eq!(resolve_relay("none", &db).unwrap(), "none");
    }

    #[test]
    fn naming_one_edges_relay_uses_every_edges_relay() {
        let db = Database::open_memory().unwrap();
        let relays = |text: &str| -> usize {
            match edge_relay_mode(text, &db).unwrap() {
                RelayMode::Custom(map) => map.len(),
                _ => 0,
            }
        };
        let (a, b) = (
            "https://relay.edge.example.com/",
            "https://relay.edge.example.net/",
        );
        peers::edge_set(
            &db,
            "ed01",
            "edge.example.com",
            "aa.edge.example.com",
            Some(a),
        )
        .unwrap();
        assert_eq!(relays(a), 1);
        peers::edge_add(
            &db,
            "ed02",
            "edge.example.net",
            "aa.edge.example.net",
            Some(b),
        )
        .unwrap();
        for named in [a, b, "https://relay.edge.example.net"] {
            assert_eq!(relays(named), 2, "{named}");
        }
        assert_eq!(resolve_relay("auto", &db).unwrap(), a);
        assert_eq!(relays("https://relay.other.example.org"), 1);
        assert_eq!(relays("none"), 0);
    }

    #[test]
    fn a_computer_that_pairs_is_set_up_unless_told_not_to() {
        let mut net = net("none", None);
        assert!(wants_setup(&net, false, false), "a machine is the default");
        assert!(wants_setup(&net, true, false));
        assert!(!wants_setup(&net, false, true), "--no-setup pairs only");
        net.role = Some(RoleArg::Hub);
        assert!(!wants_setup(&net, false, false), "a hub is never set up");
    }

    fn targets(config: &HqConfig, role: Role) -> BTreeMap<String, hq_bridge::DoorTarget> {
        bridge_services(Some(config), Some(role))
            .unwrap()
            .map(|s| s.targets)
            .unwrap_or_default()
    }

    #[test]
    fn a_bridge_setup_machine_offers_a_loopback_gate_that_admits_loopback_only() {
        let mut config = HqConfig::default();
        // The quick model for a talk is always listed, to this machine's hubs only. Nothing answers
        // there until the owner turns lending on in the desktop app.
        let talk_alone = |config: &HqConfig| {
            let services = bridge_services(Some(config), Some(Role::Machine));
            let services = services.unwrap().unwrap();
            assert!(services.hubs_only.contains_key(TALK_MODEL_SERVICE));
            services.targets.keys().eq([TALK_MODEL_SERVICE])
        };
        assert!(talk_alone(&config), "no gate");
        config.agent_host.gate_listen = Some("127.0.0.1:7747".into());
        assert!(talk_alone(&config), "loopback not admitted");
        config.agent_host.gate_allowed_sources = vec!["127.0.0.1".into()];
        let offered = targets(&config, Role::Machine);
        assert!(
            matches!(offered.get(SVC_GATE), Some(hq_bridge::DoorTarget::Tcp(a)) if a.port() == 7747),
            "{offered:?}"
        );
        assert!(setup_config(Some(&config), Role::Machine).gate);
        assert!(
            targets(&config, Role::Hub).is_empty(),
            "a hub offers no gate"
        );
        // A gate on the tunnel stays where the owner put it, and is not offered.
        config.agent_host.gate_listen = Some("100.64.0.2:7747".into());
        config.agent_host.gate_allowed_sources = vec!["100.64.0.1".into()];
        assert!(talk_alone(&config), "a gate off loopback");
        assert!(!setup_config(Some(&config), Role::Machine).gate);
    }

    #[test]
    fn a_bridge_setup_hub_offers_its_door_and_the_config_wins() {
        let mut config = HqConfig::default();
        assert!(targets(&config, Role::Hub).is_empty());
        config.bridge.web_listen = Some("127.0.0.1:5690".into());
        assert!(matches!(
            targets(&config, Role::Hub).get(SVC_WEB),
            Some(hq_bridge::DoorTarget::Tcp(a)) if a.port() == 5690
        ));
        assert!(setup_config(Some(&config), Role::Hub).web);
        config.bridge.services = BTreeMap::from([("web".to_string(), "127.0.0.1:5691".into())]);
        assert!(matches!(
            targets(&config, Role::Hub).get(SVC_WEB),
            Some(hq_bridge::DoorTarget::Tcp(a)) if a.port() == 5691
        ));
    }

    #[test]
    fn bridge_setup_never_takes_a_configured_name_port_or_forward() {
        let mut config = HqConfig::default();
        config.agent_host.hosts.insert(
            "laptop".into(),
            serde_yaml::from_str("ssh: \"me@100.64.0.1\"").unwrap(),
        );
        let id = hq_bridge::key::load_or_create_key(&tempfile::tempdir().unwrap().path().join("k"))
            .unwrap()
            .public()
            .to_string();
        config.bridge.forwards = vec![hq_core::config::BridgeForward {
            peer: id.to_uppercase(),
            service: "web".into(),
            listen: "127.0.0.1:47480".into(),
            fail_fast_secs: None,
            when: Default::default(),
        }];
        let setup = setup_config(Some(&config), Role::Machine);
        assert!(setup.reserved_names.contains(&"laptop".to_string()));
        assert_eq!(setup.reserved_ports, [47_480]);
        assert_eq!(setup.configured_forwards, [(id, "web".to_string())]);
        assert!(
            setup.authorized_keys.ends_with("gate_authorized_keys"),
            "{:?}",
            setup.authorized_keys
        );
    }
}
