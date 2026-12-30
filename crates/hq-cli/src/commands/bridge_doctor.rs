//! `hq bridge doctor`: walks the chain that makes a paired computer a working helper host, from
//! "is it paired" to "does the hub answer `/mcp` through the forward", and stops at the first
//! layer that fails with the command that fixes it. Adding the Intel Air took six hand probes
//! (ping, forward, gate, host check, MCP handshake, helper status) to find one dead layer; this is
//! those probes in order. The probing is in [`collect`]; [`diagnose`] only reads the facts, so it
//! is tested with made-up ones.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::{Database, bridge as peers, bridge_setup as rows};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const MCP_TIMEOUT: Duration = Duration::from_secs(8);
const SETTLE_STEP: Duration = Duration::from_secs(2);
const KEY_HEADER: &str = "x-api-key";
const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"hq-bridge-doctor","version":"1"}}}"#;

/// How a hub's `/mcp` answered through this computer's forward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum McpProbe {
    Ok,
    /// The forward port refused the connection.
    Refused,
    /// Nothing came back in time: the forward is open but the hub is not answering through it.
    Silent,
    /// The hub answered, and did not accept this computer's key.
    KeyRefused,
    /// `bridge.forwards` suppresses the setup forward and provides no TCP port to probe.
    NoTcpForward,
    Other(String),
    /// No key was ever received from this hub.
    NoKey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HubFacts {
    pub name: String,
    pub peer_id: String,
    pub local_port: u16,
    /// Whether the hub was told this computer offers its gate.
    pub offered: bool,
    pub mcp: McpProbe,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Facts {
    /// Active paired peers.
    pub peers: usize,
    /// Hubs this computer has a setup row for.
    pub hubs: Vec<HubFacts>,
    /// `agent_host.gate_listen`, as configured.
    pub gate_listen: Option<String>,
    /// Whether something accepts connections at the gate address.
    pub gate_up: bool,
    /// Whether the login service that runs `hq bridge serve` is installed.
    pub service_installed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Ok,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Check {
    pub layer: &'static str,
    pub state: State,
    pub detail: String,
    /// What to run, for a failure.
    pub fix: Option<String>,
}

fn ok(layer: &'static str, detail: impl Into<String>) -> Check {
    Check {
        layer,
        state: State::Ok,
        detail: detail.into(),
        fix: None,
    }
}

fn fail(layer: &'static str, detail: impl Into<String>, fix: impl Into<String>) -> Check {
    Check {
        layer,
        state: State::Fail,
        detail: detail.into(),
        fix: Some(fix.into()),
    }
}

/// The layers in order. A layer that fails explains the ones after it, so the list ends there.
pub(crate) fn diagnose(f: &Facts) -> Vec<Check> {
    let mut out = Vec::new();
    if f.peers == 0 {
        out.push(fail(
            "paired",
            "this computer is not paired with anything",
            "hq bridge pair   (or `hq bridge join` with the phone's link)",
        ));
        return out;
    }
    out.push(ok("paired", format!("{} paired device(s)", f.peers)));
    if f.hubs.is_empty() {
        out.push(fail(
            "setup",
            "paired, but no hub has set this computer up (no setup row)",
            "hq bridge serve   (setup runs at start; if it stays empty the paired device is not a hub)",
        ));
        return out;
    }
    out.push(ok("setup", format!("{} hub(s) set up", f.hubs.len())));
    if f.gate_listen.is_none() {
        out.push(fail(
            "gate",
            "agent_host.gate_listen is not set, so the phone cannot start helpers here",
            "hq bridge pair --setup   (turns the gate on at 127.0.0.1:7747), then restart `hq bridge serve`",
        ));
        return out;
    }
    if let Some(stale) = f.hubs.iter().find(|h| !h.offered) {
        out.push(fail(
            "gate",
            format!(
                "the gate is on, but hub `{}` was told this computer offers none",
                stale.name
            ),
            "restart `hq bridge serve`: setup runs again once for a hub told otherwise",
        ));
        return out;
    }
    out.push(ok("gate", "configured, and every hub knows it"));
    if !f.gate_up {
        out.push(fail(
            "host",
            "nothing answers at the gate address, so the host is not running",
            "hq host install   (runs the host as a login service), or `hq host serve` in a terminal",
        ));
        return out;
    }
    out.push(ok("host", "the host's gate answers on loopback"));
    if !f.service_installed {
        // Not fatal: serve may run by hand. The forward check below says whether it is running.
        out.push(fail(
            "service",
            "the bridge is not installed as a login service, so it stops when the terminal closes",
            "hq bridge pair --setup   (installs it), or keep `hq bridge serve` open",
        ));
    } else {
        out.push(ok("service", "the bridge starts at login"));
    }
    for h in &f.hubs {
        let layer = "hub";
        out.push(match &h.mcp {
            McpProbe::Ok => ok(layer, format!("`{}` answers /mcp through the forward", h.name)),
            McpProbe::Refused => fail(
                layer,
                format!("the forward to `{}` (port {}) is closed: the bridge is not running", h.name, h.local_port),
                "hq bridge serve   (and check the login service)",
            ),
            McpProbe::Silent => fail(
                layer,
                format!("the forward to `{}` is open but the hub does not answer through it", h.name),
                format!("hq bridge ping {}   (then check the relay: `hq bridge serve` defaults to --relay auto)", h.peer_id),
            ),
            McpProbe::KeyRefused => fail(
                layer,
                format!("`{}` answered and refused this computer's key", h.name),
                "pair again: hq bridge pair   (the hub only resends a key it never gave out)",
            ),
            McpProbe::NoTcpForward => fail(
                layer,
                format!(
                    "no TCP forward is open to `{}`: bridge.forwards suppresses setup port {}",
                    h.name, h.local_port
                ),
                "check `bridge.forwards` in config.yaml",
            ),
            McpProbe::NoKey => fail(
                layer,
                format!("`{}` never gave this computer a key", h.name),
                "pair again: hq bridge pair",
            ),
            McpProbe::Other(why) => fail(
                layer,
                format!("`{}` answered something unexpected: {why}", h.name),
                format!("hq bridge ping {}", h.peer_id),
            ),
        });
    }
    out
}

fn gate_addr(listen: &str) -> Option<SocketAddr> {
    listen.parse().ok()
}

fn connects(addr: SocketAddr) -> bool {
    TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).is_ok()
}

fn service_installed() -> bool {
    let Ok(home) = super::host_install::home() else {
        return false;
    };
    if cfg!(target_os = "macos") {
        home.join("Library/LaunchAgents/com.hq.bridge.plist")
            .exists()
    } else {
        home.join(".config/systemd/user/hq-bridge.service").exists()
    }
}

async fn probe_mcp(port: u16, key: Option<&str>) -> McpProbe {
    let Some(key) = key.filter(|k| !k.is_empty()) else {
        return McpProbe::NoKey;
    };
    let url = format!("http://127.0.0.1:{port}{}", rows::HUB_MCP_PATH);
    let client = match reqwest::Client::builder().timeout(MCP_TIMEOUT).build() {
        Ok(c) => c,
        Err(e) => return McpProbe::Other(e.to_string()),
    };
    let sent = client
        .post(url)
        .header(KEY_HEADER, key)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(INITIALIZE)
        .send()
        .await;
    match sent {
        Ok(r) if r.status().is_success() => McpProbe::Ok,
        Ok(r) if matches!(r.status().as_u16(), 401 | 403) => McpProbe::KeyRefused,
        Ok(r) => McpProbe::Other(format!("HTTP {}", r.status().as_u16())),
        Err(e) if e.is_timeout() => McpProbe::Silent,
        Err(e) if e.is_connect() => McpProbe::Refused,
        Err(e) => McpProbe::Other(e.without_url().to_string()),
    }
}

async fn collect(db: &Database, config: &HqConfig) -> Result<Facts> {
    let active = peers::list(db, false)?;
    let mut hubs = Vec::new();
    for s in rows::list(db)?.into_iter().filter(|s| s.is_hub()) {
        let (local_port, mcp) = match hq_bridge::setup::effective_forward(&s, &config.bridge).port()
        {
            Some(port) => (port, probe_mcp(port, s.mcp_key.as_deref()).await),
            None => (s.local_port, McpProbe::NoTcpForward),
        };
        hubs.push(HubFacts {
            name: s.peer_name,
            peer_id: s.peer_id,
            local_port,
            offered: s.offered,
            mcp,
        });
    }
    let gate_listen = config.agent_host.gate_listen.clone();
    let gate_up = gate_listen
        .as_deref()
        .and_then(gate_addr)
        .is_some_and(|a| tokio::task::block_in_place(|| connects(a)));
    Ok(Facts {
        peers: active.len(),
        hubs,
        gate_listen,
        gate_up,
        service_installed: service_installed(),
    })
}

/// Runs the checks, prints them, and returns whether every layer passed.
pub(crate) async fn run(db: &Database, config: &HqConfig) -> Result<bool> {
    Ok(print(&diagnose(&collect(db, config).await?)))
}

/// [`run`] for services that were installed a moment ago: asks again until every layer passes or
/// `wait` is over, then prints the last answer only.
pub(crate) async fn settle(db: &Database, config: &HqConfig, wait: Duration) -> Result<bool> {
    let until = Instant::now() + wait;
    loop {
        let checks = diagnose(&collect(db, config).await?);
        if checks.iter().all(|c| c.state == State::Ok) || Instant::now() >= until {
            return Ok(print(&checks));
        }
        tokio::time::sleep(SETTLE_STEP).await;
    }
}

fn print(checks: &[Check]) -> bool {
    let mut all_ok = true;
    for c in checks {
        match c.state {
            State::Ok => println!("  ok    {:<8} {}", c.layer, c.detail),
            State::Fail => {
                all_ok = false;
                println!("  FAIL  {:<8} {}", c.layer, c.detail);
                if let Some(fix) = &c.fix {
                    println!("        fix: {fix}");
                }
            }
        }
    }
    println!();
    println!(
        "{}",
        if all_ok {
            "Every layer answers: this computer is a working helper host."
        } else {
            "Fix the first FAIL above and run `hq bridge doctor` again."
        }
    );
    all_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub(mcp: McpProbe, offered: bool) -> HubFacts {
        HubFacts {
            name: "phone".into(),
            peer_id: "ab12".into(),
            local_port: 47772,
            offered,
            mcp,
        }
    }

    fn healthy() -> Facts {
        Facts {
            peers: 1,
            hubs: vec![hub(McpProbe::Ok, true)],
            gate_listen: Some("127.0.0.1:7747".into()),
            gate_up: true,
            service_installed: true,
        }
    }

    fn first_fail(f: &Facts) -> Option<Check> {
        diagnose(f).into_iter().find(|c| c.state == State::Fail)
    }

    #[test]
    fn a_working_computer_passes_every_layer() {
        assert!(first_fail(&healthy()).is_none());
        assert_eq!(diagnose(&healthy()).len(), 6);
    }

    #[test]
    fn the_first_broken_layer_is_named_and_the_rest_are_left_out() {
        let mut f = healthy();
        f.peers = 0;
        let checks = diagnose(&f);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].layer, "paired");

        let mut f = healthy();
        f.gate_listen = None;
        let c = first_fail(&f).unwrap();
        assert_eq!(c.layer, "gate");
        assert!(c.fix.unwrap().contains("--setup"));
        assert_eq!(diagnose(&f).last().unwrap().layer, "gate");
    }

    #[test]
    fn the_gate_turned_on_after_pairing_is_the_fault_from_the_air() {
        let mut f = healthy();
        f.hubs = vec![hub(McpProbe::Ok, false)];
        let c = first_fail(&f).unwrap();
        assert_eq!(c.layer, "gate");
        assert!(c.detail.contains("told this computer offers none"));
        assert!(c.fix.unwrap().contains("restart `hq bridge serve`"));
    }

    #[test]
    fn each_way_the_hub_can_fail_has_its_own_fix() {
        let fix = |mcp| {
            let mut f = healthy();
            f.hubs = vec![hub(mcp, true)];
            first_fail(&f).unwrap().fix.unwrap()
        };
        assert!(fix(McpProbe::Refused).contains("hq bridge serve"));
        assert!(fix(McpProbe::Silent).contains("hq bridge ping ab12"));
        assert!(fix(McpProbe::KeyRefused).contains("pair again"));
        assert!(fix(McpProbe::NoKey).contains("pair again"));
        assert!(fix(McpProbe::Other("HTTP 500".into())).contains("ping"));
    }

    #[test]
    fn a_missing_login_service_is_reported_but_the_hub_is_still_checked() {
        let mut f = healthy();
        f.service_installed = false;
        let checks = diagnose(&f);
        assert!(
            checks
                .iter()
                .any(|c| c.layer == "service" && c.state == State::Fail)
        );
        assert_eq!(checks.last().unwrap().layer, "hub");
    }

    #[test]
    fn a_host_that_is_not_running_stops_the_walk() {
        let mut f = healthy();
        f.gate_up = false;
        let c = first_fail(&f).unwrap();
        assert_eq!(c.layer, "host");
        assert_eq!(diagnose(&f).last().unwrap().layer, "host");
    }

    #[tokio::test]
    async fn collect_probes_the_configured_forward_port_instead_of_setup_local_port() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let configured_port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 512];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}")
                .await;
        });

        let db = Database::open_memory().unwrap();
        let peer_id = "ab12";
        peers::add_peer(&db, peer_id, "hub", &[], &[]).unwrap();
        assert!(
            rows::record(
                &db,
                &rows::Setup {
                    peer_id: peer_id.into(),
                    peer_role: rows::ROLE_HUB.into(),
                    peer_name: "hub".into(),
                    local_port: 1, // closed port; must not be probed
                    peer_offers: true,
                    peer_port: None,
                    mcp_key: Some(rows::new_device_key()),
                    offered: true,
                },
                None,
            )
            .unwrap()
        );

        let mut config = HqConfig::default();
        config.bridge.forwards.push(hq_core::config::BridgeForward {
            peer: peer_id.into(),
            service: hq_bridge::setup::SVC_WEB.into(),
            listen: format!("127.0.0.1:{configured_port}"),
            fail_fast_secs: None,
            when: Default::default(),
        });

        let facts = collect(&db, &config).await.unwrap();
        server.await.unwrap();
        assert_eq!(facts.hubs.len(), 1);
        assert_eq!(facts.hubs[0].local_port, configured_port);
        assert_eq!(facts.hubs[0].mcp, McpProbe::Ok);
    }

    #[test]
    fn a_suppressed_forward_points_at_bridge_forwards() {
        let mut f = healthy();
        f.hubs = vec![hub(McpProbe::NoTcpForward, true)];
        let c = first_fail(&f).unwrap();
        assert_eq!(c.layer, "hub");
        assert!(c.detail.contains("bridge.forwards"));
        assert!(c.fix.unwrap().contains("bridge.forwards"));
    }
}
