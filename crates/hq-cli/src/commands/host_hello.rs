//! Tells the hub this computer is here. Opening the forward to the hub makes the bridge dial it,
//! and the hub notes the connection as proof the machine is up (`hq-bridge` `seen.rs`), which is
//! what wakes anything waiting for this host (`hq_db::wake_waits`). Sent when the host starts and
//! when the computer wakes from sleep; between those nothing is sent. A sleep shows up as the
//! wall clock jumping ahead of the monotonic one, so no timer touches the network.

use std::net::{SocketAddr, TcpStream};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// How often the host compares the two clocks. Local only.
const CLOCK_CHECK: Duration = Duration::from_secs(5);
/// A wall clock this far ahead of the monotonic one means the machine slept.
const SLEEP_JUMP: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// The forward may not be listening yet right after a start or wake.
const HELLO_TRIES: u32 = 6;
const HELLO_RETRY: Duration = Duration::from_secs(10);

/// Forward ports of the hubs this machine is paired with.
fn hub_ports() -> Vec<u16> {
    let Ok(config) = hq_core::config::HqConfig::load() else {
        return Vec::new();
    };
    hq_db::bridge_setup::setups_of(&config)
        .into_iter()
        .filter(|s| s.is_hub())
        .map(|s| s.local_port)
        .collect()
}

fn hello_once(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).is_ok()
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
}
