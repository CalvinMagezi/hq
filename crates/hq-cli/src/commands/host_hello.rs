//! Tells the hub this computer is here. Opening the forward to the hub makes the bridge dial it,
//! and the hub notes the connection as proof the machine is up (`hq-bridge` `seen.rs`), which is
//! what wakes anything waiting for this host (`hq_db::wake_waits`). Sent when the host starts and
//! when the computer wakes from sleep; between those nothing is sent. A sleep shows up as the
//! wall clock jumping ahead of the monotonic one, so no timer touches the network.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// How often the host compares the two clocks. Local only.
const CLOCK_CHECK: Duration = Duration::from_secs(5);
/// A wall clock this far ahead of the monotonic one means the machine slept.
const SLEEP_JUMP: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(15);
/// The forward may not be listening yet right after a start or wake.
const HELLO_TRIES: u32 = 6;
const HELLO_RETRY: Duration = Duration::from_secs(10);

#[cfg(feature = "bridge")]
fn hub_ports_from(
    setups: &[hq_db::bridge_setup::Setup],
    bridge: &hq_core::config::BridgeServicesConfig,
) -> Vec<u16> {
    setups
        .iter()
        .filter(|s| s.is_hub())
        .filter_map(|s| hq_bridge::setup::effective_forward(s, bridge).port())
        .collect()
}

#[cfg(not(feature = "bridge"))]
fn hub_ports_from(
    setups: &[hq_db::bridge_setup::Setup],
    _bridge: &hq_core::config::BridgeServicesConfig,
) -> Vec<u16> {
    setups
        .iter()
        .filter(|s| s.is_hub())
        .map(|s| s.local_port)
        .collect()
}

/// HQ hands an agent the port this machine named when the two were paired. A forward set in
/// `bridge.forwards` replaces that one, and then nothing listens on it, so the address is moved
/// to the forward that does. Any other address is left as it is.
pub(super) fn local_hub_url(url: String) -> String {
    let Ok(config) = hq_core::config::HqConfig::load() else {
        return url;
    };
    moved_hub_url(
        url,
        &hq_db::bridge_setup::setups_of(&config),
        &config.bridge,
    )
}

#[cfg(feature = "bridge")]
fn moved_hub_url(
    url: String,
    setups: &[hq_db::bridge_setup::Setup],
    bridge: &hq_core::config::BridgeServicesConfig,
) -> String {
    use hq_bridge::setup::{SetupForward, effective_forward};
    let at = |port: u16| {
        format!(
            "http://127.0.0.1:{port}{}",
            hq_db::bridge_setup::HUB_MCP_PATH
        )
    };
    for setup in setups.iter().filter(|s| s.is_hub()) {
        if let SetupForward::Configured(port) = effective_forward(setup, bridge)
            && url == at(setup.local_port)
        {
            return at(port);
        }
    }
    url
}

#[cfg(not(feature = "bridge"))]
fn moved_hub_url(
    url: String,
    _setups: &[hq_db::bridge_setup::Setup],
    _bridge: &hq_core::config::BridgeServicesConfig,
) -> String {
    url
}

/// Forward ports of the hubs this machine is paired with.
fn hub_ports() -> Vec<u16> {
    let Ok(config) = hq_core::config::HqConfig::load() else {
        return Vec::new();
    };
    hub_ports_from(&hq_db::bridge_setup::setups_of(&config), &config.bridge)
}

/// One request through the forward. The forward listens even while the hub cannot be reached, so
/// only an HTTP answer from the hub proves it was dialed: the request needs no key and is refused
/// for lack of one, which is all the answer takes.
fn hello_once(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(ANSWER_TIMEOUT));
    if stream
        .write_all(b"GET /mcp HTTP/1.0\r\nHost: hub\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut start = [0u8; 5];
    stream.read_exact(&mut start).is_ok() && &start == b"HTTP/"
}

fn hello() {
    for port in hub_ports() {
        for _ in 0..HELLO_TRIES {
            if hello_once(port) {
                break;
            }
            thread::sleep(HELLO_RETRY);
        }
    }
}

/// Whether the wall clock moved `jump` more than the monotonic clock between two looks.
pub(crate) fn slept(wall_moved: Duration, mono_moved: Duration, jump: Duration) -> bool {
    wall_moved > mono_moved + jump
}

