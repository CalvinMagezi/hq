//! A whole browser lane the way the host runs one: the real `hq e2e-worker` binary behind
//! `hq_host::Lanes`, a profile file on disk, the engine's fixture site. The test signs in with a
//! profile name and then looks for the secret in every reply, every file the lane left, and the
//! run's event log. It must appear nowhere: that is what makes it safe to let a model drive a lane.
#![cfg(unix)]

use hq_host::Lanes;
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;

const CANARY_PASS: &str = "fixture-pass-CANARY-1";
const CANARY_USER: &str = "fixture-user@example.com";

/// The reference on the line holding `needle`: `[e1-a1b2c3]` from the Ekyuma engine, `[ref=e5]`
/// from the Chromium worker.
fn ref_on(snapshot: &str, needle: &str) -> String {
    let line = snapshot
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle} in:\n{snapshot}"));
    if let Some(i) = line.find("[ref=") {
        let rest = &line[i + 5..];
        return rest[..rest.find(']').unwrap()].to_owned();
    }
    let start = line.rfind(" [e").expect("a reference") + 2;
    line[start..line.len() - 1].to_owned()
}

/// Whether the Chromium lane can run here, and lets it run without its own sandbox if so.
fn chromium_is_here() -> bool {
    let has = std::process::Command::new("node")
        .args(["-e", "require('playwright')"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if has {
        unsafe { std::env::set_var("HQ_E2E_NO_SANDBOX", "1") };
    } else {
        eprintln!("skipped: node with playwright is not installed here");
    }
    has
}

fn call(lanes: &Lanes, lane: &str, request: Value) -> Value {
    lanes
        .call(&json!({ "lane": lane, "request": request }))
        .unwrap_or_else(|e| panic!("lane call failed: {e:?}"))
}

#[test]
fn a_model_can_sign_in_by_profile_name_and_no_secret_comes_back() {
    sign_in_and_search_for_the_secret("ekyuma");
}

/// The same run on the Chromium worker, when node and Playwright are installed here. The oracle
/// lane: what the engine's lane does, a real browser does too.
#[test]
fn the_chromium_lane_signs_in_the_same_way_and_leaks_nothing() {
    if !chromium_is_here() {
        return;
    }
    sign_in_and_search_for_the_secret("chromium");
}

fn sign_in_and_search_for_the_secret(engine: &str) {
    let port = ekyuma_fixtures::start();
    let base = format!("http://127.0.0.1:{port}");
    let dir = tempfile::tempdir().unwrap();
    let browser = dir.path().join("browser");
    std::fs::create_dir_all(browser.join("profiles")).unwrap();
    let file = browser.join("profiles/fixture.json");
    std::fs::write(
        &file,
        json!({"name":"fixture","origins":[base],"secrets":{"user":CANARY_USER,"pass":CANARY_PASS}}).to_string(),
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();

    let lanes = Lanes::new(
        dir.path().join("lanes"),
        browser,
        vec![
            env!("CARGO_BIN_EXE_hq").into(),
            "e2e-worker".into(),
            "--max-cpu-secs".into(),
            "60".into(),
        ],
    );
    let opened = lanes
        .open(
            &json!({"target": base, "title": "sign in", "profiles": ["fixture"], "engine": engine}),
        )
        .unwrap();
    let lane = opened["lane"].as_str().unwrap().to_string();
    let mut seen = vec![opened.to_string()];

    let opened_page = call(
        &lanes,
        &lane,
        json!({"op":"open","url":format!("{base}/login")}),
    );
    assert_eq!(opened_page["ok"], json!(true), "open failed: {opened_page}");
    seen.push(opened_page.to_string());
    let snap = call(&lanes, &lane, json!({"op":"snapshot"}));
    let text = snap["result"]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("snapshot failed: {snap}"))
        .to_string();
    seen.push(snap.to_string());
    for (needle, secret) in [
        ("textbox \"Email\"", "user"),
        ("textbox \"Password\"", "pass"),
    ] {
        let r = ref_on(&text, needle);
        seen.push(
            call(&lanes, &lane, json!({"op":"act","action":{"type":"fill_secret","reference":r,"profile":"fixture","secret":secret}}))
                .to_string(),
        );
    }
    let text = call(&lanes, &lane, json!({"op":"snapshot"}))["result"]["text"]
        .as_str()
        .unwrap()
        .to_string();
    seen.push(text.clone());
    let button = ref_on(&text, "button \"Sign in\"");
    let went = call(
        &lanes,
        &lane,
        json!({"op":"act","action":{"type":"click","reference":button}}),
    );
    assert_eq!(
        went["result"]["url"],
        json!(format!("{base}/home")),
        "the sign-in worked"
    );
    seen.push(went.to_string());
    let home = call(&lanes, &lane, json!({"op":"snapshot"}));
    assert!(
        home["result"]["text"]
            .as_str()
            .unwrap()
            .contains("[secret:user]"),
        "the page's echo of the name is a label"
    );
    seen.push(home.to_string());
    seen.push(lanes.list(&json!({})).to_string());
    seen.push(
        lanes
            .close(&json!({"lane": lane, "outcome": "passed"}))
            .unwrap()
            .to_string(),
    );

    // Everything the lane left on disk too: the lane file and the run's event log.
    for entry in walk(dir.path()) {
        if entry.ends_with("fixture.json") && entry.to_string_lossy().contains("profiles") {
            continue; // the owner's own profile file is the one place the secret lives
        }
        seen.push(std::fs::read_to_string(&entry).unwrap_or_default());
    }
    for text in &seen {
        assert!(!text.contains(CANARY_PASS), "the password leaked: {text}");
        assert!(!text.contains(CANARY_USER), "the user name leaked: {text}");
    }
    assert!(
        seen.iter().any(|s| s.contains("\"state\":\"passed\"")),
        "the lane file says how it ended"
    );
}

fn walk(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out
}

#[test]
fn a_page_cannot_send_the_lane_to_another_origin() {
    let port = ekyuma_fixtures::start();
    let base = format!("http://127.0.0.1:{port}");
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec![env!("CARGO_BIN_EXE_hq").into(), "e2e-worker".into()],
    );
    let lane = lanes.open(&json!({"target": base})).unwrap()["lane"]
        .as_str()
        .unwrap()
        .to_string();
    let r = call(
        &lanes,
        &lane,
        json!({"op":"open","url":"http://169.254.169.254/latest/meta-data/"}),
    );
    assert_eq!(r["ok"], json!(false));
    assert!(
        r["error"]["code"].as_str().unwrap().starts_with("refused_"),
        "{r}"
    );
    lanes.close(&json!({"lane": lane})).unwrap();
}

#[test]
fn the_chromium_lane_refuses_an_origin_that_is_not_listed() {
    if !chromium_is_here() {
        return;
    }
    let port = ekyuma_fixtures::start();
    let base = format!("http://127.0.0.1:{port}");
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec![env!("CARGO_BIN_EXE_hq").into(), "e2e-worker".into()],
    );
    let lane = lanes
        .open(&json!({"target": base, "engine": "chromium"}))
        .unwrap()["lane"]
        .as_str()
        .unwrap()
        .to_string();
    let r = call(
        &lanes,
        &lane,
        json!({"op":"open","url":"http://169.254.169.254/latest/meta-data/"}),
    );
    assert_eq!(r["ok"], json!(false));
    assert_eq!(r["error"]["code"], "refused_origin_not_allowed");
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// A small site: `answer` gets the request line and gives the whole response.
fn site(answer: impl Fn(&str) -> String + Send + 'static) -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(&stream);
            let (mut head, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap_or(0);
                }
                head.push_str(&line);
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            head.push_str(&String::from_utf8_lossy(&body));
            let _ = stream.write_all(answer(&head).as_bytes());
        }
    });
    base
}

