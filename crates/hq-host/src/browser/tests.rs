use super::*;
use crate::chrome_bridge::{read_json_frame, write_json_frame};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::thread;

fn short_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("hqb")
        .tempdir_in("/tmp")
        .unwrap()
}

fn server(dir: &Path) -> ProbeServer {
    ProbeServer::bind(dir.join("b.sock")).unwrap()
}

/// A stand-in for the extension: says hello, then answers each `cmd` by calling `reply`.
fn fake_extension(
    sock: &Path,
    profile: &str,
    reply: fn(&Value) -> Value,
) -> thread::JoinHandle<Vec<Value>> {
    let mut stream = UnixStream::connect(sock).unwrap();
    write_json_frame(
        &mut stream,
        &json!({"type":"hello","profile_id":profile,"profile_label":"Work","tabs":[{"id":1}]}),
    )
    .unwrap();
    assert_eq!(
        read_json_frame(&mut stream).unwrap().unwrap()["type"],
        "hello_ack"
    );
    thread::spawn(move || {
        let mut seen = Vec::new();
        while let Ok(Some(msg)) = read_json_frame(&mut stream) {
            if msg["type"] != "cmd" {
                continue;
            }
            let mut out = reply(&msg);
            out["type"] = json!("cmd_result");
            out["id"] = msg["id"].clone();
            seen.push(msg);
            if write_json_frame(&mut stream, &out).is_err() {
                break;
            }
        }
        seen
    })
}

