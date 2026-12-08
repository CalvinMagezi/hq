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

fn ref_on(snapshot: &str, needle: &str) -> String {
    let line = snapshot
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle} in:\n{snapshot}"));
    let start = line.rfind(" [e").expect("a reference") + 2;
    line[start..line.len() - 1].to_owned()
}

fn call(lanes: &Lanes, lane: &str, request: Value) -> Value {
    lanes
        .call(&json!({ "lane": lane, "request": request }))
        .unwrap_or_else(|e| panic!("lane call failed: {e:?}"))
}

#[test]
fn a_model_can_sign_in_by_profile_name_and_no_secret_comes_back() {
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
        .open(&json!({"target": base, "title": "sign in", "profiles": ["fixture"]}))
        .unwrap();
    let lane = opened["lane"].as_str().unwrap().to_string();
    let mut seen = vec![opened.to_string()];

    seen.push(
        call(
            &lanes,
            &lane,
            json!({"op":"open","url":format!("{base}/login")}),
        )
        .to_string(),
    );
    let snap = call(&lanes, &lane, json!({"op":"snapshot"}));
    let text = snap["result"]["text"].as_str().unwrap().to_string();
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
    seen.push(lanes.list().to_string());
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