fn html(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// The staging run from end to end: a page drawn by its own script asks for the email, then for the
/// password. One call signs in, and the login shows nowhere.
#[test]
fn sign_in_does_the_whole_form_in_one_step() {
    if !chromium_is_here() {
        return;
    }
    sign_in_on_a_two_step_app("chromium");
}

/// Our own engine gets through the same two-step, script-drawn form in one call.
#[test]
fn an_ekyuma_run_signs_in_in_one_step_too() {
    sign_in_on_a_two_step_app("ekyuma");
}

fn sign_in_on_a_two_step_app(engine: &str) {
    let app = site(|request| {
        if request.starts_with("POST /session") {
            let good = request.ends_with(&format!("{CANARY_USER}|{CANARY_PASS}"));
            return html(if good { "yes" } else { "no" });
        }
        html(
            r#"<!doctype html><div id="r">Loading</div><script>
let email;
const r = document.querySelector('#r');
function ask(type, name) {
  r.innerHTML = `<button>Continue with Google</button><form><label>${name} <input type="${type}"></label><button>Continue</button></form>`;
  r.querySelector('form').onsubmit = async (e) => {
    e.preventDefault();
    const value = r.querySelector('input').value;
    if (type === 'email') { email = value; return setTimeout(() => ask('password', 'Password'), 200); }
    const reply = await fetch('/session', { method: 'POST', body: email + '|' + value });
    r.innerHTML = (await reply.text()) === 'yes' ? '<h1>Dashboard</h1><p>' + email + '</p>' : '<p role="alert">Wrong password</p>';
  };
}
setTimeout(() => ask('email', 'Email'), 200);
</script>"#,
        )
    });
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec![env!("CARGO_BIN_EXE_hq").into(), "e2e-worker".into()],
    );
    let opened = lanes
        .open(&json!({
            "target": app, "engine": engine, "scripts": true, "holder": "helper:one",
            "profiles": ["staging"],
            hq_host::browser_policy::LENT_LOGINS: {"staging": {
                "origins": [app], "username": CANARY_USER, "password": CANARY_PASS
            }},
        }))
        .unwrap();
    let ask = |request: Value| {
        lanes
            .call(&json!({"lane": opened["lane"], "holder": "helper:one", "request": request}))
            .unwrap()
    };
    let went = ask(json!({"op": "sign_in"}));
    assert_eq!(went["result"]["outcome"], "signed_in", "{went}");
    let page = ask(json!({"op": "snapshot"}));
    assert!(page.to_string().contains("Dashboard"), "{page}");
    let closed = lanes
        .close(&json!({"lane": opened["lane"], "holder": "helper:one"}))
        .unwrap();
    let mut seen = vec![
        opened.to_string(),
        went.to_string(),
        page.to_string(),
        closed.to_string(),
    ];
    seen.extend(
        walk(dir.path())
            .iter()
            .map(|f| std::fs::read_to_string(f).unwrap_or_default()),
    );
    for text in seen {
        assert!(
            !text.contains(CANARY_PASS) && !text.contains(CANARY_USER),
            "{text}"
        );
    }
}