fn wait_for_profiles(s: &ProbeServer, n: usize) {
    for _ in 0..100 {
        if s.profiles().len() == n {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("profiles never reached {n}");
}

#[test]
fn no_connected_profile_is_a_clear_chrome_not_running() {
    let dir = short_dir();
    let s = server(dir.path());
    for m in ["browser.profiles", "browser.tabs", "browser.look"] {
        let (code, msg) = answer(&s, m, &json!({"url":"https://example.com"})).unwrap_err();
        assert_eq!(code, "chrome_not_running", "{m}");
        assert!(msg.contains("extension"), "{msg}");
    }
}

#[test]
fn a_command_reaches_the_extension_and_its_result_comes_back() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(
        s.socket_path(),
        "p1",
        |m| json!({"ok": true, "result": {"echo_op": m["op"], "scope": m["scope"], "query": m["query"]}}),
    );
    wait_for_profiles(&s, 1);
    let got = answer(
        &s,
        "browser.look",
        &json!({"scope":"dialog","query":"Save","max_chars":5,"type":"evil","id":"x"}),
    )
    .unwrap();
    assert_eq!(got["echo_op"], "look");
    assert_eq!(got["scope"], "dialog");
    let listed = answer(&s, "browser.profiles", &json!({})).unwrap();
    assert_eq!(listed["profiles"][0]["profile"], "p1");
    drop(s);
    let seen = ext.join().unwrap();
    assert_eq!(seen[0]["max_chars"], MIN_CHARS, "max_chars is clamped");
    assert_ne!(seen[0]["type"], "evil");
}

#[test]
fn an_extension_error_keeps_its_code() {
    let dir = short_dir();
    let s = server(dir.path());
    let _ext = fake_extension(
        s.socket_path(),
        "p1",
        |_| json!({"ok": false, "error": {"code": "paused", "message": "paused by the owner"}}),
    );
    wait_for_profiles(&s, 1);
    let (code, msg) = answer(&s, "browser.tabs", &json!({})).unwrap_err();
    assert_eq!(
        (code.as_str(), msg.as_str()),
        ("paused", "paused by the owner")
    );
}

#[test]
fn several_profiles_need_a_name() {
    let dir = short_dir();
    let s = server(dir.path());
    let _a = fake_extension(
        s.socket_path(),
        "pa",
        |_| json!({"ok": true, "result": {"who": "a", "tabs": [{"id": 1}]}}),
    );
    let _b = fake_extension(
        s.socket_path(),
        "pb",
        |_| json!({"ok": true, "result": {"who": "b", "tabs": [{"id": 2}]}}),
    );
    wait_for_profiles(&s, 2);
    let (code, msg) = answer(&s, "browser.look", &json!({})).unwrap_err();
    assert_eq!(code, "profile_required");
    assert!(msg.contains("pa") && msg.contains("pb"), "{msg}");
    let named = answer(&s, "browser.look", &json!({"profile": "pb"})).unwrap();
    assert_eq!(named["who"], "b");
    // A tab id says which profile is meant.
    let by_tab = answer(&s, "browser.look", &json!({"tab_id": 2})).unwrap();
    assert_eq!(by_tab["who"], "b");
    // No profile has this one, so it is still a question.
    let (code, _) = answer(&s, "browser.look", &json!({"tab_id": 9})).unwrap_err();
    assert_eq!(code, "profile_required");
    let (code, _) = answer(&s, "browser.look", &json!({"profile": "nope"})).unwrap_err();
    assert_eq!(code, "profile_not_found");
    // Both are called "Work" here, so the name alone does not choose.
    let (code, _) = answer(&s, "browser.look", &json!({"profile": "work"})).unwrap_err();
    assert_eq!(code, "profile_required");

    let all = answer(&s, "browser.tabs", &json!({})).unwrap();
    let marked: Vec<_> = all["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["id"].as_i64().unwrap(), t["profile_id"].as_str().unwrap()))
        .collect();
    assert_eq!(marked, [(1, "pa"), (2, "pb")]);
    assert_eq!(all["profiles"].as_array().unwrap().len(), 2);
}

#[test]
fn a_profile_is_called_what_chrome_calls_it_until_the_owner_names_it() {
    let dir = short_dir();
    let s = server(dir.path());
    let data = dir.path().join("chrome");
    let id = "1b9d6bcd-bbfd-4b2d-9b5d-ab8dfbbd4bed";
    let storage = data
        .join("Profile 2/Local Extension Settings")
        .join(crate::chrome_install::extension_id().unwrap());
    std::fs::create_dir_all(&storage).unwrap();
    std::fs::write(storage.join("000003.log"), id).unwrap();
    std::fs::write(
        data.join("Local State"),
        r#"{"profile":{"info_cache":{"Profile 2":{"name":"Research"}}}}"#,
    )
    .unwrap();
    s.set_chrome_data(data);
    let mut stream = UnixStream::connect(s.socket_path()).unwrap();
    write_json_frame(
        &mut stream,
        &json!({"type": "hello", "profile_id": id, "profile_label": "profile-1b9d6bcd"}),
    )
    .unwrap();
    let ack = read_json_frame(&mut stream).unwrap().unwrap();
    assert_eq!(ack["chrome_profile"], "Research");
    wait_for_profiles(&s, 1);
    let profile = &s.profiles()[0];
    assert_eq!(profile.name(), "Research");
    assert_eq!(profile.chrome_dir.as_deref(), Some("Profile 2"));
    assert_eq!(s.resolve_profile(Some("research")).unwrap(), id);
    // A name from the popup wins, and Chrome's still finds it.
    let mut renamed = profile.clone();
    renamed.profile_label = "Mine".into();
    assert_eq!(renamed.name(), "Mine");
}

#[test]
fn bad_arguments_are_refused_before_anything_is_sent() {
    let dir = short_dir();
    let s = server(dir.path());
    let _ext = fake_extension(s.socket_path(), "p1", |_| json!({"ok": true, "result": {}}));
    wait_for_profiles(&s, 1);
    for (m, p) in [
        ("browser.open", json!({"url":"javascript:alert(1)"})),
        ("browser.open", json!({"url":"file:///etc/passwd"})),
        ("browser.open", json!({"url":"chrome://settings"})),
        ("browser.open", json!({"url":"https://a.example/ b"})),
        ("browser.focus", json!({})),
        ("browser.close", json!({"tab_id":"3"})),
        ("browser.look", json!({"scope":"everything"})),
        ("browser.click", json!({})),
    ] {
        let (code, _) = answer(&s, m, &p).unwrap_err();
        assert!(
            code == "invalid_params" || code == "unknown_method",
            "{m} {p}: {code}"
        );
    }
    assert!(web_url_ok("https://example.com/a?b=1"));
}

#[test]
fn a_live_socket_is_not_taken_over() {
    let dir = short_dir();
    let first = server(dir.path());
    let err = ProbeServer::bind(dir.path().join("b.sock")).err().unwrap();
    assert_eq!(err.code(), "already_serving");
    assert!(first.socket_path().exists());
}

#[test]
fn steps_are_rebuilt_from_known_fields_only() {
    let step = json!({
        "kind": "click", "ref": "[f2:e5]", "approved": true, "script": "x", "sensitive": false
    });
    let clean = clean_step(Some(&step)).unwrap();
    assert_eq!(clean["ref"], "f2:e5");
    assert!(clean.get("approved").is_none() && clean.get("script").is_none());
    for bad in [
        json!({"kind": "click"}),
        json!({"kind": "click", "ref": "e3; drop"}),
        json!({"kind": "explode", "ref": "e1"}),
        json!({"kind": "press"}),
        json!({"kind": "upload", "ref": "e1", "files": ["relative.txt"]}),
        json!({"kind": "upload", "ref": "e1", "files": ["/a/../etc/passwd"]}),
        json!({"kind": "upload", "ref": "e1", "files": []}),
    ] {
        assert!(clean_step(Some(&bad)).is_err(), "{bad}");
    }
    assert!(act_batch_params(&json!({"steps": []})).is_err());
    let nine = json!({"steps": vec![json!({"kind":"click","ref":"e1"}); 9]});
    assert!(act_batch_params(&nine).is_err());
}

#[test]
fn a_reply_in_pieces_is_put_back_together() {
    let dir = short_dir();
    let s = server(dir.path());
    let mut stream = UnixStream::connect(s.socket_path()).unwrap();
    write_json_frame(
        &mut stream,
        &json!({"type":"hello","profile_id":"p1","tabs":[]}),
    )
    .unwrap();
    read_json_frame(&mut stream).unwrap();
    wait_for_profiles(&s, 1);
    let ext = thread::spawn(move || {
        for chunks in [2, 3] {
            let msg = read_json_frame(&mut stream).unwrap().unwrap();
            let id = msg["id"].clone();
            for seq in 0..2 {
                let piece = json!({"type":"cmd_chunk","id":id,"seq":seq,"data":format!("p{seq}")});
                write_json_frame(&mut stream, &piece).unwrap();
            }
            let done = json!({"type":"cmd_result","id":id,"profile_id":"p1","ok":true,"result":{"chunks":chunks,"width":3}});
            write_json_frame(&mut stream, &done).unwrap();
        }
    });
    let ok = answer(&s, "browser.screenshot", &json!({})).unwrap();
    assert_eq!(ok["data_b64"], "p0p1");
    assert!(ok.get("chunks").is_none());
    let (code, _) = answer(&s, "browser.screenshot", &json!({})).unwrap_err();
    assert_eq!(code, "chunk_mismatch");
    ext.join().unwrap();
}

const TAB: i64 = 7;
const ORIGIN: &str = "https://a.example";

/// What the stand-in extension says: a tab list with one tab on `a.example`, and a clean step.
fn ext_reply(m: &Value) -> Value {
    match m["op"].as_str() {
        Some("tabs") => json!({"ok": true, "result": {"tabs": [
            {"id": TAB, "active": true, "url": "https://a.example/page?x=1"}]}}),
        _ => json!({"ok": true, "result": {"tab_id": TAB, "ok": true,
            "steps": [{"kind": "click", "ok": true}],
            "diff": {"url": null, "added": [], "removed": [], "dialogs": [], "popups": [], "more": 0}}}),
    }
}

/// `params` carrying `session`'s proof over `challenge` for a call to `method`.
fn proven(method: &str, session: &str, mut params: Value, challenge: &str) -> Value {
    params[browser_approval::SESSION_PARAM] = json!(session);
    params[browser_approval::SESSION_MAC_PARAM] =
        json!(browser_approval::session_proof(method, &params, session, challenge).unwrap());
    params
}

/// Params carrying `session`'s proof for one call to `method`.
fn signed_for(method: &str, session: &str, params: Value) -> Value {
    proven(method, session, params, &browser_approval::challenge())
}

/// The proof for a `browser.act`, the call most of these tests make.
fn signed(session: &str, params: Value) -> Value {
    signed_for("browser.act", session, params)
}

/// Params an act carries: the resolved tab and origin the tool adds.
fn target(mut params: Value) -> Value {
    params["tab_id"] = json!(TAB);
    params["expect_url_origin"] = json!(ORIGIN);
    params
}

fn approved(method: &str, session: &str, params: Value) -> Value {
    let challenge = browser_approval::challenge();
    let mut p = proven(method, session, params, &challenge);
    p[browser_approval::APPROVAL_PARAM] =
        json!(browser_approval::issue(method, &p, session, &challenge).unwrap());
    p
}

fn grant_for(s: &ProbeServer, session: &str) {
    answer(
        s,
        "browser.grant",
        &approved("browser.grant", session, json!({})),
    )
    .unwrap();
}

fn acts_seen(seen: &[Value]) -> usize {
    seen.iter().filter(|m| m["op"] == "act").count()
}

#[test]
fn acting_needs_a_live_grant_and_a_hard_block_is_never_sent() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", ext_reply);
    wait_for_profiles(&s, 1);
    let act = || {
        signed(
            "s-live",
            target(json!({"step": {"kind": "click", "ref": "e1"}})),
        )
    };
    assert_eq!(
        answer(&s, "browser.act", &act()).unwrap_err().0,
        "grant_required"
    );
    grant_for(&s, "s-live");
    let once = act();
    answer(&s, "browser.act", &once).unwrap();
    assert_eq!(
        answer(&s, "browser.act", &once).unwrap_err().0,
        "session_required",
        "a captured call cannot be sent again"
    );
    let cookie = signed(
        "s-live",
        target(json!({"step": {"kind": "fill", "ref": "e1", "text": "document.cookie"}})),
    );
    assert_eq!(answer(&s, "browser.act", &cookie).unwrap_err().0, "blocked");
    answer(
        &s,
        "browser.revoke",
        &signed_for("browser.revoke", "s-live", json!({})),
    )
    .unwrap();
    assert_eq!(
        answer(&s, "browser.act", &act()).unwrap_err().0,
        "grant_required"
    );
    drop(s);
    assert_eq!(
        acts_seen(&ext.join().unwrap()),
        1,
        "only the granted act was sent"
    );
}

#[test]
fn a_grant_is_for_its_session_and_its_profile() {
    let dir = short_dir();
    let s = server(dir.path());
    let _p1 = fake_extension(s.socket_path(), "p1", ext_reply);
    let _p2 = fake_extension(s.socket_path(), "p2", ext_reply);
    wait_for_profiles(&s, 2);
    let step = json!({"step": {"kind": "click", "ref": "e1"}});
    let named = |session: &str, profile: &str| {
        let mut p = target(step.clone());
        p["profile"] = json!(profile);
        signed(session, p)
    };
    let mut grant = json!({"profile": "p1"});
    grant = approved("browser.grant", "s-owner", grant);
    answer(&s, "browser.grant", &grant).unwrap();
    answer(&s, "browser.act", &named("s-owner", "p1")).unwrap();
    for (session, profile) in [("s-other", "p1"), ("s-owner", "p2")] {
        let err = answer(&s, "browser.act", &named(session, profile)).unwrap_err();
        assert_eq!(err.0, "grant_required", "{session} {profile}");
    }
    let unsigned = target(step.clone());
    assert_eq!(
        answer(&s, "browser.act", &unsigned).unwrap_err().0,
        "session_required"
    );
    let mut forged = named("s-other", "p1");
    forged[browser_approval::SESSION_PARAM] = json!("s-owner");
    assert_eq!(
        answer(&s, "browser.act", &forged).unwrap_err().0,
        "session_required"
    );
    answer(
        &s,
        "browser.revoke",
        &signed_for("browser.revoke", "s-owner", json!({})),
    )
    .unwrap();
}

#[test]
fn a_grant_or_an_upload_without_the_cards_approval_is_refused_and_never_sent() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", ext_reply);
    wait_for_profiles(&s, 1);
    let bare = signed_for("browser.grant", "s-card", json!({}));
    assert_eq!(
        answer(&s, "browser.grant", &bare).unwrap_err().0,
        "approval_required"
    );
    grant_for(&s, "s-card");
    let upload = json!({"step": {"kind": "upload", "ref": "e1", "files": ["/a/b.txt"]}});
    let sensitive = json!({"step": {"kind": "click", "ref": "e1", "sensitive": true}});
    for call in [&upload, &sensitive] {
        let p = signed("s-card", target(call.clone()));
        assert_eq!(
            answer(&s, "browser.act", &p).unwrap_err().0,
            "approval_required"
        );
    }
    let mut forged = signed("s-card", target(upload.clone()));
    forged[browser_approval::APPROVAL_PARAM] = json!(hq_core::approval_key::args_digest(&forged));
    assert_eq!(
        answer(&s, "browser.act", &forged).unwrap_err().0,
        "approval_required"
    );
    let mut tampered = approved("browser.act", "s-card", target(upload.clone()));
    tampered["step"]["files"] = json!(["/etc/hosts"]);
    assert_eq!(
        answer(&s, "browser.act", &tampered).unwrap_err().0,
        "session_required"
    );
    let ok = approved("browser.act", "s-card", target(sensitive));
    answer(&s, "browser.act", &ok).unwrap();
    answer(
        &s,
        "browser.revoke",
        &signed_for("browser.revoke", "s-card", json!({})),
    )
    .unwrap();
    drop(s);
    assert_eq!(
        acts_seen(&ext.join().unwrap()),
        1,
        "only the approved step was sent"
    );
}

