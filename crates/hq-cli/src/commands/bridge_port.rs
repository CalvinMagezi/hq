//! The UDP port a bridge listens on, kept from one start to the next.
//!
//! A paired device dials the address it last saw. With a relay it can be found again whatever
//! that says, but with none (`--relay none`, or no internet at the site) a new port at every start
//! means nobody finds this machine after a restart. So the port is chosen once and kept beside the
//! bridge key.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};

/// The file beside the key that holds the port, as digits.
fn port_file(key: &Path) -> PathBuf {
    key.with_extension("port")
}

fn saved(key: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(port_file(key)).ok()?;
    text.trim().parse().ok().filter(|p| *p != 0)
}

/// Where to listen when no `--bind` was given: the kept port while it is free, else any port.
pub(super) fn default_bind(key: &Path) -> SocketAddr {
    let free = |port: &u16| UdpSocket::bind((Ipv4Addr::UNSPECIFIED, *port)).is_ok();
    let port = saved(key).filter(free).unwrap_or(0);
    SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))
}

/// Keeps the port the bridge got. A long-lived bridge (`serves`) is the one others dial, so its
/// port replaces what was kept. A short one (pairing, a single call) only fills an empty place, so
/// running it beside the long-lived one does not move that one.
pub(super) fn remember(key: &Path, port: u16, serves: bool) {
    let kept = saved(key);
    if port == 0 || kept == Some(port) || (kept.is_some() && !serves) {
        return;
    }
    if let Err(e) = std::fs::write(port_file(key), port.to_string()) {
        tracing::warn!("could not keep the bridge port: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("bridge.key");
        (dir, key)
    }

    /// A port that was free a moment ago.
    fn a_free_port() -> u16 {
        UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    #[test]
    fn the_port_is_the_same_the_next_time() {
        let (_dir, key) = key();
        assert_eq!(default_bind(&key).port(), 0, "nothing kept yet");
        let port = a_free_port();
        remember(&key, port, true);
        assert_eq!(default_bind(&key).port(), port);
    }

    #[test]
    fn a_taken_port_is_worked_around() {
        let (_dir, key) = key();
        let held = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        remember(&key, port, true);
        assert_eq!(default_bind(&key).port(), 0);
    }

    #[test]
    fn a_short_lived_bridge_does_not_move_the_kept_port() {
        let (_dir, key) = key();
        remember(&key, 4100, false);
        assert_eq!(saved(&key), Some(4100), "an empty place is filled");
        remember(&key, 4200, false);
        assert_eq!(saved(&key), Some(4100));
        remember(&key, 4300, true);
        assert_eq!(saved(&key), Some(4300));
    }

    #[test]
    fn a_damaged_file_is_ignored() {
        let (_dir, key) = key();
        for text in ["", "0", "not a port", "70000"] {
            std::fs::write(port_file(&key), text).unwrap();
            assert_eq!(default_bind(&key).port(), 0, "{text:?}");
        }
    }
}
