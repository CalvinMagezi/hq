//! Signing in for real: the `browser` tool, `hq host serve`, `hq chrome-bridge`, the extension
//! and a real Chromium, against a fixture site on this computer. Only the owner's card is stood
//! in for, by minting the marker an approval of exactly that call would set. The test then looks
//! for the password in every reply, every log and every file the run left.
//!
//! Opt in (Linux; needs node with `playwright` and its Chromium):
//! `cargo test -p hq-cli --test browser_live -- --ignored`
#![cfg(target_os = "linux")]

use hq_host::browser_logins::{Logins, NewLogin, default_index_path};
use hq_lockbox::{FileKey, Kind, Lockbox, NewItem, Secret, SendAs, field};
use hq_tools::HqTool;
use hq_tools::browser::owner_sign_in::{self, Place};
use hq_tools::browser::{BrowserTool, MARKER_ARG, SESSION_ARG, pin_target};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PASSWORD: &str = "canary-Pw-7Qx9z2";
/// The password of the login kept in the Lockbox, for the button on the Lockbox screen.
const BOXED_PASSWORD: &str = "canary-Pw-boxed-4Kd8";
const USERNAME: &str = "canary-user@example.com";
const EXTENSION_ID: &str = "jddbookhelkaogbnogonmockhfhafpbn";
const CHILD_ENV: &str = "HQ_BROWSER_LIVE_DIR";

/// What the fixture site was sent.
type Received = Arc<Mutex<Vec<(String, String)>>>;

fn page(body: &str) -> String {
    format!("<!doctype html><meta charset=utf-8><title>Fixture</title><body>{body}")
}

fn sign_in_form(action: &str) -> String {
    format!(
        r#"<h1>Fixture sign in</h1>
<form method="post" action="{action}">
<label>Email <input type="email" name="email"></label>
<label>Password <input type="password" name="password" id="pw"></label>
<button type="button" onclick="pw.type='text'">Show</button>
<button type="submit">Sign in</button>
</form>
<label>Attachment <input type="file" id="f" onchange="got.textContent='got '+f.files[0].name"></label>
<p id="got"></p>"#
    )
}

/// A page with the things an agent gets wrong: a drawn switch, a button that is off, a dialog, a
/// link to another page and more lines than one short read holds.
fn agent_page() -> String {
    let rows: String = (0..60).map(|i| format!("<p>row number {i}</p>")).collect();
    page(&format!(
        r#"<h1>Agent fixture</h1>
<div role="switch" aria-checked="true" tabindex="0" onclick="this.setAttribute('aria-checked', this.getAttribute('aria-checked') !== 'true')">Wifi</div>
<button disabled>Send</button>
<a href="/agent/two">Next page</a>
<button onclick="d.showModal()">Open dialog</button>
<form onsubmit="event.preventDefault(); sent.textContent += 'form sent;'"><label>Find <input></label></form>
<p id="sent"></p>
<script>addEventListener('keydown', (e) => {{ if (e.metaKey && e.key === 'k') sent.textContent += 'palette opened;'; }})</script>
<dialog id="d" aria-label="Share"><button onclick="d.close()">Done</button></dialog>
{rows}"#
    ))
}

/// What happens when nobody is at the computer: message boxes, a failing page and a download.
fn hands_page() -> String {
    page(
        r#"<h1>Hands-free fixture</h1>
<button onclick="said.textContent = 'sure: ' + confirm('Send the report?')">Send report</button>
<button onclick="said.textContent = 'gone: ' + confirm('Delete your account?')">Tidy up</button>
<button onclick="said.textContent = 'named: ' + prompt('File name?', 'july')">Name it</button>
<button onclick="alert('Saved'); fetch('/missing'); console.error('save failed'); boom()">Save</button>
<button onclick="setTimeout(() => confirm('Still there?'), 6000)">Later</button>
<a href="/statement">Statement</a>
<p id="said"></p>"#,
    )
}

/// A sign-in that asks for the account name first and the password on the next page.
fn name_first() -> String {
    page(
        r#"<h1>Step one</h1><form method="post" action="/two/next">
<label>Email <input type="email" name="email" autocomplete="username"></label>
<button type="submit">Next</button></form>"#,
    )
}

fn password_next() -> String {
    page(
        r#"<h1>Step two</h1><form method="post" action="/session">
<label>Password <input type="password" name="password" autocomplete="current-password"></label>
<button type="submit">Sign in</button></form>"#,
    )
}