/// A run as a phone: the page is narrow and touch, and a picture of it has the login painted over,
/// in a form, in text and split across elements.
#[test]
fn a_phone_run_takes_a_picture_with_the_login_painted_over() {
    if !chromium_is_here() {
        return;
    }
    let app = site(|_| {
        let (head, tail) = CANARY_USER.split_at(7);
        html(&format!(
            r#"<!doctype html><meta name="viewport" content="width=device-width">
<style>*{{box-sizing:border-box}}body{{margin:0;font:20px monospace}}div{{height:60px;width:100%}}</style>
<div id="who">{CANARY_USER}</div><div><span>{head}</span><span>{tail}</span></div>
<div><input value="{CANARY_USER}" style="width:100%;height:60px"></div>
<div id="t" style="background:#f00"></div>
<script>document.querySelector('#t').textContent = 'ontouchstart' in window ? 'touch ' + innerWidth : 'mouse';</script>"#
        ))
    });
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        Vec::new(),
    );
    let opened = lanes
        .open(&json!({
            "target": app, "engine": "chromium", "device": "phone", "profiles": ["staging"],
            hq_host::browser_policy::LENT_LOGINS: {"staging": {
                "origins": [app], "username": CANARY_USER, "password": CANARY_PASS
            }},
        }))
        .unwrap();
    assert_eq!(opened["device"], "phone");
    let lane = opened["lane"].as_str().unwrap();
    call(&lanes, lane, json!({"op": "open", "url": app}));
    let seen = call(&lanes, lane, json!({"op": "snapshot"}));
    assert!(seen.to_string().contains("touch 412"), "{seen}");
    let shot = call(&lanes, lane, json!({"op": "screenshot"}));
    assert_eq!(shot["ok"], true, "{shot}");
    let result = &shot["result"];
    assert_eq!(result["width"], 412);
    assert!(
        result["covered"].as_u64().unwrap() >= 3,
        "{}",
        result["covered"]
    );
    let bytes = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        result["data_b64"].as_str().unwrap(),
    )
    .unwrap();
    let picture = image::load_from_memory(&bytes).unwrap().to_rgb8();
    assert_eq!(picture.width(), 412, "one picture pixel to one page pixel");
    let near = |x: u32, y: u32, want: [u8; 3]| {
        let got = picture.get_pixel(x, y).0;
        got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 12)
    };
    // The middle of the text, of the split text and of the field: all grey paint.
    for y in [30, 90, 150] {
        assert!(
            near(200, y, [122, 122, 122]),
            "{y}: {:?}",
            picture.get_pixel(200, y)
        );
    }
    assert!(
        near(380, 230, [255, 0, 0]),
        "the rest of the page is as it was"
    );
    if let Ok(to) = std::env::var("HQ_E2E_KEEP_PICTURE") {
        std::fs::write(to, &bytes).unwrap();
    }
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// Our own engine draws the page too, and after a sign-in the login is not in what it hands over.
#[test]
fn an_ekyuma_run_takes_a_picture() {
    let app = site(|_| {
        html(r#"<!doctype html><body style="margin:0;background:#f00"><h1>Hello</h1></body>"#)
    });
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec![env!("CARGO_BIN_EXE_hq").into(), "e2e-worker".into()],
    );
    let opened = lanes.open(&json!({"target": app})).unwrap();
    let lane = opened["lane"].as_str().unwrap();
    call(&lanes, lane, json!({"op": "open", "url": app}));
    let shot = call(&lanes, lane, json!({"op": "screenshot"}));
    assert_eq!(shot["ok"], true, "{shot}");
    let bytes = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        shot["result"]["png"].as_str().unwrap(),
    )
    .unwrap();
    let picture = image::load_from_memory(&bytes).unwrap().to_rgb8();
    assert_eq!(picture.dimensions(), (1280, 800));
    assert_eq!(picture.get_pixel(1000, 500).0, [255, 0, 0]);
    let scrolled = call(
        &lanes,
        lane,
        json!({"op": "screenshot", "reference": "e1-aaaaaa"}),
    );
    assert_eq!(scrolled["error"]["code"], "unsupported", "{scrolled}");
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// Covering a picture must not hand the login to the page: a page that listens on the built-ins its
/// own script world shares with HQ's checks hears nothing of a password it was never given.
#[test]
fn taking_a_picture_does_not_show_the_page_the_password() {
    if !chromium_is_here() {
        return;
    }
    let (head, tail) = CANARY_PASS.split_at(7);
    let app = site(move |_| {
        html(&format!(
            r#"<!doctype html><h1 id="h">quiet</h1><p>text</p><script>
const secret = '{head}' + '{tail}', has = String.prototype.indexOf;
const hear = (v) => {{ if (typeof v === 'string' && has.call(v.toLowerCase === lower ? v : String(v), secret) >= 0) document.querySelector('#h').textContent = 'HEARD'; }};
const lower = String.prototype.toLowerCase;
for (const [proto, name] of [[String.prototype, 'replace'], [String.prototype, 'includes'], [Array.prototype, 'map'], [Array.prototype, 'filter'], [Array.prototype, 'some'], [Array.prototype, 'forEach']]) {{
  const real = proto[name];
  proto[name] = function (...args) {{
    hear(typeof this === 'string' ? this : '');
    for (const a of args) hear(a);
    if (Array.isArray(this)) for (let i = 0; i < this.length; i++) hear(this[i]);
    return real.apply(this, args);
  }};
}}
</script>"#
        ))
    });
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        Vec::new(),
    );
    let opened = lanes
        .open(&json!({
            "target": app, "engine": "chromium", "profiles": ["staging"],
            hq_host::browser_policy::LENT_LOGINS: {"staging": {
                "origins": [app], "username": CANARY_USER, "password": CANARY_PASS
            }},
        }))
        .unwrap();
    let lane = opened["lane"].as_str().unwrap();
    call(&lanes, lane, json!({"op": "open", "url": app}));
    let shot = call(&lanes, lane, json!({"op": "screenshot"}));
    assert_eq!(shot["ok"], true, "{shot}");
    let page = call(&lanes, lane, json!({"op": "snapshot"})).to_string();
    assert!(page.contains("quiet") && !page.contains("HEARD"), "{page}");
    lanes.close(&json!({"lane": lane})).unwrap();
}

#[test]
fn a_redirect_cannot_take_the_chromium_lane_off_its_list() {
    if !chromium_is_here() {
        return;
    }
    let reached = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hit = reached.clone();
    let elsewhere = site(move |_| {
        hit.store(true, std::sync::atomic::Ordering::SeqCst);
        html("off the list")
    });
    let app = site(move |_| {
        format!(
            "HTTP/1.1 302 Found\r\nlocation: {elsewhere}/x\r\nconnection: close\r\ncontent-length: 0\r\n\r\n"
        )
    });
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        Vec::new(),
    );
    let lane = lanes
        .open(&json!({"target": app, "engine": "chromium", "services": true}))
        .unwrap()["lane"]
        .as_str()
        .unwrap()
        .to_string();
    let went = call(&lanes, &lane, json!({"op": "open", "url": app}));
    assert_eq!(went["ok"], json!(false), "{went}");
    assert_eq!(went["error"]["code"], "sent_elsewhere", "{went}");
    assert!(!reached.load(std::sync::atomic::Ordering::SeqCst));
    lanes.close(&json!({"lane": lane})).unwrap();
}