/// Starts the hello thread. It lives as long as the host process.
pub fn spawn() {
    // A machine with no hub paired has nobody to tell; pairing later takes a host restart.
    if hub_ports().is_empty() {
        return;
    }
    thread::spawn(|| {
        hello();
        let (mut wall, mut mono) = (SystemTime::now(), Instant::now());
        loop {
            thread::sleep(CLOCK_CHECK);
            let (wall_now, mono_now) = (SystemTime::now(), Instant::now());
            let wall_moved = wall_now.duration_since(wall).unwrap_or_default();
            if slept(wall_moved, mono_now.duration_since(mono), SLEEP_JUMP) {
                hello();
            }
            (wall, mono) = (wall_now, mono_now);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_big_gap_between_the_clocks_counts_as_sleep() {
        let s = Duration::from_secs;
        assert!(!slept(s(5), s(5), s(30)), "an ordinary tick");
        assert!(!slept(s(34), s(5), s(30)), "a small clock adjustment");
        assert!(slept(s(600), s(5), s(30)), "a lid closed for ten minutes");
    }

    #[test]
    fn a_closed_forward_is_not_a_hello() {
        assert!(!hello_once(1));
    }

    fn serve_once(reply: &'static [u8]) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut buf = [0u8; 64];
            let _ = conn.read(&mut buf);
            let _ = conn.write_all(reply);
        });
        port
    }

    #[test]
    fn only_an_http_answer_counts_as_reaching_the_hub() {
        assert!(hello_once(serve_once(b"HTTP/1.0 401 Unauthorized\r\n\r\n")));
        assert!(
            !hello_once(serve_once(b"")),
            "a forward that closes at once has no hub behind it"
        );
    }

    #[cfg(feature = "bridge")]
    #[test]
    fn hub_ports_uses_configured_forward_port() {
        use hq_core::config::{BridgeForward, BridgeServicesConfig};
        use hq_db::bridge_setup::{ROLE_HUB, Setup};

        let setups = vec![Setup {
            peer_id: "ab12".into(),
            peer_role: ROLE_HUB.into(),
            peer_name: "hub".into(),
            local_port: 47_500,
            peer_offers: true,
            peer_port: None,
            mcp_key: None,
            offered: true,
        }];

        let mut cfg = BridgeServicesConfig::default();
        cfg.forwards.push(BridgeForward {
            peer: "ab12".into(),
            service: hq_bridge::setup::SVC_WEB.into(),
            listen: "127.0.0.1:47480".into(),
            fail_fast_secs: None,
            when: Default::default(),
        });
        assert_eq!(hub_ports_from(&setups, &cfg), vec![47_480]);

        let mut clash = BridgeServicesConfig::default();
        clash.forwards.push(BridgeForward {
            peer: "other".into(),
            service: hq_bridge::setup::SVC_WEB.into(),
            listen: "127.0.0.1:47500".into(),
            fail_fast_secs: None,
            when: Default::default(),
        });
        assert!(hub_ports_from(&setups, &clash).is_empty());
    }

    #[cfg(feature = "bridge")]
    #[test]
    fn an_agents_hq_address_follows_the_configured_forward() {
        use hq_core::config::{BridgeForward, BridgeServicesConfig};
        use hq_db::bridge_setup::{ROLE_HUB, Setup};

        let setups = vec![Setup {
            peer_id: "ab12".into(),
            peer_role: ROLE_HUB.into(),
            peer_name: "hub".into(),
            local_port: 47_500,
            peer_offers: true,
            peer_port: None,
            mcp_key: None,
            offered: true,
        }];
        let url = |port: u16| format!("http://127.0.0.1:{port}/mcp");

        let mut cfg = BridgeServicesConfig::default();
        assert_eq!(moved_hub_url(url(47_500), &setups, &cfg), url(47_500));

        cfg.forwards.push(BridgeForward {
            peer: "ab12".into(),
            service: hq_bridge::setup::SVC_WEB.into(),
            listen: "127.0.0.1:47480".into(),
            fail_fast_secs: None,
            when: Default::default(),
        });
        assert_eq!(moved_hub_url(url(47_500), &setups, &cfg), url(47_480));
        assert_eq!(
            moved_hub_url(url(47_501), &setups, &cfg),
            url(47_501),
            "an address that is not this pairing's is left alone"
        );
    }
}