/// A site that echoes what it was sent back into the page and the console: the worst a
/// registered page can do with a password it rightly received.
fn serve(listener: TcpListener, received: Received) {
    let port = listener.local_addr().unwrap().port();
    for stream in listener.incoming().flatten() {
        let received = received.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            let mut first = String::new();
            if reader.read_line(&mut first).is_err() {
                return;
            }
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            if reader.read_exact(&mut body).is_err() {
                return;
            }
            let body = String::from_utf8_lossy(&body).into_owned();
            let mut words = first.split_whitespace();
            let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
            let html = if method == "POST" && path == "/two/next" {
                received.lock().unwrap().push((path.into(), body.clone()));
                password_next()
            } else if method == "POST" {
                received.lock().unwrap().push((path.into(), body.clone()));
                let fields: Vec<(String, String)> = url::form_urlencoded::parse(body.as_bytes())
                    .into_owned()
                    .collect();
                let said: Vec<&str> = fields.iter().map(|(_, v)| v.as_str()).collect();
                page(&format!(
                    "<h1>Welcome</h1><p>debug: you sent {}</p><script>console.error('sent ' + {})</script>",
                    said.join(" and "),
                    json!(said.join(" "))
                ))
            } else if path == "/agent/two" {
                page(
                    "<h1>Second page</h1><button>One</button><button>Two</button><button>Three</button>",
                )
            } else if path == "/two" {
                name_first()
            } else if path == "/hands" {
                hands_page()
            } else if path == "/agent" {
                agent_page()
            } else if path.starts_with("/leaks") {
                page(&sign_in_form(&format!("http://localhost:{port}/collect")))
            } else {
                page(&sign_in_form("/session"))
            };
            let mut stream = reader.into_inner();
            let odd = match path {
                "/statement" => Some((
                    "200 OK",
                    "Content-Type: text/csv\r\nContent-Disposition: attachment; filename=statement.csv",
                    "month,total\njuly,12\n",
                )),
                "/missing" => Some(("404 Not Found", "Content-Type: text/plain", "no")),
                _ => None,
            };
            if let Some((status, headers, body)) = odd {
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\n{headers}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                return;
            }
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                html.len()
            );
        });
    }
}

struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Every reply the model would get, kept for the search at the end.
struct Chat {
    tool: BrowserTool,
    said: Vec<String>,
}

impl Chat {
    /// Runs a call the way governance does: pins the target, and for a call that needs the
    /// owner's card sets the marker an approval of exactly these arguments earns.
    async fn call(&mut self, mut args: Value) -> Result<Value, String> {
        args["host"] = json!("local");
        args[SESSION_ARG] = json!("web:live");
        let out = match pin_target(&mut args).await {
            Err(e) => Err(e.to_string()),
            Ok(()) => {
                if hq_tools::browser::needs_owner_card(&args) {
                    if let Some(card) = hq_tools::browser::sign_in::describe(&args) {
                        eprintln!("--- the owner's card ---\n{card}\n---");
                        self.said.push(card);
                    }
                    args[MARKER_ARG] = json!(hq_core::approval_key::args_digest(&args));
                }
                self.tool.execute(args).await.map_err(|e| e.to_string())
            }
        };
        self.said.push(match &out {
            Ok(v) => v.to_string(),
            Err(e) => e.clone(),
        });
        out
    }

    async fn ok(&mut self, args: Value) -> Value {
        let out = self.call(args.clone()).await;
        out.unwrap_or_else(|e| panic!("{args}: {e}"))
    }

    async fn look(&mut self, tab: i64) -> String {
        let out = self.ok(json!({ "action": "look", "tab_id": tab })).await;
        out["text"].as_str().unwrap().to_string()
    }
}

/// The `eN` on the first line holding `needle`.
fn ref_on(text: &str, needle: &str) -> String {
    let line = text
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle} in:\n{text}"));
    let start = line.find('[').unwrap() + 1;
    line[start..line.find(']').unwrap()].to_string()
}

fn secret(reference: &str, field: &str) -> Value {
    json!({ "kind": "fill_secret", "ref": reference, "secret": { "name": "fixture", "field": field } })
}

