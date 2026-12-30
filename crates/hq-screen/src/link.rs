//! A Windows desktop, reached from the HQ host that runs in WSL2 on the same PC.
//!
//! WSL2 cannot see the Windows desktop, and a program it starts there may land in a session with no
//! screen. So a small program runs in the owner's own Windows session (`hq-screen`) and calls the
//! host: it connects to a port on this machine only, and then answers `screen.*` requests, one
//! line each way. Everything about who may call stays where it was, in the host.
//!
//! Both ends prove they hold the same key before anything is asked, because either could be
//! impersonated by another program on the PC: the host by whoever takes the port first, the helper
//! by whoever connects. The key lives in a file in HQ's own folder inside WSL, which the sandbox
//! keeps helpers out of; the Windows program reads it from there and keeps no copy.

use std::io::{BufRead, BufReader, Read, Write};
#[cfg(any(target_os = "linux", test))]
use std::net::TcpListener;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
#[cfg(any(target_os = "linux", test))]
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(any(target_os = "linux", test))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(target_os = "linux", test))]
use std::sync::{Condvar, Mutex};
use std::time::Duration;
#[cfg(any(target_os = "linux", test))]
use std::time::Instant;

use hmac::{Hmac, Mac};
use rand::RngCore;
use serde_json::{Value, json};
use sha2::Sha256;

use crate::Fail;

/// Where the host listens, on this machine only.
pub const DEFAULT_PORT: u16 = 7749;
const MAGIC: &str = "HQSCREEN1";
/// Connections the helper keeps open, so a waiting live view does not hold up a click.
const HELPER_CONNECTIONS: usize = 4;
#[cfg(any(target_os = "linux", test))]
/// Most connections the host keeps.
const KEPT: usize = 8;
/// Longest line either way: a picture and change.
const MAX_LINE: u64 = 4 * 1024 * 1024;
/// Longest line before the other end has proved anything.
const MAX_HELLO: u64 = 1024;
const HELLO_WAIT: Duration = Duration::from_secs(5);
/// How long one request takes at most, on top of a live view's own wait.
const ANSWER: Duration = Duration::from_secs(25);
#[cfg(any(target_os = "linux", test))]
/// The most one call takes in all, retry included. The caller gives up after 45 seconds, and its
/// own "timed out" would hide the reason given here.
const BUDGET: Duration = Duration::from_secs(40);
#[cfg(any(target_os = "linux", test))]
/// How long the host waits for a free connection: the helper reconnects within this.
const FREE_WAIT: Duration = Duration::from_secs(4);
/// An idle connection is remade this often, in case it died without saying.
const IDLE: Duration = Duration::from_secs(600);
const RETRY: Duration = Duration::from_secs(3);

#[cfg(any(target_os = "linux", test))]
const NEVER_CONNECTED: &str = "The HQ screen program on the Windows side of this PC has not \
     connected since HQ started. Sign in to Windows there, or run `hq-screen install` in PowerShell \
     again. If an antivirus other than Windows' own is installed, add \
     %LOCALAPPDATA%\\hq-screen\\hq-screen.exe to its exceptions (docs/SCREEN_CONTROL.md).";
#[cfg(any(target_os = "linux", test))]
const GONE: &str = "The HQ screen program on Windows was connected and has stopped. Sign in to \
     Windows on this PC. If you are signed in, run `hq-screen install` in PowerShell again.";
#[cfg(any(target_os = "linux", test))]
const SILENT: &str = "The HQ screen program on Windows is connected and did not answer. An \
     antivirus may be holding it: add %LOCALAPPDATA%\\hq-screen\\hq-screen.exe to its \
     exceptions. Look at the screen again before repeating anything.";
#[cfg(any(target_os = "linux", test))]
const LOST: &str = "the HQ screen program on Windows stopped answering partway. Look at the screen \
     again before repeating anything.";

