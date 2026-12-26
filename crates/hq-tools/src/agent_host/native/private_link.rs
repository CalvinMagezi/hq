//! Whether a login may travel to another computer: only where somebody who records the traffic
//! today cannot open it later with a quantum computer (`docs/security/LOCKBOX.md`, "Travelling to
//! another computer").
//!
//! Two roads qualify. A paired link whose newest connection agreed ML-KEM as well as X25519, which
//! the bridge records on the peer (`bridge_peers.quantum_safe`), and ssh held to the post-quantum
//! key exchanges the local `ssh` knows. Any other address is refused, also one inside WireGuard:
//! this process cannot see what keys carry it.

use std::net::SocketAddr;
use std::time::Duration;

use hq_core::config::{BridgeServicesConfig, DoorTarget, HUB_GATE_SERVICE, HqConfig};
use hq_db::{bridge as peers, bridge_setup as rows};
use rusqlite::Connection;

use super::{Link, NativeBackend};
use crate::agent_host::transport::{Transport, run_with_deadline};
use crate::agent_host::{AgentHostError, HostBackend, OLD_LINK_CODE, bridge_hosts};

/// The key exchanges of OpenSSH that hold against a quantum computer. Releases before 9.9 know the
/// last one only with the project's own suffix (`@` and its domain).
const SSH_KEX: [&str; 3] = [
    "mlkem768x25519-sha256",
    "mlkem768nistp256-sha256",
    "sntrup761x25519-sha512",
];
const ASK_SSH: Duration = Duration::from_secs(5);

/// The host methods whose answer is a login or key, on its way into the Lockbox.
const TAKES: [&str; 2] = ["host.credential_take", "host.google_client_take"];

/// Whether a call brings a login out of the Lockbox with it, or one back for it.
pub(super) fn carries_a_login(method: &str, params: &serde_json::Value) -> bool {
    if TAKES.contains(&method) {
        return true;
    }
    params
        .get(hq_host::browser_policy::LENT_LOGINS)
        .is_some_and(|lent| !lent.is_null() && *lent != serde_json::json!({}))
}

impl NativeBackend {
    /// This host over a way a login may take, or why there is none. Asks the
    /// computer one harmless question first, so what is judged is the connection in use.
    pub(super) fn for_logins(&self) -> Result<Self, AgentHostError> {
        let Link::Remote {
            name,
            transport,
            ssh_program,
        } = &self.link
        else {
            return Ok(self.clone());
        };
        let mut held = self.clone();
        match transport {
            Transport::Tcp { addr, .. } => {
                held.version()?;
                tcp(name, *addr)?;
            }
            Transport::Ssh { .. } => {
                held.link = Link::Remote {
                    name: name.clone(),
                    transport: transport.only_kex(ssh_kex(ssh_program)?),
                    ssh_program: ssh_program.clone(),
                };
                held.version().map_err(|e| ssh_answer(name, e))?;
            }
        }
        Ok(held)
    }
}

fn refused(why: &str) -> AgentHostError {
    AgentHostError::Api {
        code: OLD_LINK_CODE.into(),
        message: format!("{why} No login was sent."),
    }
}

/// Whether the gate at `addr` is behind a paired link that is quantum safe now. The caller has just
/// had an answer through it, so the bridge has judged the connection in use.
fn tcp(host: &str, addr: SocketAddr) -> Result<(), AgentHostError> {
    let config = HqConfig::load_cached().ok();
    let conn = bridge_hosts::read_only();
    let found = match (&config, &conn) {
        (Some(config), Some(conn)) => road(conn, &config.bridge, addr),
        _ => Road::Unknown,
    };
    found.judged(host)
}

#[derive(Debug, PartialEq, Eq)]
enum Road {
    Safe,
    /// A paired link whose newest connection is older, or was never judged.
    Older,
    /// Not a paired link.
    Unknown,
}

impl Road {
    fn judged(self, host: &str) -> Result<(), AgentHostError> {
        match self {
            Self::Safe => Ok(()),
            Self::Older => Err(refused(&format!(
                "A Lockbox login travels only over a quantum-safe link, and the link to {host} is an older one. Tell the owner to update HQ on {host} and on this device, then ask again."
            ))),
            Self::Unknown => Err(refused(&format!(
                "A Lockbox login travels only over a quantum-safe link, and {host} is reached at an address HQ cannot vouch for. Tell the owner to pair {host} with this device (Devices), then ask again."
            ))),
        }
    }
}