#[test]
fn an_approval_is_single_use_and_expires() {
    let dir = short_dir();
    let s = server(dir.path());
    let _ext = fake_extension(s.socket_path(), "p1", ext_reply);
    wait_for_profiles(&s, 1);
    let once = approved("browser.grant", "s-once", json!({}));
    answer(&s, "browser.grant", &once).unwrap();
    assert!(answer(&s, "browser.grant", &once).is_err(), "spent");
    let old = browser_approval::challenge_until(Instant::now());
    let mut stale = proven("browser.grant", "s-once", json!({}), &old);
    stale[browser_approval::APPROVAL_PARAM] =
        json!(browser_approval::issue("browser.grant", &stale, "s-once", &old).unwrap());
    assert!(answer(&s, "browser.grant", &stale).is_err(), "ran out");
    // A card for an act does not start a grant, even with a good proof for the grant call.
    let c = browser_approval::challenge();
    let mut wrong_method = proven("browser.grant", "s-once", json!({}), &c);
    wrong_method[browser_approval::APPROVAL_PARAM] =
        json!(browser_approval::issue("browser.act", &wrong_method, "s-once", &c).unwrap());
    assert_eq!(
        answer(&s, "browser.grant", &wrong_method).unwrap_err().0,
        "approval_required"
    );
    answer(
        &s,
        "browser.revoke",
        &signed_for("browser.revoke", "s-once", json!({})),
    )
    .unwrap();
}