#[cfg(any(target_os = "linux", test))]
/// Codes a helper may answer with, as callers know them.
const CODES: &[&str] = &[
    "unsupported",
    "display",
    "screen_failed",
    "screen_denied",
    "capture_failed",
    "invalid",
    "private_app",
    "only_app",
    "app_not_there",
    "taken_over",
    "owner_only",
    "unknown_method",
];

/// The port and the key, as the file in WSL holds them.
pub struct LinkFile {
    pub port: u16,
    pub key: String,
}

/// Reads the link file. `None` when the link is not set up.
pub fn read_link_file(path: &Path) -> Option<LinkFile> {
    let value: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let port = u16::try_from(value["port"].as_u64()?)
        .ok()
        .filter(|p| *p > 0)?;
    let key = value["key"].as_str().filter(|k| k.len() >= 32)?.to_string();
    Some(LinkFile { port, key })
}

/// The link file, made with a new key when there is none. Readable by this user only.
pub fn ensure_link_file(path: &Path) -> std::io::Result<LinkFile> {
    if let Some(there) = read_link_file(path) {
        return Ok(there);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = LinkFile {
        port: DEFAULT_PORT,
        key: random_hex(),
    };
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let body = json!({ "port": file.port, "key": file.key }).to_string();
    options.open(path)?.write_all(body.as_bytes())?;
    Ok(file)
}

fn random_hex() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn mac(key: &str, parts: [&str; 3]) -> Hmac<Sha256> {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key.as_bytes())
        .expect("HMAC takes a key of any length");
    mac.update(parts.join("|").as_bytes());
    mac
}

fn proof(key: &str, parts: [&str; 3]) -> String {
    hex::encode(mac(key, parts).finalize().into_bytes())
}

fn proves(key: &str, parts: [&str; 3], given: &Value) -> bool {
    let given = given.as_str().and_then(|g| hex::decode(g).ok());
    given.is_some_and(|g| mac(key, parts).verify_slice(&g).is_ok())
}