fn road(conn: &Connection, bridge: &BridgeServicesConfig, addr: SocketAddr) -> Road {
    let Some(peer) = peer_behind(conn, bridge, addr) else {
        return Road::Unknown;
    };
    match peers::quantum_safe_in(conn, &peer) {
        Ok(Some(true)) => Road::Safe,
        _ => Road::Older,
    }
}

/// The paired machine whose gate the bridge serves at the loopback address `addr`.
fn peer_behind(
    conn: &Connection,
    bridge: &BridgeServicesConfig,
    addr: SocketAddr,
) -> Option<String> {
    if !addr.ip().is_loopback() {
        return None;
    }
    let by_hand = bridge.forwards().unwrap_or_default().into_iter().find(|f| {
        f.service == HUB_GATE_SERVICE
            && matches!(f.listen, DoorTarget::Tcp(listen) if listen == addr)
    });
    if let Some(forward) = by_hand {
        return Some(forward.peer);
    }
    rows::list_in(conn)
        .ok()?
        .into_iter()
        .find(|s| s.peer_offers && s.local_port == addr.port())
        .map(|s| s.peer_id)
}

/// The value of `KexAlgorithms` that keeps `ssh` to the post-quantum exchanges it knows.
fn ssh_kex(program: &str) -> Result<String, AgentHostError> {
    let mut ask = std::process::Command::new(program);
    ask.args(["-Q", "kex"]);
    let known = run_with_deadline(&mut ask, None, ASK_SSH)
        .map(|out| out.stdout)
        .unwrap_or_default();
    let usable: Vec<&str> = known
        .lines()
        .map(str::trim)
        .filter(|kex| SSH_KEX.contains(&kex.split('@').next().unwrap_or_default()))
        .collect();
    if usable.is_empty() {
        return Err(refused(
            "A Lockbox login travels only over a quantum-safe link, and the ssh program on this device is too old for one. Tell the owner to update it.",
        ));
    }
    Ok(usable.join(","))
}

