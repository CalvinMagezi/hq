//! `screen.phone_pair`: joins this computer to a phone over Wi-Fi, with no cable, from what the
//! phone's **Wireless debugging** screen shows (Android 11 and newer). The owner reads it off the
//! phone and types it; nobody else can call this.
//!
//! When the address is this computer's own, the host is the phone (its Linux). `adb` is then moved
//! to a port that stays the same until the phone restarts, and the host remembers it (`self`), so it
//! keeps working when Wireless debugging turns itself off.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::path::Path;
use std::time::Duration;

use hq_screen::Adb;
use serde_json::{Value, json};

type Fail = (&'static str, String);

/// The port `adb` listens on when the phone is the one this host runs on.
const SELF_PORT: u16 = 5555;
/// `adb` on the phone restarts when its port changes; this is how long it gets to come back.
const RESTART: Duration = Duration::from_millis(700);
const TRIES: u32 = 10;

fn invalid<T>(message: &str) -> Result<T, Fail> {
    Err(("invalid", message.to_string()))
}

/// A phone is on the owner's own network or private mesh, never out on the internet.
fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            // 100.64.0.0/10 is where private meshes such as Tailscale put devices.
            v4.is_private() || v4.is_loopback() || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

fn text<'a>(params: &'a Value, key: &str) -> &'a str {
    params.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

/// `192.168.1.5:41234`, exactly as the Wireless debugging screen shows it.
fn address(params: &Value) -> Result<SocketAddr, Fail> {
    let Ok(at) = text(params, "address").parse::<SocketAddr>() else {
        return invalid(
            "type the address as the phone's Wireless debugging screen shows it, such as 192.168.1.5:41234",
        );
    };
    if at.port() == 0 || !private(at.ip()) {
        return invalid("that is not the address of a phone on your own network");
    }
    Ok(at)
}

/// The pairing port and code, when the phone has not paired with this computer before. The port may
/// come as the whole address the pairing box shows.
fn pairing(params: &Value) -> Result<Option<(u16, String)>, Fail> {
    let (port, code) = (text(params, "pair_port"), text(params, "code"));
    if port.is_empty() && code.is_empty() {
        return Ok(None);
    }
    let port = port.rsplit(':').next().unwrap_or_default();
    let Some(port) = port.parse::<u16>().ok().filter(|p| *p != 0) else {
        return invalid("type the pairing port from the box with the code");
    };
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return invalid("the pairing code is six digits");
    }
    Ok(Some((port, code.to_string())))
}

/// Whether `ip` belongs to this computer: only then can a socket be bound to it.
fn is_here(ip: IpAddr) -> bool {
    ip.is_loopback() || UdpSocket::bind((ip, 0)).is_ok()
}

/// What `adb` printed, or nothing when it failed. It exits 0 for some failures, so callers look for
/// the words of success.
fn say(adb: &dyn Adb, args: &[&str]) -> String {
    adb.run(args)
        .map(|out| String::from_utf8_lossy(&out).into_owned())
        .unwrap_or_default()
}

fn connected(adb: &dyn Adb, serial: &str) -> bool {
    say(adb, &["connect", serial]).contains("connected to")
}

fn ready(adb: &dyn Adb, serial: &str) -> bool {
    say(adb, &["-s", serial, "get-state"]).trim() == "device"
}

