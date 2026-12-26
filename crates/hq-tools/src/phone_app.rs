//! The link to the HQ app on the phone HQ itself runs on, for that phone's own screen.
//!
//! The app's screen service (an accessibility service the owner turns on) connects to a Unix
//! socket HQ opens in the app's private folder, so only the app's own user can reach it. HQ asks
//! one thing at a time, a JSON line each way, and `hq_screen` turns looks, taps and typing into
//! those requests. Nothing is listened for unless the app started HQ with [`SOCKET_ENV`].

use std::path::Path;

use serde_json::{Value, json};

/// What the phone itself is called where computers are listed.
pub const HOST: &str = "this-phone";
/// The app sets this to where HQ should listen.
pub const SOCKET_ENV: &str = "HQ_PHONE_SCREEN_SOCKET";

const APP_OFF: &str = "The HQ app is not showing this phone's screen. On the phone, open HQ, then Permissions and privacy, and turn on Screen control.";

type Fail = (&'static str, String);

#[cfg(unix)]
mod link {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::{APP_OFF, Fail};

    /// Longest answer read from the app: a picture and change.
    const MAX_LINE: u64 = 2 * 1024 * 1024;
    /// How long the app has to answer one request.
    const ANSWER: Duration = Duration::from_secs(20);

    struct Conn {
        reader: BufReader<UnixStream>,
        next: u64,
    }

    /// The one app connected now, if any.
    #[derive(Default)]
    pub(super) struct Link(Mutex<Option<Conn>>);

    impl Link {
        fn conn(&self) -> std::sync::MutexGuard<'_, Option<Conn>> {
            self.0.lock().unwrap_or_else(|e| e.into_inner())
        }

        /// Takes each connection as it comes; the newest one is the app.
        pub(super) fn accept(self: &Arc<Self>, listener: UnixListener) {
            let link = Arc::clone(self);
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let timed = stream
                        .set_read_timeout(Some(ANSWER))
                        .and_then(|()| stream.set_write_timeout(Some(ANSWER)));
                    if timed.is_ok() {
                        *link.conn() = Some(Conn {
                            reader: BufReader::new(stream),
                            next: 0,
                        });
                    }
                }
            });
        }
    }

    fn exchange(conn: &mut Conn, mut request: Value) -> std::io::Result<Value> {
        conn.next += 1;
        request["id"] = json!(conn.next);
        let mut line = request.to_string();
        line.push('\n');
        conn.reader.get_mut().write_all(line.as_bytes())?;
        let mut answer = String::new();
        (&mut conn.reader).take(MAX_LINE).read_line(&mut answer)?;
        let answer: Value = serde_json::from_str(&answer).map_err(std::io::Error::other)?;
        // A late answer to an earlier request would be taken for this one.
        if answer["id"] != json!(conn.next) {
            return Err(std::io::Error::other("out of step"));
        }
        Ok(answer)
    }

    /// The app's own codes, as the ones callers know.
    fn code_of(code: &str) -> &'static str {
        match code {
            "screen_denied" => "screen_denied",
            "invalid" => "invalid",
            "capture_failed" => "capture_failed",
            "taken_over" => "taken_over",
            "unsupported" => "unsupported",
            _ => "screen_failed",
        }
    }

    impl hq_screen::AppLink for Link {
        fn ask(&self, request: Value) -> Result<Value, Fail> {
            let mut slot = self.conn();
            let off = || ("app_off", APP_OFF.to_string());
            let conn = slot.as_mut().ok_or_else(off)?;
            let Ok(mut answer) = exchange(conn, request) else {
                *slot = None;
                return Err(off());
            };
            match answer["code"].as_str() {
                Some(code) => Err((
                    code_of(code),
                    answer["message"]
                        .as_str()
                        .unwrap_or("the phone could not do that")
                        .to_string(),
                )),
                None => Ok(answer["ok"].take()),
            }
        }
    }

    pub(super) static LINK: OnceLock<Arc<Link>> = OnceLock::new();

    pub(super) fn open(path: &Path) -> std::io::Result<Arc<Link>> {
        // Left by a run that ended: nobody is behind it.
        let _ = std::fs::remove_file(path);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let link = Arc::new(Link::default());
        link.accept(UnixListener::bind(path)?);
        Ok(link)
    }
}

/// Starts listening for the app, when the app asked for it. Called once, as HQ starts.
pub fn listen_if_asked() {
    #[cfg(unix)]
    if let Some(path) = std::env::var_os(SOCKET_ENV).filter(|p| !p.is_empty()) {
        match link::open(Path::new(&path)) {
            Ok(opened) => drop(link::LINK.set(opened)),
            Err(e) => tracing::warn!(error = %e, "the phone's screen link could not be opened"),
        }
    }
    #[cfg(not(unix))]
    let _ = Path::new("");
}

fn on(
    link: &dyn hq_screen::AppLink,
    method: &str,
    params: &Value,
    owner: bool,
) -> Result<Value, Fail> {
    hq_screen::call_app(link, method, params, owner)
}

#[cfg(unix)]
fn linked() -> Option<std::sync::Arc<link::Link>> {
    link::LINK.get().cloned()
}

/// `screen.status`, `screen.look`, `screen.ui` and `screen.act` for the phone HQ runs on. `owner` is true only
/// for the owner's own requests.
pub fn screen(method: &str, params: &Value, owner: bool) -> Result<Value, Fail> {
    #[cfg(unix)]
    if let Some(link) = linked() {
        return on(link.as_ref(), method, params, owner);
    }
    let _ = (method, params, owner);
    Err(("app_off", APP_OFF.to_string()))
}

fn row_of(status: Result<Value, Fail>) -> Value {
    let mut row = match status {
        Ok(status) if status.is_object() => status,
        Ok(_) => json!({ "supported": false }),
        Err((_, why)) => json!({ "supported": false, "note": why }),
    };
    row["host"] = json!(HOST);
    row["reachable"] = json!(true);
    row["platform"] = json!("android");
    row
}

/// This phone as one more line where computers are listed. `None` where HQ is not run by the app.
pub fn row() -> Option<Value> {
    #[cfg(unix)]
    if linked().is_some() {
        return Some(row_of(screen("screen.status", &json!({}), false)));
    }
    None
}

#[cfg(all(test, unix))]
mod tests;