/// `e`, or the refusal when it says the other end's ssh knows no post-quantum exchange.
fn ssh_answer(host: &str, e: AgentHostError) -> AgentHostError {
    match &e {
        AgentHostError::Unreachable { detail, .. }
            if detail.contains("no matching key exchange method") =>
        {
            refused(&format!(
                "A Lockbox login travels only over a quantum-safe link, and the ssh server on {host} is too old for one. Tell the owner to update it, or to pair {host} with this device (Devices)."
            ))
        }
        _ => e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::Database;

    fn laptop(port: u16) -> rows::Setup {
        rows::Setup {
            peer_id: "laptop-id".into(),
            peer_role: rows::ROLE_MACHINE.into(),
            peer_name: "laptop".into(),
            local_port: port,
            peer_offers: true,
            peer_port: None,
            mcp_key: None,
            offered: false,
        }
    }

    fn at(db: &Database, bridge: &BridgeServicesConfig, addr: &str) -> Road {
        db.with_conn(|c| Ok(road(c, bridge, addr.parse().unwrap())))
            .unwrap()
    }

    #[test]
    fn a_login_goes_only_to_a_paired_machine_whose_link_was_judged_safe() {
        let db = Database::open_memory().unwrap();
        peers::add_peer(&db, "laptop-id", "laptop", &[], &[]).unwrap();
        rows::record(&db, &laptop(47_410), None).unwrap();
        let none = BridgeServicesConfig::default();
        let gate = "127.0.0.1:47410";

        assert_eq!(at(&db, &none, gate), Road::Older, "never judged");
        peers::set_quantum_safe(&db, "laptop-id", false).unwrap();
        assert_eq!(at(&db, &none, gate), Road::Older);
        peers::set_quantum_safe(&db, "laptop-id", true).unwrap();
        assert_eq!(at(&db, &none, gate), Road::Safe);

        assert_eq!(at(&db, &none, "127.0.0.1:47411"), Road::Unknown);
        assert_eq!(at(&db, &none, "10.77.0.2:47410"), Road::Unknown);
        peers::revoke(&db, "laptop-id").unwrap();
        assert_ne!(at(&db, &none, gate), Road::Safe);
    }

    #[test]
    fn a_forward_set_by_hand_counts_when_it_reaches_the_gate() {
        let db = Database::open_memory().unwrap();
        peers::add_peer(&db, "laptop-id", "laptop", &[], &[]).unwrap();
        peers::set_quantum_safe(&db, "laptop-id", true).unwrap();
        let forwards = |service: &str| -> BridgeServicesConfig {
            serde_yaml::from_str(&format!(
                "forwards:\n  - peer: laptop-id\n    service: {service}\n    listen: 127.0.0.1:47500\n"
            ))
            .unwrap()
        };
        assert_eq!(at(&db, &forwards("gate"), "127.0.0.1:47500"), Road::Safe);
        assert_eq!(at(&db, &forwards("web"), "127.0.0.1:47500"), Road::Unknown);
    }

    /// A stand-in for `ssh` that knows `kex`, logs how it was called and what it was sent, and
    /// answers every request (or fails as an older server does).
    fn ssh(dir: &std::path::Path, kex: &str, old_server: bool) -> NativeBackend {
        use std::os::unix::fs::PermissionsExt;
        let program = dir.join("ssh");
        let log = dir.join("log");
        let answer = if old_server {
            "echo 'Unable to negotiate with 192.0.2.7 port 22: no matching key exchange method found.' >&2; exit 255"
        } else {
            "echo '{\"result\": {}}'"
        };
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\nif [ \"$1\" = -Q ]; then echo '{kex}'; exit 0; fi\necho \"$*\" >> {log}\ncat >> {log}\n{answer}\n",
                log = log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        NativeBackend::remote_with_program(
            "laptop",
            "me@example.com",
            None,
            None,
            "hq host gate",
            Some(dir.join("mux")),
            program.to_str().unwrap(),
        )
    }

    fn lend(host: &NativeBackend) -> Result<serde_json::Value, AgentHostError> {
        let login = serde_json::json!({"lent_logins": {"shop": {"password": "canary"}}});
        host.lane("e2e.open", &login)
    }

    #[test]
    fn over_ssh_a_login_travels_on_a_connection_of_its_own_with_quantum_safe_keys() {
        let dir = tempfile::tempdir().unwrap();
        let host = ssh(
            dir.path(),
            "curve25519-sha256\nsntrup761x25519-sha512@example.com\nmlkem768x25519-sha256",
            false,
        );
        lend(&host).unwrap();
        let log = std::fs::read_to_string(dir.path().join("log")).unwrap();
        for call in log.lines().filter(|l| l.contains("BatchMode")) {
            assert!(
                call.contains(
                    "-o KexAlgorithms=sntrup761x25519-sha512@example.com,mlkem768x25519-sha256 "
                ),
                "{call}"
            );
            assert!(call.contains("ControlPath=none") && !call.contains("ControlMaster=auto"));
        }
        assert!(log.contains("canary"));

        // Any other call still shares the connection and leaves the keys to ssh.
        std::fs::remove_file(dir.path().join("log")).unwrap();
        host.lane("e2e.list", &serde_json::json!({"lent_logins": {}}))
            .unwrap();
        let log = std::fs::read_to_string(dir.path().join("log")).unwrap();
        assert!(log.contains("ControlMaster=auto") && !log.contains("KexAlgorithms"));
    }

    #[test]
    fn an_ssh_too_old_on_either_side_is_refused_before_the_login_leaves() {
        for (kex, old_server) in [
            ("curve25519-sha256", false),
            ("mlkem768x25519-sha256", true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let host = ssh(dir.path(), kex, old_server);
            assert_eq!(host.takes_logins().unwrap_err().code(), Some(OLD_LINK_CODE));
            assert_eq!(lend(&host).unwrap_err().code(), Some(OLD_LINK_CODE));
            for take in TAKES {
                let taken = host.credential(take, &serde_json::json!({}));
                assert_eq!(taken.unwrap_err().code(), Some(OLD_LINK_CODE));
            }
            let log = std::fs::read_to_string(dir.path().join("log")).unwrap_or_default();
            assert!(!log.contains("canary"), "{log}");
            assert!(!TAKES.iter().any(|t| log.contains(t)), "{log}");
        }
    }

    #[test]
    fn each_refusal_names_the_computer_and_says_no_login_was_sent() {
        for road in [Road::Older, Road::Unknown] {
            let e = road.judged("laptop").unwrap_err();
            assert_eq!(e.code(), Some(OLD_LINK_CODE));
            assert!(e.to_string().contains("laptop"), "{e}");
            assert!(e.to_string().contains("No login was sent"), "{e}");
        }
    }
}