#[test]
fn an_act_on_a_tab_that_left_the_approved_site_is_refused_and_never_sent() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", ext_reply);
    wait_for_profiles(&s, 1);
    grant_for(&s, "s-site");
    let mut act = signed(
        "s-site",
        target(json!({"step": {"kind": "click", "ref": "e1"}})),
    );
    act["expect_url_origin"] = json!("https://evil.example");
    let act = signed("s-site", act);
    assert_eq!(
        answer(&s, "browser.act", &act).unwrap_err().0,
        "origin_mismatch"
    );
    let step = json!({"step": {"kind": "click", "ref": "e1"}});
    let mut open_tab = step.clone();
    assert_eq!(
        answer(&s, "browser.act", &signed("s-site", open_tab.clone()))
            .unwrap_err()
            .0,
        "invalid_params"
    );
    open_tab["tab_id"] = json!(TAB);
    open_tab["expect_url_origin"] = json!("not an origin");
    assert_eq!(
        answer(&s, "browser.act", &signed("s-site", open_tab))
            .unwrap_err()
            .0,
        "invalid_params"
    );
    answer(
        &s,
        "browser.revoke",
        &signed_for("browser.revoke", "s-site", json!({})),
    )
    .unwrap();
    drop(s);
    assert_eq!(acts_seen(&ext.join().unwrap()), 0);
}