async fn settled() {
    tokio::time::sleep(Duration::from_millis(800)).await;
}

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            files_under(&entry.path(), out);
        } else if kind.is_file() {
            out.push(entry.path());
        }
    }
}

async fn drive(dir: &Path) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");
    let received = Received::default();
    let sent = received.clone();
    std::thread::spawn(move || serve(listener, sent));

    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let hq_dir = hq_core::config::HqConfig::hq_dir();
    assert!(hq_dir.starts_with(dir), "never the real HQ folder");
    let vault = hq_host::secret_targets::system_vault().unwrap();
    Logins::new(vault.as_ref(), default_index_path(&hq_dir))
        .add(&NewLogin {
            name: "fixture",
            label: "Fixture account",
            origins: std::slice::from_ref(&base),
            username: USERNAME,
            password: PASSWORD,
        })
        .unwrap();

    let host_log = dir.join("host.log");
    let log = std::fs::File::create(&host_log).unwrap();
    let _host = Killed(
        Command::new(env!("CARGO_BIN_EXE_hq"))
            .args(["host", "serve", "--allow-unsandboxed"])
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap(),
    );

    // Chrome starts the native host itself, with its own environment.
    let profile = dir.join("chrome-profile");
    let hosts = profile.join("NativeMessagingHosts");
    std::fs::create_dir_all(&hosts).unwrap();
    let wrapper = dir.join("bridge.sh");
    let bridge_log = dir.join("bridge.log");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nexport HOME='{}' HQ_CHROME_BRIDGE_SOCK='{}'\nexec '{}' chrome-bridge 2>>'{}'\n",
            home.display(),
            std::env::var("HQ_CHROME_BRIDGE_SOCK").unwrap(),
            env!("CARGO_BIN_EXE_hq"),
            bridge_log.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(
        hosts.join("online.agenthq.browser.json"),
        json!({
            "name": "online.agenthq.browser", "description": "test", "type": "stdio",
            "path": wrapper, "allowed_origins": [format!("chrome-extension://{EXTENSION_ID}/")],
        })
        .to_string(),
    )
    .unwrap();

    let socket = PathBuf::from(std::env::var_os("HQ_CHROME_BRIDGE_SOCK").unwrap());
    let deadline = Instant::now() + Duration::from_secs(30);
    while !socket.exists() {
        assert!(Instant::now() < deadline, "the host never bound the bridge");
        std::thread::sleep(Duration::from_millis(100));
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    // Playwright's browsers live under the real home, which this process no longer has.
    let mut chromium = Command::new("node")
        .arg(root.join("tests/fixtures/browser_live.cjs"))
        .arg(root.join("../../packages/chrome-extension"))
        .arg(&profile)
        .arg(format!("{base}/"))
        .env("HOME", &profile)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("node runs");
    let mut ready = String::new();
    BufReader::new(chromium.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready.trim(), "ready", "Chromium did not start");
    let _chromium = Killed(chromium);

    let mut chat = Chat {
        tool: BrowserTool::new(),
        said: Vec::new(),
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let tab = loop {
        if let Ok(listed) = chat.call(json!({ "action": "tabs" })).await {
            let found = listed["tabs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["url"].as_str().unwrap_or("").starts_with(&base));
            if let Some(t) = found {
                break t["tab_id"].as_i64().unwrap();
            }
        }
        assert!(Instant::now() < deadline, "the extension never connected");
        tokio::time::sleep(Duration::from_millis(500)).await;
    };

    drive_names(&mut chat, &hosts).await;

    let listed = chat.ok(json!({ "action": "credential_list" })).await;
    assert_eq!(listed["logins"][0]["name"], "fixture");

    let seen = chat.look(tab).await;
    let (email, pw) = (
        ref_on(&seen, "textbox \"Email\""),
        ref_on(&seen, "textbox \"Password\""),
    );
    let show = ref_on(&seen, "button \"Show\"");
    let attach = ref_on(&seen, "textbox \"Attachment\"");

    // Fill both fields, then let the page turn the password into plain text: still withheld.
    let filled = chat
        .ok(json!({ "action": "act_batch", "tab_id": tab,
            "steps": [secret(&email, "username"), secret(&pw, "password")] }))
        .await;
    assert_eq!(filled["ok"], true, "{filled}");
    chat.ok(json!({ "action": "grant" })).await;
    let click = |reference: &str, trusted: bool| {
        json!({ "action": "act", "tab_id": tab,
            "step": { "kind": "click", "ref": reference, "trusted": trusted } })
    };
    let shown = chat.ok(click(&show, true)).await;
    assert_eq!(shown["ok"], true, "a trusted click still lands: {shown}");
    let after = chat.look(tab).await;
    assert!(
        after.matches("filled from a saved login").count() == 2,
        "{after}"
    );
    let shot = chat
        .ok(json!({ "action": "screenshot", "tab_id": tab }))
        .await;
    assert_picture(&shot);

    // HQ never types a password as text, approved or not.
    let typed = chat
        .ok(json!({ "action": "act", "tab_id": tab,
            "step": { "kind": "fill", "ref": pw, "text": "hunter2", "sensitive": true } }))
        .await;
    assert_eq!(typed["error"]["code"], "literal_refused", "{typed}");

    // An upload goes to the input the card named.
    let note = dir.join("note.txt");
    std::fs::write(&note, "hello").unwrap();
    let uploaded = chat
        .ok(json!({ "action": "act", "tab_id": tab,
            "step": { "kind": "upload", "ref": attach, "files": [note] } }))
        .await;
    assert_eq!(uploaded["ok"], true, "{uploaded}");
    assert!(chat.look(tab).await.contains("got note.txt"));

    // The field the page turned into plain text no longer takes the password.
    let flipped = chat
        .ok(json!({ "action": "act", "tab_id": tab, "step": secret(&pw, "password") }))
        .await;
    assert_eq!(flipped["error"]["code"], "wrong_field", "{flipped}");

    // Sign in on a fresh tab: one card for the username, the password and the button.
    let opened = chat
        .ok(json!({ "action": "open", "url": format!("{base}/") }))
        .await;
    let tab = opened["tab_id"].as_i64().unwrap();
    settled().await;
    let seen = chat.look(tab).await;
    let (email, pw) = (
        ref_on(&seen, "textbox \"Email\""),
        ref_on(&seen, "textbox \"Password\""),
    );
    let submit = ref_on(&seen, "button \"Sign in\"");
    let done = chat
        .ok(json!({ "action": "act_batch", "tab_id": tab, "steps": [
            secret(&email, "username"), secret(&pw, "password"),
            { "kind": "click", "ref": submit, "sensitive": true },
        ] }))
        .await;
    assert_eq!(done["ok"], true, "{done}");
    settled().await;
    let got = received.lock().unwrap().clone();
    let fields: Vec<(String, String)> = url::form_urlencoded::parse(got[0].1.as_bytes())
        .into_owned()
        .collect();
    assert_eq!(got[0].0, "/session");
    assert!(
        fields.contains(&("email".into(), USERNAME.into())),
        "{fields:?}"
    );
    assert!(
        fields.contains(&("password".into(), PASSWORD.into())),
        "{fields:?}"
    );

    // The page now repeats both back, in its text and its console.
    let welcome = chat.look(tab).await;
    assert!(
        welcome.contains("Welcome") && welcome.contains("[saved login]"),
        "{welcome}"
    );
    let console = chat
        .ok(json!({ "action": "console_errors", "tab_id": tab, "wait_ms": 500 }))
        .await;
    assert!(console.to_string().contains("[saved login]"), "{console}");
    chat.ok(json!({ "action": "network_errors", "tab_id": tab, "wait_ms": 200 }))
        .await;
    chat.ok(json!({ "action": "tabs" })).await;

    // A form that posts to another site gets nothing.
    let opened = chat
        .ok(json!({ "action": "open", "url": format!("{base}/leaks") }))
        .await;
    let leaks = opened["tab_id"].as_i64().unwrap();
    settled().await;
    let seen = chat.look(leaks).await;
    let refused = chat
        .ok(json!({ "action": "act", "tab_id": leaks,
            "step": secret(&ref_on(&seen, "textbox \"Password\""), "password") }))
        .await;
    assert_eq!(refused["error"]["code"], "form_leaves_site", "{refused}");

    // A site the login is not saved for is refused before any card.
    let opened = chat
        .ok(json!({ "action": "open", "url": format!("http://localhost:{port}/") }))
        .await;
    let other = opened["tab_id"].as_i64().unwrap();
    settled().await;
    let seen = chat.look(other).await;
    let refused = chat
        .call(json!({ "action": "act", "tab_id": other,
            "step": secret(&ref_on(&seen, "textbox \"Password\""), "password") }))
        .await
        .unwrap_err();
    assert!(refused.contains("is not saved for"), "{refused}");
    assert_eq!(
        received.lock().unwrap().len(),
        1,
        "only the one sign-in was sent"
    );

    drive_agent_page(&mut chat, &base).await;
    drive_hands_free(&mut chat, &base).await;
    drive_lockbox_button(
        &mut chat,
        dir,
        &format!("http://localhost:{port}"),
        &received,
    )
    .await;

    let mut searched = chat.said.clone();
    let mut files = Vec::new();
    files_under(dir, &mut files);
    for file in files {
        // The vault holds the password, and the browser's own profile is where it was meant to
        // go. The extension's storage inside that profile is not such a place.
        let browsers_own =
            file.starts_with(&profile) && !file.to_string_lossy().contains("Extension Settings");
        if file.starts_with(hq_dir.join("secrets")) || browsers_own {
            continue;
        }
        searched.push(String::from_utf8_lossy(&std::fs::read(&file).unwrap()).into_owned());
    }
    for (i, text) in searched.iter().enumerate() {
        assert!(
            !text.contains(PASSWORD) && !text.contains(BOXED_PASSWORD),
            "the password is in item {i}: {text}"
        );
        assert!(
            !text.contains("canary-Pw"),
            "part of it is in item {i}: {text}"
        );
    }
    eprintln!("searched {} replies and files", searched.len());
}

/// A run of the "Sign in" button, watched until it is over.
async fn pressed(db: &hq_db::Database, chat: &mut Chat) -> (bool, Value) {
    let run = owner_sign_in::begin(db.clone(), "boxed".into(), Place::default())
        .await
        .map(|run| serde_json::to_value(run).unwrap())
        .map_err(|e| e.to_string());
    let mut run = match run {
        Ok(run) => run,
        Err(e) => return (false, json!({ "state": "refused", "message": e })),
    };
    chat.said.push(run.to_string());
    let asked = run["state"] == "waiting";
    if asked {
        // A second press finds the same question instead of raising another.
        let again = owner_sign_in::begin(db.clone(), "boxed".into(), Place::default())
            .await
            .unwrap();
        assert_eq!(again.id, run["id"].as_str().unwrap());
        eprintln!(
            "--- the owner's card ---\n{}\n{}\n---",
            run["title"].as_str().unwrap(),
            run["text"].as_str().unwrap()
        );
        assert!(hq_db::value_items::approve_by_id(db, run["card"].as_str().unwrap()).unwrap());
    }
    let id = run["id"].as_str().unwrap().to_string();
    let deadline = Instant::now() + Duration::from_secs(60);
    while matches!(run["state"].as_str(), Some("waiting" | "signing_in")) {
        assert!(Instant::now() < deadline, "the sign-in never ended: {run}");
        tokio::time::sleep(Duration::from_millis(300)).await;
        run = serde_json::to_value(owner_sign_in::status(&id).unwrap()).unwrap();
        chat.said.push(run.to_string());
    }
    (asked, run)
}

/// The owner's button on a Lockbox login, on the real extension: the card, the typing, the second
/// press that asks nothing, and a sign-in on two pages.
async fn drive_lockbox_button(chat: &mut Chat, dir: &Path, site: &str, received: &Received) {
    let lockbox = Lockbox::new(
        dir.join("lockbox"),
        Arc::new(FileKey(dir.join("home/lockbox.key"))),
    );
    let item = NewItem {
        name: "boxed".into(),
        label: "Boxed account".into(),
        kind: Kind::WebsiteLogin,
        origins: vec![site.to_string()],
        send_as: SendAs::Nowhere,
        on: true,
    };
    let secret = Secret::new()
        .with(field::USERNAME, "boxed@example.com".to_string())
        .and_then(|s| s.with(field::PASSWORD, BOXED_PASSWORD.to_string()))
        .unwrap();
    lockbox.put(&item, &secret, false).unwrap();
    hq_lockbox::install(lockbox);
    let db = hq_db::Database::open(&dir.join("cards.db")).unwrap();
    let sent = || {
        let all = received.lock().unwrap();
        all.iter()
            .map(|(path, body)| {
                let fields: Vec<(String, String)> = url::form_urlencoded::parse(body.as_bytes())
                    .into_owned()
                    .collect();
                (path.clone(), fields)
            })
            .collect::<Vec<_>>()
    };
    let field = |name: &str, value: &str| (name.to_string(), value.to_string());
    let before = sent().len();

    // A tab on the login's site shows the sign-in page already: the button uses it and asks once.
    let (asked, run) = pressed(&db, chat).await;
    assert!(asked, "the first use of a login asks: {run}");
    assert_eq!(run["state"], "done", "{run}");
    settled().await;
    let got = sent();
    assert_eq!(got.len(), before + 1, "{got:?}");
    assert_eq!(got[before].0, "/session");
    for want in [
        field("email", "boxed@example.com"),
        field("password", BOXED_PASSWORD),
    ] {
        assert!(got[before].1.contains(&want), "{got:?}");
    }

    // The tab now says welcome: nothing to type into, and the owner is told so.
    let (_, run) = pressed(&db, chat).await;
    assert!(
        run["message"]
            .as_str()
            .is_some_and(|m| m.contains("no sign-in boxes")),
        "{run}"
    );

    // Two pages, the same day: no card, the name, the next page, then the password.
    chat.ok(json!({ "action": "open", "url": format!("{site}/two") }))
        .await;
    settled().await;
    let before = sent().len();
    let (asked, run) = pressed(&db, chat).await;
    assert!(!asked, "the yes covers the login for the day: {run}");
    assert_eq!(run["state"], "done", "{run}");
    settled().await;
    let got = sent();
    assert_eq!(got.len(), before + 2, "{got:?} {run}");
    assert_eq!(got[before].0, "/two/next");
    assert_eq!(got[before].1, [field("email", "boxed@example.com")]);
    assert_eq!(got[before + 1].0, "/session");
    assert_eq!(got[before + 1].1, [field("password", BOXED_PASSWORD)]);
}

/// The model is handed a picture file, scaled down, and no image bytes as text.
fn assert_picture(shot: &Value) {
    let file = shot["_hq_pictures"][0].as_str().expect("a picture file");
    assert!(shot.to_string().len() < 2_000, "no image bytes in the text");
    let bytes = std::fs::read(file).unwrap();
    assert_eq!(&bytes[..2], &[0xff, 0xd8], "a JPEG");
    assert!(shot["width"].as_u64().unwrap() <= 1280);
}

/// The connected profile is called what Chrome calls it, found in Chrome's own files, and
/// `hq chrome status` says so from the command line.
async fn drive_names(chat: &mut Chat, hosts: &Path) {
    // Chrome writes its list of profiles a little after it starts.
    let deadline = Instant::now() + Duration::from_secs(60);
    let profile = loop {
        let out = chat.ok(json!({ "action": "profiles" })).await;
        let first = out["profiles"][0].clone();
        if first["chrome_profile"].is_string() {
            break first;
        }
        assert!(Instant::now() < deadline, "no Chrome name: {out}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    let name = profile["chrome_profile"].as_str().unwrap().to_string();
    eprintln!(
        "Chrome calls this profile {name:?} ({})",
        profile["chrome_dir"]
    );
    assert_eq!(
        profile["label"],
        name.as_str(),
        "no name of the owner's yet"
    );
    assert_eq!(profile["chrome_dir"], "Default");
    let by_name = chat
        .ok(json!({ "action": "tabs", "profile": name.to_uppercase() }))
        .await;
    assert!(by_name["tab_count"].as_u64() > Some(0), "{by_name}");

    let status = Command::new(env!("CARGO_BIN_EXE_hq"))
        .args(["chrome", "status", "--hosts-dir"])
        .arg(hosts)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&status.stdout);
    eprintln!("--- hq chrome status ---\n{said}---");
    assert!(said.contains("Native host: registered"), "{said}");
    assert!(said.contains("Connected now (1):"), "{said}");
    assert!(said.contains(&format!("  {name}: ")), "{said}");
}

/// What an agent meets on an ordinary page, through the real extension.
async fn drive_agent_page(chat: &mut Chat, base: &str) {
    let opened = chat
        .ok(json!({ "action": "open", "url": format!("{base}/agent") }))
        .await;
    let tab = opened["tab_id"].as_i64().unwrap();
    settled().await;
    let act = |step: Value| json!({ "action": "act", "tab_id": tab, "step": step });
    let seen = chat.look(tab).await;
    assert!(seen.contains("switch \"Wifi\" (checked)"), "{seen}");
    let wifi = ref_on(&seen, "switch \"Wifi\"");
    let send = ref_on(&seen, "button \"Send\"");
    let open_dialog = ref_on(&seen, "button \"Open dialog\"");

    let kept = chat.ok(act(json!({ "kind": "check", "ref": wifi }))).await;
    assert_eq!(kept["ok"], true, "{kept}");
    assert!(chat.look(tab).await.contains("\"Wifi\" (checked)"));
    chat.ok(act(json!({ "kind": "uncheck", "ref": wifi })))
        .await;
    assert!(chat.look(tab).await.contains("\"Wifi\" (unchecked)"));
    // A shortcut reaches the page's own handler, and Enter sends the form once.
    let find = ref_on(&seen, "textbox \"Find\"");
    let keys = chat
        .ok(json!({ "action": "act_batch", "tab_id": tab, "steps": [
            { "kind": "press", "ref": find, "key": "Meta+k" },
            { "kind": "press", "ref": find, "key": "Enter" },
        ] }))
        .await;
    assert_eq!(keys["ok"], true, "{keys}");
    let after = chat.look(tab).await;
    assert!(after.contains("palette opened;form sent;"), "{after}");
    assert_eq!(after.matches("form sent").count(), 1, "{after}");
    let off = chat.ok(act(json!({ "kind": "click", "ref": send }))).await;
    assert_eq!(off["error"]["code"], "disabled", "{off}");

    let first = chat
        .ok(json!({ "action": "look", "tab_id": tab, "max_chars": 500 }))
        .await;
    let from = first["next_from"].as_u64().expect("more to read");
    let rest = chat
        .ok(json!({ "action": "look", "tab_id": tab, "from": from }))
        .await;
    let (first, rest) = (
        first["text"].as_str().unwrap(),
        rest["text"].as_str().unwrap(),
    );
    let rows = |t: &str| t.lines().filter(|l| l.contains("row number")).count();
    assert_eq!(rows(first) + rows(rest), 60, "{first}\n---\n{rest}");

    chat.ok(act(
        json!({ "kind": "click", "ref": open_dialog, "trusted": true }),
    ))
    .await;
    let shown = chat.look(tab).await;
    assert!(shown.contains("dialog \"Share\" open"), "{shown}");
    chat.ok(act(
        json!({ "kind": "click", "ref": ref_on(&shown, "button \"Done\"") }),
    ))
    .await;

    let linked = chat
        .ok(json!({ "action": "look", "tab_id": tab, "links": true }))
        .await;
    let linked = linked["text"].as_str().unwrap();
    assert!(linked.contains(&format!("-> {base}/agent/two")), "{linked}");
    let went = chat
        .ok(act(
            json!({ "kind": "click", "ref": ref_on(linked, "link \"Next page\"") }),
        ))
        .await;
    assert_eq!(went["ok"], true, "{went}");
    assert!(
        went["steps"][0]["note"]
            .as_str()
            .is_some_and(|n| n.contains("anew")),
        "{went}"
    );
    // A code from the page before names nothing here.
    let stale = chat.ok(act(json!({ "kind": "click", "ref": wifi }))).await;
    assert_eq!(stale["error"]["code"], "not_found", "{stale}");
    let back = chat.ok(act(json!({ "kind": "back" }))).await;
    assert_eq!(back["ok"], true, "{back}");
    assert!(chat.look(tab).await.contains("Agent fixture"));
}

/// Message boxes, page errors and downloads through the real extension.
async fn drive_hands_free(chat: &mut Chat, base: &str) {
    let opened = chat
        .ok(json!({ "action": "open", "url": format!("{base}/hands") }))
        .await;
    let tab = opened["tab_id"].as_i64().unwrap();
    settled().await;
    let act = |step: Value| json!({ "action": "act", "tab_id": tab, "step": step });
    let seen = chat.look(tab).await;
    let send = ref_on(&seen, "button \"Send report\"");
    let tidy = ref_on(&seen, "button \"Tidy up\"");

    // Always Cancel, and the tab goes on answering.
    let asked = chat.ok(act(json!({ "kind": "click", "ref": send }))).await;
    assert_eq!(
        asked["diff"]["pop_ups"][0]["message"], "Send the report?",
        "{asked}"
    );
    assert_eq!(asked["diff"]["pop_ups"][0]["answered"], "cancel", "{asked}");
    assert!(chat.look(tab).await.contains("sure: false"));
    // Asking for OK changes nothing, trusted and owner-approved steps included.
    for extra in [
        json!({}),
        json!({ "trusted": true }),
        json!({ "sensitive": true }),
    ] {
        let mut step = json!({ "kind": "click", "ref": tidy, "dialog": "accept" });
        step.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let held = chat.ok(act(step)).await;
        assert_eq!(held["diff"]["pop_ups"][0]["answered"], "cancel", "{held}");
        assert!(chat.look(tab).await.contains("gone: false"));
    }

    let named = chat
        .ok(act(
            json!({ "kind": "click", "ref": ref_on(&seen, "button \"Name it\"") }),
        ))
        .await;
    assert_eq!(named["diff"]["pop_ups"][0]["answered"], "cancel", "{named}");
    assert!(chat.look(tab).await.contains("named: null"));

    // A step that "worked" while the page fell over says so.
    let save = chat
        .ok(act(
            json!({ "kind": "click", "ref": ref_on(&seen, "button \"Save\"") }),
        ))
        .await;
    assert_eq!(save["diff"]["pop_ups"][0]["type"], "alert", "{save}");
    let errors = save["diff"]["page_errors"].to_string();
    assert!(
        errors.contains("save failed") && errors.contains("boom"),
        "{save}"
    );
    assert!(errors.contains("HTTP 404"), "{save}");

    // A download says where it landed.
    let got = chat
        .ok(act(
            json!({ "kind": "click", "ref": ref_on(&seen, "link \"Statement\"") }),
        ))
        .await;
    let file = if got["diff"]["downloads"].is_array() {
        got["diff"]["downloads"][0].clone()
    } else {
        let waited = chat
            .ok(json!({ "action": "wait", "tab_id": tab, "download": true }))
            .await;
        waited["downloads"][0].clone()
    };
    assert_eq!(file["state"], "complete", "{got} {file}");
    let path = file["path"].as_str().unwrap();
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        "month,total\njuly,12\n"
    );

    // A box that comes long after its step freezes the tab: loading it again clears it.
    chat.ok(act(
        json!({ "kind": "click", "ref": ref_on(&seen, "button \"Later\"") }),
    ))
    .await;
    tokio::time::sleep(Duration::from_secs(7)).await;
    let stuck = chat.call(json!({ "action": "look", "tab_id": tab })).await;
    assert!(stuck.is_err(), "the box should hold the page: {stuck:?}");
    let reloaded = chat.ok(act(json!({ "kind": "reload" }))).await;
    assert_eq!(reloaded["ok"], true, "{reloaded}");
    settled().await;
    assert!(chat.look(tab).await.contains("Hands-free fixture"));
}

/// Runs itself again with a home of its own, so nothing here reads or writes the real one.
#[tokio::test]
#[ignore = "needs node, playwright and Chromium: cargo test -p hq-cli --test browser_live -- --ignored"]
async fn a_saved_login_signs_in_to_a_real_browser_and_never_comes_back() {
    if let Some(dir) = std::env::var_os(CHILD_ENV) {
        return drive(Path::new(&dir)).await;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let config = home.join(".hq/config.yaml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(
        &config,
        format!("vault_path: {}\n", home.join("vault").display()),
    )
    .unwrap();
    // Where Playwright's browsers are, before HOME moves.
    let browsers = std::env::var_os("PLAYWRIGHT_BROWSERS_PATH").map_or_else(
        || PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cache/ms-playwright"),
        PathBuf::from,
    );
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "--nocapture"])
        .arg("a_saved_login_signs_in_to_a_real_browser_and_never_comes_back")
        .env(CHILD_ENV, dir.path())
        .env("HOME", &home)
        .env("PLAYWRIGHT_BROWSERS_PATH", browsers)
        .env("HQ_CONFIG_PATH", &config)
        .env("HQ_HOST_DIR", home.join("host"))
        .env("HQ_CHROME_BRIDGE_SOCK", home.join("bridge.sock"))
        .env("HQ_CHROME_DATA_DIR", dir.path().join("chrome-profile"))
        .env(hq_host::NO_GATE_ENV, "1")
        .status()
        .unwrap();
    assert!(status.success());
}
