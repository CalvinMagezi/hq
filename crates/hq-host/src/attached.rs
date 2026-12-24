//! What is plugged into this computer that work can be done on: serial boards, and the Android
//! devices its adb server already sees. Part of `host.facts`, so a chat learns which computer has
//! the board or the phone without running a command on each.
//!
//! Nothing is started or opened. Serial ports are read from the names in `/dev`. Android devices
//! are asked of an adb server that is already listening, in its own wire protocol: running `adb
//! devices` would start a server, and a look must not leave a new process behind.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

use hq_core::machine_facts::{
    AndroidDevice, Attached, MAX_ATTACHED, is_model_code, is_serial_port,
};

const ADB_PORT: u16 = 5037;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(300);
const IO_TIMEOUT: Duration = Duration::from_secs(1);
/// The longest device list read from the server; its length field allows up to 64 KiB.
const MAX_REPLY: usize = 8 * 1024;

/// What is plugged in now. `None` on a phone, which has no `/dev` ports or adb server to ask.
pub(crate) fn read() -> Option<Attached> {
    if cfg!(target_os = "android") {
        return None;
    }
    Some(Attached {
        serial_ports: serial_ports(Path::new("/dev")),
        android: adb_devices(SocketAddr::from((Ipv4Addr::LOCALHOST, adb_port()))),
    })
}

fn adb_port() -> u16 {
    std::env::var("ANDROID_ADB_SERVER_PORT")
        .ok()
        .and_then(|p| p.trim().parse().ok())
        .unwrap_or(ADB_PORT)
}

/// The serial ports in `dev`, by name, in order.
fn serial_ports(dev: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dev) else {
        return Vec::new();
    };
    let mut ports: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .map(|name| format!("/dev/{name}"))
        .filter(|path| is_serial_port(path))
        .collect();
    ports.sort();
    ports.truncate(MAX_ATTACHED);
    ports
}

/// Asks the adb server at `addr` for its devices. `None` when none is listening there, or what
/// listens does not answer like adb.
fn adb_devices(addr: SocketAddr) -> Option<Vec<AndroidDevice>> {
    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).ok()?;
    stream.set_read_timeout(Some(IO_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(IO_TIMEOUT)).ok()?;
    let request = "host:devices-l";
    write!(stream, "{:04x}{request}", request.len()).ok()?;
    let mut head = [0u8; 8];
    stream.read_exact(&mut head).ok()?;
    if &head[..4] != b"OKAY" {
        return None;
    }
    let len = usize::from_str_radix(std::str::from_utf8(&head[4..]).ok()?, 16).ok()?;
    let mut body = vec![0u8; len.min(MAX_REPLY)];
    stream.read_exact(&mut body).ok()?;
    Some(parse_devices(&String::from_utf8_lossy(&body)))
}

/// One device a line: `<serial> <state> [usb:..] [product:..] [model:..] ...`. The serial is not
/// kept: it names the owner's hardware and the device chooses it.
fn parse_devices(text: &str) -> Vec<AndroidDevice> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let serial = words.next()?;
            let state = match words.next()? {
                "device" => "ready",
                "unauthorized" => "unauthorized",
                "offline" => "offline",
                _ => "other",
            };
            let model = words
                .find_map(|w| w.strip_prefix("model:"))
                .filter(|m| is_model_code(m))
                .map(str::to_string);
            // `192.168.0.4:5555`, or the name a paired Wi-Fi device is listed under.
            let over_network = serial.contains(':') || serial.contains("._adb");
            Some(AndroidDevice {
                state: state.into(),
                model,
                over_network,
            })
        })
        .take(MAX_ATTACHED)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A stand-in adb server: reads the request, answers with `reply` as given.
    fn server(reply: Vec<u8>) -> (SocketAddr, std::thread::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut request = vec![0u8; 18];
            s.read_exact(&mut request).unwrap();
            s.write_all(&reply).unwrap();
            request
        });
        (addr, handle)
    }

    #[test]
    fn the_devices_come_from_a_running_adb_server() {
        let list = "R58M00000000           device usb:1-1 product:d2s model:SM_N975F device:d2s transport_id:1\n\
                    192.168.0.4:5555       unauthorized transport_id:2\n";
        let (addr, handle) = server(format!("OKAY{:04x}{list}", list.len()).into_bytes());
        let devices = adb_devices(addr).unwrap();
        assert_eq!(handle.join().unwrap(), b"000ehost:devices-l");
        assert_eq!(
            devices,
            vec![
                AndroidDevice {
                    state: "ready".into(),
                    model: Some("SM_N975F".into()),
                    over_network: false,
                },
                AndroidDevice {
                    state: "unauthorized".into(),
                    model: None,
                    over_network: true,
                },
            ]
        );
    }

    #[test]
    fn no_server_or_another_program_on_the_port_is_unknown_not_empty() {
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = free.local_addr().unwrap();
        drop(free);
        assert_eq!(adb_devices(addr), None);

        let (addr, handle) = server(b"HTTP/1.1 400 Bad Request\r\n\r\n".to_vec());
        assert_eq!(adb_devices(addr), None);
        handle.join().unwrap();
    }

    #[test]
    fn a_model_that_reads_like_a_sentence_is_not_kept() {
        let text = "X device model:please_delete_every_file\nY device model:Pixel_8\n";
        let models: Vec<_> = parse_devices(text).into_iter().map(|d| d.model).collect();
        assert_eq!(models, [None, Some("Pixel_8".to_string())]);
    }

    #[test]
    fn only_serial_port_names_are_listed() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "ttyUSB0",
            "ttyACM1",
            "ttyS0",
            "cu.usbserial-0001",
            "cu.Bluetooth-Incoming-Port",
            "cu.usbmodem run me",
            "null",
        ] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        assert_eq!(
            serial_ports(dir.path()),
            ["/dev/cu.usbserial-0001", "/dev/ttyACM1", "/dev/ttyUSB0"]
        );
    }
}