/// An extension whose first act ends the grant, as a revoke arriving mid-batch would.
fn ending_ext_reply(m: &Value) -> Value {
    if m["op"] == "act" {
        GRANT.end_session("s-batch");
    }
    ext_reply(m)
}

#[test]
fn a_revoke_mid_batch_stops_before_the_next_step() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", ending_ext_reply);
    wait_for_profiles(&s, 1);
    grant_for(&s, "s-batch");
    let step = json!({"kind": "click", "ref": "e1"});
    let batch = signed_for(
        "browser.act_batch",
        "s-batch",
        target(json!({"steps": [step, step, step]})),
    );
    let out = answer(&s, "browser.act_batch", &batch).unwrap();
    assert_eq!(out["ok"], false);
    assert_eq!(out["error"]["code"], "grant_ended");
    assert_eq!(out["skipped"], 2);
    assert_eq!(out["steps"].as_array().unwrap().len(), 1);
    drop(s);
    assert_eq!(
        acts_seen(&ext.join().unwrap()),
        1,
        "steps after the revoke were never sent"
    );
}

/// An extension whose answer about the tab list ends the grant: a revoke that lands while the host
/// is looking at the tab, after the check before that look.
fn ending_on_tabs_reply(m: &Value) -> Value {
    if m["op"] == "tabs" {
        GRANT.end_session("s-look");
    }
    ext_reply(m)
}