/// Moves the phone this host runs on to [`SELF_PORT`] and notes it in `dir`.
fn keep_self(
    adb: &dyn Adb,
    over_wifi: &str,
    dir: &Path,
    pause: &dyn Fn(Duration),
) -> Result<Value, Fail> {
    let kept = SocketAddr::from((Ipv4Addr::LOCALHOST, SELF_PORT)).to_string();
    if !say(adb, &["-s", over_wifi, "tcpip", &SELF_PORT.to_string()]).contains("restarting") {
        return Err((
            "screen_failed",
            "the phone would not move adb to a lasting port; try again".into(),
        ));
    }
    let mut joined = false;
    for _ in 0..TRIES {
        pause(RESTART);
        joined = connected(adb, &kept) && ready(adb, &kept);
        if joined {
            break;
        }
    }
    let _ = adb.run(&["disconnect", over_wifi]);
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(dir.join("self"), format!("{SELF_PORT}\n")))
        .map_err(|e| {
            (
                "screen_failed",
                format!("could not note this phone here: {e}"),
            )
        })?;
    if !joined {
        return Err((
            "phone_unauthorized",
            "nearly there: unlock the phone and tap Allow on \"Allow USB debugging\", with \"Always allow\" ticked".into(),
        ));
    }
    Ok(json!({ "serial": kept, "this_phone": true }))
}

/// Where Android puts Wireless debugging's port: somewhere new each time it is turned on.
const PORTS: std::ops::RangeInclusive<u16> = 30000..=65535;

/// Whether what listens on `port` of this computer is a phone's Wireless debugging: asked to
/// connect, it answers by asking for TLS.
fn is_wireless_adb(port: u16) -> bool {
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut to) = TcpStream::connect_timeout(&at, Duration::from_millis(200)) else {
        return false;
    };
    // A socket can reach itself on loopback when nothing listens there.
    if to.local_addr().ok() == Some(at) {
        return false;
    }
    let payload = b"host::\0";
    let command = u32::from_le_bytes(*b"CNXN");
    let sum: u32 = payload.iter().map(|b| u32::from(*b)).sum();
    let header = [
        command,
        0x0100_0001,
        0x0010_0000,
        payload.len() as u32,
        sum,
        !command,
    ];
    let mut message: Vec<u8> = header.iter().flat_map(|w| w.to_le_bytes()).collect();
    message.extend_from_slice(payload);
    let mut answer = [0u8; 4];
    to.set_read_timeout(Some(Duration::from_millis(500)))
        .and_then(|()| to.write_all(&message))
        .and_then(|()| to.read_exact(&mut answer))
        .is_ok()
        && &answer == b"STLS"
}

/// After the phone this host runs on restarts: finds Wireless debugging, which the owner has turned
/// on at the phone, and moves `adb` back to the lasting port. The pairing from before still holds.
pub(crate) fn restore(
    adb: &dyn Adb,
    params: &Value,
    dir: &Path,
    pause: &dyn Fn(Duration),
) -> Result<Value, Fail> {
    restore_among(adb, params, dir, pause, PORTS)
}

fn restore_among(
    adb: &dyn Adb,
    params: &Value,
    dir: &Path,
    pause: &dyn Fn(Duration),
    ports: impl IntoIterator<Item = u16>,
) -> Result<Value, Fail> {
    if params.get("owner").and_then(Value::as_bool) != Some(true) {
        return Err(("owner_only", "only the owner can restore a phone".into()));
    }
    let Some(kept) = crate::screen_phone::self_serial(dir) else {
        return invalid("no phone was added to this computer by itself");
    };
    if connected(adb, &kept) && ready(adb, &kept) {
        return Ok(json!({ "serial": kept, "this_phone": true }));
    }
    for port in ports.into_iter().filter(|p| is_wireless_adb(*p)) {
        let serial = SocketAddr::from((Ipv4Addr::LOCALHOST, port)).to_string();
        if connected(adb, &serial) && ready(adb, &serial) {
            return keep_self(adb, &serial, dir, pause);
        }
    }
    Err((
        "phone_gone",
        "on the phone, unlock it and turn on Wireless debugging in Developer options, then press Restore again. If it was on already, add the phone again with a pairing code".into(),
    ))
}

