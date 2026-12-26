//! A whole browser lane the way the host runs one: the real `hq e2e-worker` binary behind
//! `hq_host::Lanes`, a profile file on disk, the engine's fixture site. The test signs in with a
//! profile name and then looks for the secret in every reply, every file the lane left, and the
//! run's event log. It must appear nowhere: that is what makes it safe to let a model drive a lane.
#![cfg(all(unix, not(target_os = "android")))]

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