#[test]
fn a_revoke_during_the_look_at_the_tab_stops_the_step_before_it_is_sent() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", ending_on_tabs_reply);
    wait_for_profiles(&s, 1);
    grant_for(&s, "s-look");
    let act = signed(
        "s-look",
        target(json!({"step": {"kind": "click", "ref": "e1"}})),
    );
    assert_eq!(
        answer(&s, "browser.act", &act).unwrap_err().0,
        "grant_ended"
    );
    drop(s);
    assert_eq!(
        acts_seen(&ext.join().unwrap()),
        0,
        "the step was never sent"
    );
}

#[test]
fn a_revoke_needs_a_proven_session_and_one_that_fails_ends_nothing() {
    let dir = short_dir();
    let s = server(dir.path());
    let _ext = fake_extension(s.socket_path(), "p1", ext_reply);
    wait_for_profiles(&s, 1);
    grant_for(&s, "s-keep");
    let act = || {
        signed(
            "s-keep",
            target(json!({"step": {"kind": "click", "ref": "e1"}})),
        )
    };
    // No session at all, a forged proof, and a proof made for another method.
    let mut forged = signed_for("browser.revoke", "s-keep", json!({}));
    forged[browser_approval::SESSION_MAC_PARAM] = json!(format!(
        "{}.{}",
        browser_approval::challenge(),
        "00".repeat(32)
    ));
    for bad in [
        json!({}),
        forged,
        signed_for("browser.grant", "s-keep", json!({})),
    ] {
        assert_eq!(
            answer(&s, "browser.revoke", &bad).unwrap_err().0,
            "session_required",
            "{bad}"
        );
    }
    answer(&s, "browser.act", &act()).expect("the grant is still live");
    // Another session's revoke ends only its own.
    answer(
        &s,
        "browser.revoke",
        &signed_for("browser.revoke", "s-other", json!({})),
    )
    .unwrap();
    answer(&s, "browser.act", &act()).expect("still live");
}

#[test]
fn the_batch_clock_and_the_grant_are_checked_before_a_step() {
    let past = Instant::now() - Duration::from_secs(1);
    assert_eq!(stop_before_step(None, None, past).unwrap().0, "timed_out");
    assert!(stop_before_step(None, None, Instant::now() + Duration::from_secs(5)).is_none());
    let grant = Grant::new();
    grant.start("s", "p", grant.revokes("s"), browser_policy::GRANT_TTL);
    let ticket = grant.admit("s", "p").unwrap();
    assert!(grant.still(&ticket));
}

#[test]
fn a_bridge_another_host_holds_is_taken_over_when_it_lets_go() {
    let dir = short_dir();
    let socket = dir.path().join("b.sock");
    let mut other = ProbeServer::bind(socket.clone()).unwrap();
    let first = start_at(socket, Duration::from_millis(20));
    assert!(matches!(first, Err(ChromeBridgeError::AlreadyServing(_))));
    assert!(BRIDGE.lock().unwrap().is_none());
    other.shutdown();
    let since = Instant::now();
    while BRIDGE.lock().unwrap().is_none() {
        assert!(since.elapsed() < Duration::from_secs(5), "never taken over");
        thread::sleep(Duration::from_millis(10));
    }
    stop();
    assert!(BRIDGE.lock().unwrap().is_none());
}

#[test]
fn a_revoke_does_not_wait_for_the_bridge() {
    let held = BRIDGE.lock().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = thread::spawn(move || {
        tx.send(call(
            "browser.revoke",
            &signed_for("browser.revoke", "s-quick", json!({})),
        ))
        .unwrap();
    });
    let got = rx.recv_timeout(Duration::from_secs(2));
    drop(held);
    handle.join().unwrap();
    assert!(got.expect("revoke waited for the bridge lock").is_ok());
}