/// One line of at most `most` bytes. An error when it is longer or the other end is gone.
fn read_line(reader: &mut BufReader<TcpStream>, most: u64) -> std::io::Result<Value> {
    let mut line = Vec::new();
    reader.by_ref().take(most).read_until(b'\n', &mut line)?;
    if line.pop() != Some(b'\n') {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    serde_json::from_slice(&line).map_err(std::io::Error::other)
}

fn write_line(reader: &mut BufReader<TcpStream>, value: &Value) -> std::io::Result<()> {
    let mut line = value.to_string();
    line.push('\n');
    reader.get_mut().write_all(line.as_bytes())
}

type Conn = BufReader<TcpStream>;

#[cfg(any(target_os = "linux", test))]
/// The host's end: the connections the helper has made and not yet been asked on.
#[cfg(any(target_os = "linux", test))]
pub(crate) struct Hub {
    key_file: PathBuf,
    idle: Mutex<Vec<Conn>>,
    arrived: Condvar,
    /// Whether a program holding the key has connected since the host started.
    seen: AtomicBool,
    answer_wait: Duration,
}

#[cfg(any(target_os = "linux", test))]
impl Hub {
    pub(crate) fn start(key_file: PathBuf, listener: TcpListener) -> Arc<Self> {
        Self::start_waiting(key_file, listener, ANSWER)
    }

    fn start_waiting(key_file: PathBuf, listener: TcpListener, answer_wait: Duration) -> Arc<Self> {
        let hub = Arc::new(Self {
            key_file,
            idle: Mutex::new(Vec::new()),
            arrived: Condvar::new(),
            seen: AtomicBool::new(false),
            answer_wait,
        });
        let accepting = Arc::clone(&hub);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                let hub = Arc::clone(&accepting);
                std::thread::spawn(move || hub.greet(stream));
            }
        });
        hub
    }

    /// Whether the owner has the link set up.
    pub(crate) fn enabled(&self) -> bool {
        read_link_file(&self.key_file).is_some()
    }

    fn idle(&self) -> std::sync::MutexGuard<'_, Vec<Conn>> {
        self.idle.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn greet(&self, stream: TcpStream) {
        let Some(file) = read_link_file(&self.key_file) else {
            return;
        };
        let timed = stream
            .set_read_timeout(Some(HELLO_WAIT))
            .and_then(|()| stream.set_write_timeout(Some(HELLO_WAIT)))
            .and_then(|()| stream.set_nodelay(true));
        if timed.is_err() {
            return;
        }
        let mut conn = BufReader::new(stream);
        let ours = random_hex();
        let hello = format!("{MAGIC} {ours}\n");
        if conn.get_mut().write_all(hello.as_bytes()).is_err() {
            return;
        }
        let Ok(answer) = read_line(&mut conn, MAX_HELLO) else {
            return;
        };
        let Some(theirs) = answer["nonce"].as_str().map(str::to_string) else {
            return;
        };
        if !proves(&file.key, ["helper", &ours, &theirs], &answer["proof"]) {
            return;
        }
        let back = json!({ "proof": proof(&file.key, ["host", &theirs, &ours]) });
        if write_line(&mut conn, &back).is_err() {
            return;
        }
        self.seen.store(true, Ordering::Relaxed);
        let mut idle = self.idle();
        idle.push(conn);
        if idle.len() > KEPT {
            idle.remove(0);
        }
        self.arrived.notify_one();
    }

    /// A connection that is still open, waiting a moment for one.
    fn free(&self, deadline: Instant) -> Option<Conn> {
        let until = deadline.min(Instant::now() + FREE_WAIT);
        let mut idle = self.idle();
        loop {
            while let Some(conn) = idle.pop() {
                if open(conn.get_ref()) {
                    return Some(conn);
                }
            }
            let left = until.checked_duration_since(Instant::now())?;
            idle = self
                .arrived
                .wait_timeout(idle, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    fn exchange(
        conn: &mut Conn,
        method: &str,
        params: &Value,
        wait: Duration,
    ) -> std::io::Result<Value> {
        conn.get_ref().set_read_timeout(Some(wait))?;
        conn.get_ref().set_write_timeout(Some(wait))?;
        write_line(conn, &json!({ "method": method, "params": params }))?;
        read_line(conn, MAX_LINE)
    }

    /// Asks the helper one thing.
    pub(crate) fn ask(&self, method: &str, params: &Value) -> Result<Value, Fail> {
        // Reading can be repeated on another connection. Anything else may have happened already.
        let repeatable = matches!(
            method,
            "screen.status" | "screen.look" | "screen.ui" | "screen.app_look" | "screen.app_ui"
        );
        let tries = if repeatable { 2 } else { 1 };
        let live_wait = Duration::from_millis(params["wait_ms"].as_u64().unwrap_or(0).min(10_000));
        let deadline = Instant::now() + BUDGET;
        let mut failed = None;
        for _ in 0..tries {
            let Some(mut conn) = self.free(deadline) else {
                break;
            };
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let wait = (self.answer_wait + live_wait).min(left);
            let mut answer = match Self::exchange(&mut conn, method, params, wait) {
                Ok(answer) => answer,
                Err(e) if timed_out(&e) => {
                    // A program that is there and silent will be silent on the next one too.
                    failed = Some(SILENT);
                    break;
                }
                Err(_) => {
                    failed = Some(LOST);
                    continue;
                }
            };
            self.idle().push(conn);
            self.arrived.notify_one();
            return match answer["code"].as_str() {
                Some(code) => Err((
                    CODES
                        .iter()
                        .find(|c| **c == code)
                        .copied()
                        .unwrap_or("screen_failed"),
                    answer["message"]
                        .as_str()
                        .unwrap_or("the Windows side could not do that")
                        .to_string(),
                )),
                None => Ok(answer["ok"].take()),
            };
        }
        let absent = match self.seen.load(Ordering::Relaxed) {
            true => GONE,
            false => NEVER_CONNECTED,
        };
        if method == "screen.status" {
            return Ok(json!({
                "platform": "windows",
                "supported": false,
                "can_look": false,
                "can_act": false,
                "displays": [],
                "missing": ["windows_helper"],
                "note": failed.unwrap_or(absent),
            }));
        }
        Err(match failed {
            Some(why) => ("screen_failed", why.to_string()),
            None => ("display", absent.to_string()),
        })
    }
}

#[cfg(any(target_os = "linux", test))]
fn timed_out(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

#[cfg(any(target_os = "linux", test))]
/// Whether the other end has not closed it. Nothing is waiting to be read on an idle connection.
fn open(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return false;
    }
    let quiet = matches!(
        stream.peek(&mut [0u8; 1]),
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock
    );
    stream.set_nonblocking(false).is_ok() && quiet
}

/// What the helper answers a request with: [`crate::call`] outside the tests.
pub type Answer = fn(&str, &Value) -> Result<Value, Fail>;

fn connect(port: u16, key: &dyn Fn() -> Option<String>) -> Option<Conn> {
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let stream = TcpStream::connect_timeout(&at, Duration::from_secs(2)).ok()?;
    stream.set_read_timeout(Some(HELLO_WAIT)).ok()?;
    stream.set_write_timeout(Some(HELLO_WAIT)).ok()?;
    stream.set_nodelay(true).ok()?;
    let mut conn = BufReader::new(stream);
    let mut hello = String::new();
    conn.by_ref().take(MAX_HELLO).read_line(&mut hello).ok()?;
    let theirs = hello.strip_prefix(MAGIC)?.trim().to_string();
    // Read only now: reading it starts WSL, which a PC that shut it down did not ask for.
    let key = key()?;
    let ours = random_hex();
    let answer = json!({ "nonce": ours, "proof": proof(&key, ["helper", &theirs, &ours]) });
    write_line(&mut conn, &answer).ok()?;
    let back = read_line(&mut conn, MAX_HELLO).ok()?;
    proves(&key, ["host", &ours, &theirs], &back["proof"]).then_some(conn)
}

/// Answers requests on one connection until it ends.
fn serve_conn(mut conn: Conn, answer: Answer) {
    let timed = conn
        .get_ref()
        .set_read_timeout(Some(IDLE))
        .and_then(|()| conn.get_ref().set_write_timeout(Some(ANSWER)));
    if timed.is_err() {
        return;
    }
    while let Ok(request) = read_line(&mut conn, MAX_LINE) {
        let method = request["method"].as_str().unwrap_or_default();
        let reply = match method.starts_with("screen.") {
            true => answer(method, &request["params"]),
            false => Err(("unknown_method", format!("no method {method:?}"))),
        };
        let reply = match reply {
            Ok(ok) => json!({ "ok": ok }),
            Err((code, message)) => json!({ "code": code, "message": message }),
        };
        if write_line(&mut conn, &reply).is_err() {
            return;
        }
    }
}

/// The helper's side: keeps connections to the host open and answers on them, for good.
pub fn run_helper(
    port: u16,
    key: impl Fn() -> Option<String> + Send + Sync + 'static,
    answer: Answer,
) {
    let key = Arc::new(key);
    let workers: Vec<_> = (0..HELPER_CONNECTIONS)
        .map(|_| {
            let key = Arc::clone(&key);
            std::thread::spawn(move || {
                loop {
                    match connect(port, key.as_ref()) {
                        Some(conn) => serve_conn(conn, answer),
                        None => std::thread::sleep(RETRY),
                    }
                }
            })
        })
        .collect();
    for worker in workers {
        let _ = worker.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn echo(method: &str, params: &Value) -> Result<Value, Fail> {
        match method {
            "screen.ui" => Err(("private_app", "kept out".into())),
            "screen.act" => Err(("something_new", "odd".into())),
            _ => Ok(json!({ "method": method, "params": params })),
        }
    }

    fn hub(name: &str) -> (Arc<Hub>, u16, String, PathBuf) {
        let dir = std::env::temp_dir().join(format!("hq-screen-link-{name}-{}", random_hex()));
        let path = dir.join("windows-screen.json");
        let key = ensure_link_file(&path).unwrap().key;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        (Hub::start(path.clone(), listener), port, key, dir)
    }

    fn helper(port: u16, key: String) {
        std::thread::spawn(move || run_helper(port, move || Some(key.clone()), echo));
    }

    #[test]
    fn a_request_goes_to_the_helper_and_its_answer_comes_back() {
        let (hub, port, key, dir) = hub("ask");
        helper(port, key);
        let out = hub.ask("screen.look", &json!({ "display": 1 })).unwrap();
        assert_eq!(out["params"]["display"], 1);
        let (code, why) = hub.ask("screen.ui", &json!({})).unwrap_err();
        assert_eq!((code, why.as_str()), ("private_app", "kept out"));
        // A code this build does not know is still a failure.
        assert_eq!(
            hub.ask("screen.act", &json!({})).unwrap_err().0,
            "screen_failed"
        );
        // More requests at once than one connection could take.
        std::thread::scope(|scope| {
            for _ in 0..12 {
                scope.spawn(|| hub.ask("screen.look", &json!({})).unwrap());
            }
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_silent_helper_is_asked_once_and_named_as_silent() {
        let dir = std::env::temp_dir().join(format!("hq-screen-link-silent-{}", random_hex()));
        let path = dir.join("windows-screen.json");
        let key = ensure_link_file(&path).unwrap().key;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let wait = Duration::from_millis(400);
        let hub = Hub::start_waiting(path, listener, wait);
        // Two connections that never answer, so a second try would have one to use.
        let _held: Vec<_> = (0..2)
            .map(|_| connect(port, &|| Some(key.clone())).unwrap())
            .collect();
        std::thread::sleep(Duration::from_millis(200));
        let started = Instant::now();
        let (code, why) = hub.ask("screen.look", &json!({})).unwrap_err();
        assert!(started.elapsed() < wait * 2, "{:?}", started.elapsed());
        assert_eq!(code, "screen_failed");
        assert!(
            why.contains("did not answer") && why.contains("antivirus"),
            "{why}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_helper_that_left_is_told_apart_from_one_that_never_came() {
        let (hub, port, key, dir) = hub("gone");
        let never = hub.ask("screen.ui", &json!({})).unwrap_err().1;
        assert!(never.contains("has not connected"), "{never}");
        drop(connect(port, &|| Some(key.clone())).unwrap());
        std::thread::sleep(Duration::from_millis(200));
        let gone = hub.ask("screen.ui", &json!({})).unwrap_err().1;
        assert!(gone.contains("has stopped"), "{gone}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn nobody_without_the_key_is_asked_anything() {
        let (hub, port, _, dir) = hub("wrong");
        helper(port, "0".repeat(64));
        let status = hub.ask("screen.status", &json!({})).unwrap();
        assert_eq!(status["supported"], false);
        assert_eq!(status["missing"][0], "windows_helper");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_helper_answers_no_host_that_lacks_the_key() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let impostor = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut conn = BufReader::new(stream);
            conn.get_mut()
                .write_all(format!("{MAGIC} {}\n", random_hex()).as_bytes())
                .unwrap();
            read_line(&mut conn, MAX_HELLO).unwrap();
            write_line(&mut conn, &json!({ "proof": "00".repeat(32) })).unwrap();
        });
        let key = "k".repeat(64);
        assert!(connect(port, &move || Some(key.clone())).is_none());
        impostor.join().unwrap();
    }

    #[test]
    fn turning_the_link_off_stops_new_connections() {
        let (hub, port, key, dir) = hub("off");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!hub.enabled());
        assert!(connect(port, &move || Some(key.clone())).is_none());
    }

    #[test]
    fn the_link_file_is_kept_and_private() {
        let dir = std::env::temp_dir().join(format!("hq-screen-file-{}", random_hex()));
        let path = dir.join("windows-screen.json");
        let first = ensure_link_file(&path).unwrap();
        assert_eq!(first.key.len(), 64);
        assert_eq!(ensure_link_file(&path).unwrap().key, first.key);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