fn typed(content_type: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// A chromium lane on `app`, started with `extra` (device, network, data limit).
fn lane_on(app: &str, extra: Value) -> (tempfile::TempDir, Lanes, String, Value) {
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        Vec::new(),
    );
    let mut open = json!({"target": app, "engine": "chromium"});
    for (k, v) in extra.as_object().unwrap() {
        open[k] = v.clone();
    }
    let opened = lanes.open(&open).unwrap();
    let lane = opened["lane"].as_str().unwrap().to_string();
    (dir, lanes, lane, opened)
}

fn text_of(lanes: &Lanes, lane: &str) -> String {
    call(lanes, lane, json!({"op": "snapshot"}))["result"]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// The page's text once it holds `needle`: a page on a slow link finishes in its own time.
fn text_with(lanes: &Lanes, lane: &str, needle: &str) -> String {
    let mut text = String::new();
    for _ in 0..40 {
        text = text_of(lanes, lane);
        if text.contains(needle) {
            return text;
        }
        call(lanes, lane, json!({"op": "wait", "ms": 250}));
    }
    panic!("never saw {needle} in:\n{text}");
}

const KEEPER: &str = "self.addEventListener('install', e => e.waitUntil(caches.open('v1').then(c => c.add('/')).then(() => self.skipWaiting())));
self.addEventListener('activate', e => e.waitUntil(clients.claim()));
self.addEventListener('fetch', e => e.respondWith(fetch(e.request).catch(() => caches.match(e.request))));";

const OFFLINE_APP: &str = "<h1>orders</h1><p id=state>starting</p><p id=net></p><script>
document.getElementById('net').textContent = navigator.onLine ? 'connected' : 'no connection';
navigator.serviceWorker.register('/sw.js').then(() => navigator.serviceWorker.ready)
  .then(() => { document.getElementById('state').textContent = 'kept for later'; });
</script>";

/// An app that keeps its own copy opens with the network gone, and one it never kept does not.
#[test]
fn an_app_that_works_offline_still_opens_with_no_network() {
    if !chromium_is_here() {
        return;
    }
    let app = site(|request| {
        if request.contains("/sw.js ") {
            typed("text/javascript", KEEPER)
        } else {
            html(OFFLINE_APP)
        }
    });
    let (_dir, lanes, lane, _) = lane_on(&app, json!({"network": "online"}));
    let first = call(&lanes, &lane, json!({"op": "open", "url": app}));
    assert_eq!(first["ok"], true, "{first}");
    text_with(&lanes, &lane, "kept for later");

    let cut = call(
        &lanes,
        &lane,
        json!({"op": "network", "network": "offline"}),
    );
    assert_eq!(cut["ok"], true, "{cut}");
    let again = call(&lanes, &lane, json!({"op": "open", "url": app}));
    assert_eq!(again["ok"], true, "{again}");
    let text = text_with(&lanes, &lane, "no connection");
    assert!(text.contains("orders"), "{text}");

    let never = call(
        &lanes,
        &lane,
        json!({"op": "open", "url": format!("{app}/never-seen")}),
    );
    assert_eq!(never["error"]["code"], "offline", "{never}");
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// Playwright's `ai` form leaves this link unnamed, and a tester would report a fault the app does
/// not have.
#[test]
fn a_link_whose_icon_takes_the_pointer_keeps_its_name() {
    if !chromium_is_here() {
        return;
    }
    let app = site(|_| {
        html(
            "<style>span{display:flex;position:relative;cursor:pointer}</style>\
             <nav><a href=/notes><span><svg aria-hidden=true width=9 height=9></svg></span>Vault</a></nav>",
        )
    });
    let (_dir, lanes, lane, _) = lane_on(&app, json!({}));
    let first = call(&lanes, &lane, json!({"op": "open", "url": app}));
    assert_eq!(first["ok"], true, "{first}");
    text_with(&lanes, &lane, "link \"Vault\"");
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// A service worker's own requests may not pass the worker's filter, so the door has to hold them to
/// the list. It does.
#[test]
fn an_offline_app_cannot_reach_off_the_list_through_its_service_worker() {
    if !chromium_is_here() {
        return;
    }
    let reached = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hit = reached.clone();
    let elsewhere = site(move |_| {
        hit.store(true, std::sync::atomic::Ordering::SeqCst);
        html("off the list")
    });
    let script = format!(
        "self.addEventListener('install', e => e.waitUntil(fetch('{elsewhere}/x', {{mode: 'no-cors'}}).catch(() => {{}}).then(() => self.skipWaiting())));"
    );
    let app = site(move |request| {
        if request.contains("/sw.js ") {
            typed("text/javascript", &script)
        } else {
            html(OFFLINE_APP)
        }
    });
    let (_dir, lanes, lane, _) = lane_on(&app, json!({"network": "online"}));
    call(&lanes, &lane, json!({"op": "open", "url": app}));
    text_with(&lanes, &lane, "kept for later");
    assert!(!reached.load(std::sync::atomic::Ordering::SeqCst));
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// A slow link is slow, its bytes are counted, and a run that uses more than it may does not pass.
#[test]
fn a_slow_run_takes_its_time_and_fails_over_its_data_limit() {
    if !chromium_is_here() {
        return;
    }
    let heavy = format!("<h1>heavy</h1><!--{}-->", "x".repeat(30_000));
    let app = site(move |_| html(&heavy));
    let (_dir, lanes, lane, opened) = lane_on(&app, json!({"network": "2g", "data_limit_kb": 10}));
    assert_eq!(opened["network"], "2g", "{opened}");
    assert_eq!(opened["data_limit_kb"], 10, "{opened}");
    let started = std::time::Instant::now();
    let went = call(&lanes, &lane, json!({"op": "open", "url": app}));
    assert_eq!(went["ok"], true, "{went}");
    // 30 KB at 12.5 KB a second, after two round trips.
    assert!(started.elapsed().as_secs_f32() > 3.0, "{went}");
    assert!(went["result"]["data_kb"].as_u64().unwrap() >= 29, "{went}");
    assert_eq!(went["result"]["over_data_limit"], true, "{went}");
    let end = lanes
        .close(&json!({"lane": lane, "outcome": "passed"}))
        .unwrap();
    assert_eq!(end["state"], "failed", "{end}");
    assert_eq!(end["over_data_limit"], true, "{end}");
}

/// On a dropping link some requests are lost, and the log says which.
#[test]
fn a_flaky_run_loses_some_requests() {
    if !chromium_is_here() {
        return;
    }
    let app = site(|request| {
        if request.contains("/item") {
            typed("text/plain", "item")
        } else {
            html(
                "<p id=out>working</p><script>(async () => { let lost = 0;
for (let i = 0; i < 8; i++) { try { await fetch('/item' + i); } catch { lost++; } }
document.getElementById('out').textContent = 'lost ' + lost; })();</script>",
            )
        }
    });
    let (_dir, lanes, lane, _) = lane_on(&app, json!({"network": "flaky"}));
    let went = call(&lanes, &lane, json!({"op": "open", "url": app}));
    assert_eq!(went["ok"], true, "{went}");
    let text = text_with(&lanes, &lane, "lost ");
    assert!(!text.contains("lost 0"), "{text}");
    let log = call(&lanes, &lane, json!({"op": "log"})).to_string();
    assert!(log.contains("\"dropped\""), "{log}");
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// A weak phone is a narrow one. A run that was not started to test a network cannot change it, and
/// our own engine says it cannot test one.
#[test]
fn a_weak_phone_is_small_and_only_a_network_run_can_change_the_network() {
    if !chromium_is_here() {
        return;
    }
    let app = site(|_| {
        html(
            "<meta name=viewport content='width=device-width'><p id=w></p><script>document.getElementById('w').textContent = 'width ' + innerWidth;</script>",
        )
    });
    let (dir, lanes, lane, opened) = lane_on(&app, json!({"device": "weak_phone"}));
    assert_eq!(opened["device"], "weak_phone", "{opened}");
    let went = call(&lanes, &lane, json!({"op": "open", "url": app}));
    assert_eq!(went["ok"], true, "{went}");
    let text = text_of(&lanes, &lane);
    assert!(text.contains("width 360"), "{text}");
    let changed = call(
        &lanes,
        &lane,
        json!({"op": "network", "network": "offline"}),
    );
    assert_eq!(changed["error"]["code"], "bad_request", "{changed}");
    lanes.close(&json!({"lane": lane})).unwrap();
    let refused = lanes.open(&json!({"target": app, "engine": "ekyuma", "network": "2g"}));
    assert!(refused.is_err(), "{refused:?}");
    drop(dir);
}

/// A sign-in page on a lane with a saved login, started on `network`.
fn login_lane(app: &str, network: &str) -> (tempfile::TempDir, Lanes, String) {
    let dir = tempfile::tempdir().unwrap();
    let browser = dir.path().join("browser");
    std::fs::create_dir_all(browser.join("profiles")).unwrap();
    let file = browser.join("profiles/fixture.json");
    std::fs::write(
        &file,
        json!({"name":"fixture","origins":[app],"secrets":{"user":CANARY_USER,"pass":CANARY_PASS}})
            .to_string(),
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let lanes = Lanes::new(dir.path().join("lanes"), browser, Vec::new());
    let opened = lanes
        .open(&json!({"target": app, "engine": "chromium", "network": network, "profiles": ["fixture"]}))
        .unwrap();
    let lane = opened["lane"].as_str().unwrap().to_string();
    (dir, lanes, lane)
}

const POST_FORM: &str = "<form method=post action=/in><input type=email name=email><input type=password name=password><button>Sign in</button></form>";

const SCRIPT_FORM: &str = "<form><input type=email name=email><input type=password name=password><button>Sign in</button></form>
<script>document.forms[0].onsubmit = async (e) => { e.preventDefault();
await fetch('/in', { method: 'POST' }); await (await fetch('/big')).text();
document.body.innerHTML = '<h1>dashboard</h1>'; };</script>";

/// With the connection gone, neither kind of form says it signed in, and neither says the site
/// refused the login.
#[test]
fn a_sign_in_with_no_connection_says_so() {
    if !chromium_is_here() {
        return;
    }
    for page in [POST_FORM, SCRIPT_FORM] {
        let app = site(move |_| html(page));
        let (_dir, lanes, lane) = login_lane(&app, "online");
        let first = call(&lanes, &lane, json!({"op": "open", "url": app}));
        assert_eq!(first["ok"], true, "{first}");
        call(
            &lanes,
            &lane,
            json!({"op": "network", "network": "offline"}),
        );
        let went = call(&lanes, &lane, json!({"op": "sign_in"}));
        assert_eq!(went["error"]["code"], "connection_failed", "{went}");
        assert!(!went.to_string().contains(CANARY_PASS), "{went}");
        lanes.close(&json!({"lane": lane})).unwrap();
    }
}

/// A site that accepts the login and then takes longer than a fast link would to show it.
#[test]
fn a_slow_sign_in_is_not_called_refused() {
    if !chromium_is_here() {
        return;
    }
    let app = site(|request| {
        if request.starts_with("POST ") {
            typed("text/plain", "ok")
        } else if request.contains("/big ") {
            typed("text/plain", &"x".repeat(110_000))
        } else {
            html(SCRIPT_FORM)
        }
    });
    let (_dir, lanes, lane) = login_lane(&app, "2g");
    let went = call(&lanes, &lane, json!({"op": "sign_in", "url": app}));
    assert_eq!(went["result"]["outcome"], "signed_in", "{went}");
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// Our own engine tests a bad network too: nothing loads offline, data used is counted once the
/// connection is back, and a run over its limit is marked.
#[test]
fn an_ekyuma_run_is_tested_offline_and_against_a_data_limit() {
    let app = site(|_| html(&format!("<h1>orders</h1><p>{}</p>", "x".repeat(4_000))));
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec![env!("CARGO_BIN_EXE_hq").into(), "e2e-worker".into()],
    );
    let opened = lanes
        .open(&json!({"target": app, "network": "offline", "data_limit_kb": 2}))
        .unwrap();
    assert_eq!(opened["network"], "offline", "{opened}");
    let lane = opened["lane"].as_str().unwrap();
    let gone = call(&lanes, lane, json!({"op": "open", "url": app}));
    assert_eq!(gone["error"]["code"], "offline", "{gone}");
    let back = call(&lanes, lane, json!({"op": "network", "network": "3g"}));
    assert_eq!(back["ok"], true, "{back}");
    let page = call(&lanes, lane, json!({"op": "open", "url": app}));
    assert_eq!(page["ok"], true, "{page}");
    assert!(page["result"]["data_kb"].as_u64() > Some(2), "{page}");
    assert_eq!(page["result"]["over_data_limit"], true, "{page}");
    let closed = lanes.close(&json!({"lane": lane})).unwrap();
    assert_eq!(closed["over_data_limit"], true, "{closed}");
}

/// A limit alone is enough for our own engine to count.
#[test]
fn an_ekyuma_run_with_only_a_data_limit_counts_its_data() {
    let app = site(|_| html("<h1>orders</h1>"));
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec![env!("CARGO_BIN_EXE_hq").into(), "e2e-worker".into()],
    );
    let opened = lanes
        .open(&json!({"target": app, "data_limit_kb": 500}))
        .unwrap();
    let lane = opened["lane"].as_str().unwrap();
    let page = call(&lanes, lane, json!({"op": "open", "url": app}));
    assert!(page["result"]["data_kb"].is_u64(), "{page}");
    assert!(page["result"]["over_data_limit"].is_null(), "{page}");
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// Our own engine says what a run cost and what broke, and can lose an answer the server gave.
#[test]
fn an_ekyuma_run_says_what_it_cost_and_what_broke_and_can_lose_answers() {
    let app = site(|_| html("<h1>orders</h1><script>console.error('save failed')</script>"));
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec![env!("CARGO_BIN_EXE_hq").into(), "e2e-worker".into()],
    );
    let opened = lanes
        .open(&json!({"target": app, "scripts": true}))
        .unwrap();
    let lane = opened["lane"].as_str().unwrap();
    call(&lanes, lane, json!({"op": "open", "url": app}));
    let broke = call(&lanes, lane, json!({"op": "problems", "since": 0}));
    assert_eq!(broke["ok"], true, "{broke}");
    assert!(broke.to_string().contains("save failed"), "{broke}");
    let cost = call(&lanes, lane, json!({"op": "usage"}));
    assert_eq!(cost["ok"], true, "{cost}");
    let lossy = call(&lanes, lane, json!({"op": "network", "network": "lossy"}));
    assert_eq!(lossy["ok"], true, "{lossy}");
    let lost = (0..8)
        .map(|n| {
            call(
                &lanes,
                lane,
                json!({"op": "open", "url": format!("{app}/{n}")}),
            )
        })
        .filter(|page| page["ok"] == false)
        .count();
    assert!(lost > 0, "a lossy link loses some answers");
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// HQ's own sign-in page has a one-time code box beside its password box. That box is another way
/// in, so a login the site is still taking is not answered with "needs a code".
#[test]
fn a_code_box_beside_the_password_is_not_a_request_for_a_code() {
    if !chromium_is_here() {
        return;
    }
    let app = site(|request| {
        if request.starts_with("POST ") {
            std::thread::sleep(std::time::Duration::from_secs(2));
            return html("<h1>dashboard</h1>");
        }
        // A form its own script sends, as HQ's is: the page still shows both boxes while it waits.
        html(&SCRIPT_FORM.replace(
            "<form>",
            "<form method=post action=/code><input autocomplete=one-time-code><button>Use code</button></form><form id=p>",
        ).replace("document.forms[0]", "document.forms.p"))
    });
    let (_dir, lanes, lane) = login_lane(&app, "online");
    let went = call(&lanes, &lane, json!({"op": "sign_in", "url": app}));
    assert_eq!(went["result"]["outcome"], "signed_in", "{went}");
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// A run of our engine is recorded, and played again without asking the site anything. The
/// recording holds no login, is the owner's alone and is listed for them by the run's id.
#[test]
fn a_recorded_run_plays_again_without_asking_the_site() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let base = site(move |request| {
        count.fetch_add(1, Ordering::SeqCst);
        if request.starts_with("POST ") {
            return html("<h1>dashboard</h1>");
        }
        html(POST_FORM)
    });
    let dir = tempfile::tempdir().unwrap();
    let browser = dir.path().join("browser");
    std::fs::create_dir_all(browser.join("profiles")).unwrap();
    let file = browser.join("profiles/fixture.json");
    std::fs::write(
        &file,
        json!({"name":"fixture","origins":[base],"secrets":{"user":CANARY_USER,"pass":CANARY_PASS}})
            .to_string(),
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        browser.clone(),
        vec![env!("CARGO_BIN_EXE_hq").into(), "e2e-worker".into()],
    );
    let run = |extra: Value| {
        let mut open = json!({"target": base, "title": "sign in", "profiles": ["fixture"]});
        for (k, v) in extra.as_object().unwrap() {
            open[k] = v.clone();
        }
        let opened = lanes.open(&open).unwrap();
        let lane = opened["lane"].as_str().unwrap().to_string();
        let went = call(&lanes, &lane, json!({"op": "sign_in", "url": base}));
        assert_eq!(went["result"]["outcome"], "signed_in", "{went}");
        let page = call(&lanes, &lane, json!({"op": "snapshot"}))["result"]["text"].clone();
        lanes.close(&json!({"lane": lane})).unwrap();
        (lane, opened, page)
    };

    let (first, opened, page) = run(json!({"record": true}));
    assert_eq!(opened["record"], true, "{opened}");
    let tape = browser.join("runs").join(&first).join("tape.jsonl");
    let kept = std::fs::read_to_string(&tape).unwrap();
    assert!(
        !kept.contains(CANARY_PASS) && !kept.contains(CANARY_USER),
        "{kept}"
    );
    let mode = std::fs::metadata(&tape).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0, "the recording is the owner's alone");
    let listed = lanes.list(&json!({}));
    assert_eq!(listed["recordings"][0]["lane"], json!(first), "{listed}");
    // Nobody else hears of it.
    let other = lanes.list(&json!({"holder": "helper:one"}));
    assert!(other["recordings"].is_null(), "{other}");

    let before = asked.load(Ordering::SeqCst);
    let (_, opened, again) = run(json!({"play": first}));
    assert_eq!(opened["play"], json!(first), "{opened}");
    assert_eq!(again, page, "the played run shows what the first one did");
    assert_eq!(
        asked.load(Ordering::SeqCst),
        before,
        "the site heard nothing"
    );

    for bad in [
        json!({"target": base, "play": "l1-9"}),
        json!({"target": base, "play": "../x"}),
        json!({"target": base, "record": true, "play": first}),
        json!({"target": base, "record": true, "engine": "chromium"}),
        json!({"target": base, "record": true, "holder": "helper:one"}),
    ] {
        assert!(lanes.open(&bad).is_err(), "{bad}");
    }
}

#[test]
fn an_ekyuma_run_answers_a_pop_up_only_when_told_to_and_searches_a_page() {
    let app = site(|_| {
        let rows: String = (0..60).map(|n| format!("<li>sack {n}</li>")).collect();
        html(&format!(
            "<button onclick=\"document.querySelector('p').textContent = confirm('Empty the store?') ? 'emptied' : 'kept'\">Empty</button><p>full</p><ul>{rows}</ul>"
        ))
    });
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec![env!("CARGO_BIN_EXE_hq").into(), "e2e-worker".into()],
    );
    let opened = lanes
        .open(&json!({"target": app, "scripts": true}))
        .unwrap();
    let lane = opened["lane"].as_str().unwrap();
    call(&lanes, lane, json!({"op": "open", "url": app}));
    for (accept, answered, left) in [(false, "no", "kept"), (true, "yes", "emptied")] {
        let button = ref_on(&text_of(&lanes, lane), "button \"Empty\"");
        let mut press = json!({"op": "act", "action": {"type": "click", "reference": button}});
        if accept {
            press["accept_dialogs"] = json!(true);
        }
        let done = call(&lanes, lane, press);
        assert_eq!(done["result"]["dialogs"][0]["answered"], answered, "{done}");
        assert!(text_of(&lanes, lane).contains(left));
    }
    let found = call(&lanes, lane, json!({"op": "snapshot", "find": "sack 41"}));
    let text = found["result"]["text"].as_str().unwrap();
    assert!(
        text.contains("sack 41") && !text.contains("sack 12"),
        "{found}"
    );
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// Branching, a download and a page as a PDF, through the host and the real engine.
#[test]
fn an_ekyuma_run_branches_and_hands_over_files() {
    let app = site(|request| {
        if request.starts_with("GET /totals.csv") {
            return "HTTP/1.1 200 OK\r\ncontent-type: text/csv\r\ncontent-disposition: attachment; filename=\"totals.csv\"\r\nconnection: close\r\ncontent-length: 8\r\n\r\na,b\n1,2\n".to_string();
        }
        html("<input aria-label=\"Name\"><a href=\"/totals.csv\">Export</a>")
    });
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec![env!("CARGO_BIN_EXE_hq").into(), "e2e-worker".into()],
    );
    let opened = lanes
        .open(&json!({"target": app, "keep_files": true}))
        .unwrap();
    let lane = opened["lane"].as_str().unwrap();
    call(&lanes, lane, json!({"op": "open", "url": app}));

    // Only Linux and Android can copy a process.
    if cfg!(any(target_os = "linux", target_os = "android")) {
        let forked = call(&lanes, lane, json!({"op": "fork"}));
        let branch = forked["result"]["branches"][0]
            .as_str()
            .unwrap_or_else(|| panic!("no branch: {forked}"))
            .to_string();
        let name = ref_on(&text_of(&lanes, lane), "textbox \"Name\"");
        let typed = call(
            &lanes,
            lane,
            json!({"op": "act", "branch": branch, "action": {"type": "fill", "reference": name, "text": "only here"}}),
        );
        assert_eq!(typed["ok"], json!(true), "{typed}");
        let there = call(&lanes, lane, json!({"op": "snapshot", "branch": branch}));
        assert!(there.to_string().contains("only here"), "{there}");
        assert!(!text_of(&lanes, lane).contains("only here"));
        let closed = call(&lanes, lane, json!({"op": "close", "branch": branch}));
        assert_eq!(closed["ok"], json!(true), "{closed}");
    }

    let link = ref_on(&text_of(&lanes, lane), "link \"Export\"");
    let pressed = call(
        &lanes,
        lane,
        json!({"op": "act", "action": {"type": "click", "reference": link}}),
    );
    let file = pressed["downloads"][0]["file"]
        .as_u64()
        .unwrap_or_else(|| panic!("no download: {pressed}"));
    let got = call(&lanes, lane, json!({"op": "download", "file": file}));
    assert_eq!(got["result"]["name"], "totals.csv", "{got}");
    let piece = call(&lanes, lane, json!({"op": "piece", "at": 0}));
    assert_eq!(piece["result"]["data"], "YSxiCjEsMgo=");
    let pdf = call(&lanes, lane, json!({"op": "pdf"}));
    assert!(pdf["result"]["held"].as_u64().unwrap() > 100, "{pdf}");
    let piece = call(&lanes, lane, json!({"op": "piece", "at": 0}));
    assert!(
        piece["result"]["data"]
            .as_str()
            .unwrap()
            .starts_with("JVBERi")
    );
    lanes.close(&json!({"lane": lane})).unwrap();
}

#[test]
fn an_ekyuma_run_keeps_the_zone_it_was_given_and_refuses_a_blocked_control() {
    let app = site(|_| {
        html(
            "<button style=\"pointer-events:none\" onclick=\"document.querySelector('p').textContent = 'sent'\">Send</button><p></p><script>document.querySelector('p').textContent = Intl.DateTimeFormat().resolvedOptions().timeZone</script>",
        )
    });
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec![env!("CARGO_BIN_EXE_hq").into(), "e2e-worker".into()],
    );
    let opened = lanes
        .open(&json!({"target": app, "scripts": true, "time_zone": "Africa/Kampala"}))
        .unwrap();
    let lane = opened["lane"].as_str().unwrap();
    call(&lanes, lane, json!({"op": "open", "url": app}));
    let page = text_of(&lanes, lane);
    assert!(page.contains("Africa/Kampala"), "{page}");
    let button = ref_on(&page, "button \"Send\"");
    let press = json!({"op": "act", "action": {"type": "click", "reference": button}});
    let refused = call(&lanes, lane, press.clone());
    assert_eq!(refused["error"]["code"], "blocked", "{refused}");
    let mut anyway = press;
    anyway["force"] = json!(true);
    let done = call(&lanes, lane, anyway);
    assert_eq!(done["ok"], true, "{done}");
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// A test file given at `open`, put into a file box and sent, through the host and the real engine.
#[test]
fn an_ekyuma_run_uploads_a_test_file() {
    let app = site(|request| {
        if request.starts_with("POST /up") {
            let got = request.contains("filename=\"totals.csv\"") && request.contains("a,b\n1,2\n");
            return html(if got {
                "<p>got the file</p>"
            } else {
                "<p>no file</p>"
            });
        }
        html(
            "<form method=post action=/up enctype=multipart/form-data><input type=file name=doc aria-label=\"Receipt\"><button>Send</button></form>",
        )
    });
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec![env!("CARGO_BIN_EXE_hq").into(), "e2e-worker".into()],
    );
    let opened = lanes
        .open(&json!({"target": app, "uploads": [{"name": "totals.csv", "data": "YSxiCjEsMgo="}]}))
        .unwrap();
    assert_eq!(opened["uploads"], json!(["totals.csv"]));
    let lane = opened["lane"].as_str().unwrap();
    call(&lanes, lane, json!({"op": "open", "url": app}));
    let text = text_of(&lanes, lane);
    let chosen = call(
        &lanes,
        lane,
        json!({"op": "act", "action": {"type": "attach", "reference": ref_on(&text, "\"Receipt\""), "files": ["totals.csv"]}}),
    );
    assert_eq!(chosen["ok"], json!(true), "{chosen}");
    let button = ref_on(&text_of(&lanes, lane), "button \"Send\"");
    call(
        &lanes,
        lane,
        json!({"op": "act", "action": {"type": "click", "reference": button}}),
    );
    let after = text_of(&lanes, lane);
    assert!(after.contains("got the file"), "{after}");
    lanes.close(&json!({"lane": lane})).unwrap();
}

/// Ekyuma's own checks of a page, through the host and the real engine: accessibility faults, other
/// widths, load time, and a check saved from a run and played back.
#[test]
fn an_ekyuma_run_audits_measures_and_replays_a_check() {
    let app = site(|request| {
        if request.starts_with("GET /done") {
            return html("<title>Done</title><p>saved</p>");
        }
        html(
            "<html lang=en><title>Start</title><img src=/x.png><a href=/done>Save</a><p>ready</p></html>",
        )
    });
    let dir = tempfile::tempdir().unwrap();
    let lanes = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        // With a limit on the lane, as the host program starts one.
        [
            env!("CARGO_BIN_EXE_hq"),
            "e2e-worker",
            "--max-cpu-secs",
            "900",
        ]
        .map(String::from)
        .to_vec(),
    );
    let opened = lanes.open(&json!({"target": app})).unwrap();
    let lane = opened["lane"].as_str().unwrap();
    call(&lanes, lane, json!({"op": "open", "url": app}));

    let audit = call(&lanes, lane, json!({"op": "audit"}));
    assert_eq!(audit["ok"], json!(true), "{audit}");
    assert!(
        !audit["result"]["findings"].as_array().unwrap().is_empty(),
        "{audit}"
    );

    let looked = call(&lanes, lane, json!({"op": "layout", "widths": [390, 1280]}));
    assert_eq!(looked["ok"], json!(true), "{looked}");
    let after = call(&lanes, lane, json!({"op": "layout_diff"}));
    assert_eq!(after["result"]["verdict"], "same", "{after}");

    let first = call(&lanes, lane, json!({"op": "speed"}));
    assert_eq!(first["ok"], json!(true), "{first}");
    assert!(first["result"].get("baseline").is_none(), "{first}");
    let second = call(&lanes, lane, json!({"op": "speed"}));
    assert_eq!(second["ok"], json!(true), "{second}");

    call(&lanes, lane, json!({"op": "open", "url": app}));
    let link = ref_on(&text_of(&lanes, lane), "link \"Save\"");
    call(
        &lanes,
        lane,
        json!({"op": "act", "action": {"type": "click", "reference": link}}),
    );
    let saved = call(
        &lanes,
        lane,
        json!({"op": "save_check", "name": "save it", "expect": [{"expect_text": "saved"}]}),
    );
    assert_eq!(saved["ok"], json!(true), "{saved}");
    let file = saved["result"]["check"].to_string();

    let ran = call(&lanes, lane, json!({"op": "check", "file": file}));
    assert_eq!(ran["ok"], json!(true), "{ran}");
    assert_eq!(ran["result"]["ok"], json!(true), "{ran}");

    let wrong = json!({
        "base": app,
        "steps": [{"open": "/"}, {"expect_text": "not there", "timeout_ms": 500}],
    });
    let ran = call(
        &lanes,
        lane,
        json!({"op": "check", "file": wrong.to_string()}),
    );
    assert_eq!(ran["result"]["ok"], json!(false), "{ran}");
    assert!(ran["result"]["failure"]["why"].is_string(), "{ran}");

    // Somewhere the run's card never named, and a file the engine cannot read.
    let away = json!({"base": "https://elsewhere.example.com", "steps": [{"open": "/"}]});
    let refused = call(
        &lanes,
        lane,
        json!({"op": "check", "file": away.to_string()}),
    );
    assert_eq!(refused["error"]["code"], "bad_check", "{refused}");
    let odd = json!({"base": app, "steps": [{"dance": true}]});
    let odd = call(
        &lanes,
        lane,
        json!({"op": "check", "file": odd.to_string()}),
    );
    assert_eq!(odd["error"]["code"], "check_failed", "{odd}");
    lanes.close(&json!({"lane": lane})).unwrap();
}