#[test]
fn every_step_carries_the_approved_origin_to_the_extension() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", ext_reply);
    wait_for_profiles(&s, 1);
    grant_for(&s, "s-origin");
    let act = signed_for(
        "browser.act_batch",
        "s-origin",
        target(json!({"steps": [
            {"kind": "click", "ref": "e1"}, {"kind": "click", "ref": "e2"}]})),
    );
    answer(&s, "browser.act_batch", &act).unwrap();
    drop(s);
    let seen = ext.join().unwrap();
    let acts: Vec<&Value> = seen.iter().filter(|m| m["op"] == "act").collect();
    assert_eq!(acts.len(), 2);
    assert!(
        acts.iter().all(|m| m["expect_origin"] == ORIGIN),
        "{acts:?}"
    );
}

mod signing_in;

#[test]
fn a_scroll_is_sent_without_a_grant() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", ext_reply);
    wait_for_profiles(&s, 1);
    let scroll = signed("s-scroll", target(json!({"step": {"kind": "scroll"}})));
    answer(&s, "browser.act", &scroll).unwrap();
    drop(s);
    assert_eq!(acts_seen(&ext.join().unwrap()), 1);
}

#[test]
fn a_grant_says_how_long_it_runs() {
    let dir = short_dir();
    let s = server(dir.path());
    let _ext = fake_extension(s.socket_path(), "p1", ext_reply);
    wait_for_profiles(&s, 1);
    let call = approved("browser.grant", "s-long", json!({"minutes": 480}));
    let out = answer(&s, "browser.grant", &call).unwrap();
    assert_eq!(out["granted_for_secs"], 8 * 60 * 60);
}

#[test]
fn a_wait_reaches_the_extension_with_what_it_waits_for() {
    let dir = short_dir();
    let s = server(dir.path());
    let ext = fake_extension(s.socket_path(), "p1", ext_reply);
    wait_for_profiles(&s, 1);
    let params = json!({"tab_id": TAB, "text": "Done", "timeout_ms": 600_000});
    answer(&s, "browser.wait", &params).unwrap();
    drop(s);
    let seen = ext.join().unwrap();
    let wait = seen.iter().find(|m| m["op"] == "wait").unwrap();
    assert_eq!(wait["text"], "Done");
    assert_eq!(wait["timeout_ms"], 15_000);
}

#[test]
fn a_pause_is_told_apart_from_a_chrome_that_is_closed() {
    let dir = short_dir();
    let s = server(dir.path());
    let mut stream = UnixStream::connect(s.socket_path()).unwrap();
    write_json_frame(
        &mut stream,
        &json!({"type":"hello","profile_id":"p1","profile_label":"Work","tabs":[]}),
    )
    .unwrap();
    read_json_frame(&mut stream).unwrap().unwrap();
    write_json_frame(&mut stream, &json!({"type":"bye","reason":"paused"})).unwrap();
    drop(stream);
    wait_for_profiles(&s, 0);
    let (code, msg) = answer(&s, "browser.tabs", &json!({})).unwrap_err();
    assert_eq!(code, "chrome_not_running");
    assert!(msg.contains("paused"), "{msg}");
}

mod lending;

#[test]
fn a_step_cannot_ask_for_ok_on_a_message_box() {
    let step = json!({ "kind": "click", "ref": "e1", "dialog": "accept", "dialog_text": "x" });
    let sent = clean_step(Some(&step)).unwrap();
    assert!(sent.get("dialog").is_none() && sent.get("dialog_text").is_none());
}

#[test]
fn a_batch_names_boxes_errors_and_downloads_only_when_there_are_some() {
    let mut quiet = Progress::new();
    quiet.take(&json!({ "tab_id": 1, "ok": true, "diff": { "added": ["a"] } }));
    let quiet = quiet.into_reply(1);
    assert_eq!(quiet["diff"]["added"], json!(["a"]));
    assert_eq!(quiet["diff"]["popups"], json!([]));
    assert!(quiet["diff"].get("downloads").is_none());

    let mut busy = Progress::new();
    for name in ["one", "two"] {
        busy.take(&json!({ "tab_id": 1, "ok": true, "diff": {
            "pop_ups": [{ "message": name }], "downloads": [{ "name": name }],
        } }));
    }
    let busy = busy.into_reply(2);
    assert_eq!(busy["diff"]["pop_ups"].as_array().map(Vec::len), Some(2));
    assert_eq!(busy["diff"]["downloads"][1]["name"], "two");
    assert!(busy["diff"].get("page_errors").is_none());
}