pub(crate) fn pair(
    adb: &dyn Adb,
    params: &Value,
    dir: &Path,
    pause: &dyn Fn(Duration),
) -> Result<Value, Fail> {
    if params.get("owner").and_then(Value::as_bool) != Some(true) {
        return Err(("owner_only", "only the owner can add a phone".into()));
    }
    let at = address(params)?;
    let pairing = pairing(params)?;
    let here = is_here(at.ip());
    // The phone's own `adb` is reached from inside it by loopback, whatever Wi-Fi it is on.
    let ip = if here {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        at.ip()
    };
    if let Some((port, code)) = pairing {
        let to = SocketAddr::new(ip, port).to_string();
        if !say(adb, &["pair", &to, &code]).contains("Successfully paired") {
            return Err((
                "screen_failed",
                "pairing did not work. The code and its port change each time the box is opened, so keep it open while you type. The computer also needs adb 30 or newer".into(),
            ));
        }
    }
    let serial = SocketAddr::new(ip, at.port()).to_string();
    if !connected(adb, &serial) {
        return Err((
            "phone_gone",
            "the computer could not reach the phone there. Check that Wireless debugging is on and the port is the one on its main screen. A phone this computer has not met needs the pairing code too".into(),
        ));
    }
    if here {
        return keep_self(adb, &serial, dir, pause);
    }
    Ok(json!({ "serial": serial, "this_phone": false }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// An `adb` that pairs, connects and restarts, unless told what to refuse.
    #[derive(Default)]
    struct Phone {
        asked: RefCell<Vec<String>>,
        refuses: &'static str,
    }

    impl Adb for Phone {
        fn run(&self, args: &[&str]) -> Result<Vec<u8>, Fail> {
            let line = args.join(" ");
            self.asked.borrow_mut().push(line.clone());
            let said = match args {
                _ if !self.refuses.is_empty() && line.starts_with(self.refuses) => "failed",
                ["pair", ..] => "Successfully paired to it",
                ["connect", _] => "connected to it",
                [_, _, "tcpip", _] => "restarting in TCP mode port: 5555",
                [_, _, "get-state"] => "device\n",
                _ => "",
            };
            Ok(said.into())
        }
    }

    fn run(phone: &Phone, params: Value) -> (Result<Value, Fail>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let got = pair(phone, &params, dir.path(), &|_| {});
        (got, dir)
    }

    #[test]
    fn a_phone_that_runs_its_own_host_ends_up_on_a_lasting_port() {
        let phone = Phone::default();
        // Loopback stands for "an address of this computer".
        let (got, dir) = run(
            &phone,
            json!({"owner": true, "address": "127.0.0.1:41234",
                   "pair_port": "127.0.0.1:37000", "code": "123456"}),
        );
        assert_eq!(
            got.unwrap(),
            json!({"serial": "127.0.0.1:5555", "this_phone": true})
        );
        assert_eq!(
            *phone.asked.borrow(),
            [
                "pair 127.0.0.1:37000 123456",
                "connect 127.0.0.1:41234",
                "-s 127.0.0.1:41234 tcpip 5555",
                "connect 127.0.0.1:5555",
                "-s 127.0.0.1:5555 get-state",
                "disconnect 127.0.0.1:41234",
            ]
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("self")).unwrap(),
            "5555\n"
        );
    }

    #[test]
    fn a_phone_on_the_same_network_is_left_on_its_own_port() {
        let phone = Phone::default();
        // 10.255.255.254 is private and not one of the test machine's addresses.
        let (got, dir) = run(
            &phone,
            json!({"owner": true, "address": "10.255.255.254:41234"}),
        );
        assert_eq!(
            got.unwrap(),
            json!({"serial": "10.255.255.254:41234", "this_phone": false})
        );
        assert_eq!(*phone.asked.borrow(), ["connect 10.255.255.254:41234"]);
        assert!(!dir.path().join("self").exists());
    }

    #[test]
    fn only_the_owner_adds_a_phone_and_only_one_on_their_own_network() {
        let phone = Phone::default();
        for owner in [json!(false), Value::Null] {
            let (got, _) = run(&phone, json!({"owner": owner, "address": "127.0.0.1:1"}));
            assert_eq!(got.unwrap_err().0, "owner_only");
        }
        for bad in [
            json!({"address": ""}),
            json!({"address": "example.com:5555"}),
            json!({"address": "8.8.8.8:5555"}),
            json!({"address": "192.168.1.5:0"}),
            json!({"address": "127.0.0.1:41234", "code": "123456"}),
            json!({"address": "127.0.0.1:41234", "pair_port": "37000", "code": "12; reboot"}),
        ] {
            let mut params = bad.clone();
            params["owner"] = json!(true);
            assert_eq!(run(&phone, params).0.unwrap_err().0, "invalid", "{bad}");
        }
        assert!(phone.asked.borrow().is_empty());
    }

    #[test]
    fn what_did_not_work_is_said_and_nothing_is_noted() {
        let ask = json!({"owner": true, "address": "127.0.0.1:41234",
                         "pair_port": "37000", "code": "123456"});
        for (refuses, code) in [
            ("pair", "screen_failed"),
            ("connect", "phone_gone"),
            ("-s 127.0.0.1:41234 tcpip", "screen_failed"),
        ] {
            let phone = Phone {
                refuses,
                ..Phone::default()
            };
            let (got, dir) = run(&phone, ask.clone());
            assert_eq!(got.unwrap_err().0, code, "{refuses}");
            assert!(!dir.path().join("self").exists(), "{refuses}");
        }
        // Moved to the lasting port but the phone is waiting for Allow: noted, so it joins after.
        let phone = Phone {
            refuses: "-s 127.0.0.1:5555 get-state",
            ..Phone::default()
        };
        let (got, dir) = run(&phone, ask);
        assert_eq!(got.unwrap_err().0, "phone_unauthorized");
        assert!(dir.path().join("self").exists());
    }

    /// A listener that answers one connection with `reply`.
    fn listener(reply: &'static [u8]) -> u16 {
        let at = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = at.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in at.incoming().take(1).flatten() {
                let mut stream = stream;
                let mut asked = [0u8; 31];
                if stream.read_exact(&mut asked).is_ok() && &asked[..4] == b"CNXN" {
                    let _ = stream.write_all(reply);
                }
            }
        });
        port
    }

    #[test]
    fn a_restart_is_mended_by_finding_wireless_debugging() {
        let owner = json!({"owner": true});
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("self"), "5555\n").unwrap();
        // The lasting port does not answer until the phone has been moved back to it.
        struct Restarted(Phone);
        impl Adb for Restarted {
            fn run(&self, args: &[&str]) -> Result<Vec<u8>, Fail> {
                let moved = self.0.asked.borrow().iter().any(|a| a.contains("tcpip"));
                if !moved && args == ["connect", "127.0.0.1:5555"] {
                    return Ok("failed to connect".into());
                }
                self.0.run(args)
            }
        }
        let phone = Restarted(Phone::default());
        let other = listener(b"HTTP");
        let wireless = listener(b"STLS");
        let got = restore_among(&phone, &owner, dir.path(), &|_| {}, [other, wireless]);
        assert_eq!(
            got.unwrap(),
            json!({"serial": "127.0.0.1:5555", "this_phone": true})
        );
        let asked = phone.0.asked.borrow();
        assert_eq!(asked[0], format!("connect 127.0.0.1:{wireless}"));
        assert_eq!(asked[2], format!("-s 127.0.0.1:{wireless} tcpip 5555"));
    }

    #[test]
    fn a_restore_needs_the_owner_a_phone_added_before_and_wireless_debugging_on() {
        let phone = Phone {
            refuses: "connect",
            ..Phone::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let go = |params: Value| {
            restore_among(&phone, &params, dir.path(), &|_| {}, [])
                .unwrap_err()
                .0
        };
        assert_eq!(go(json!({})), "owner_only");
        assert_eq!(go(json!({"owner": true})), "invalid");
        std::fs::write(dir.path().join("self"), "5555\n").unwrap();
        assert_eq!(go(json!({"owner": true})), "phone_gone");
    }
}
