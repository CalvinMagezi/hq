use super::*;

/// A worker that says hello, then answers every request with its own id and an ok.
const FAKE: &str = r#"printf '{"hello":"ekyuma","protocol":1,"version":"t"}\n'; while IFS= read -r l; do id=${l#*\"id\":}; id=${id%%[,\}]*}; case "$l" in *'"op":"init"'*) printf '{"id":%s,"ok":true,"result":{"profiles":0}}\n' "$id";; *'"op":"log"'*) printf '{"id":%s,"ok":true,"result":{"events":[]}}\n' "$id";; *) printf '{"id":%s,"ok":true,"result":{"seen":true}}\n' "$id";; esac; done"#;

fn lanes_with(script: &str) -> (Lanes, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let l = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec!["/bin/sh".into(), "-c".into(), script.into()],
    );
    (l, dir)
}

fn open(l: &Lanes) -> String {
    l.open(&json!({"target":"http://localhost:3000/some/path","title":"chat send"}))
        .unwrap()["lane"]
        .as_str()
        .unwrap()
        .to_string()
}

fn meta(dir: &tempfile::TempDir, id: &str) -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("lanes").join(format!("{id}.json"))).unwrap(),
    )
    .unwrap()
}

#[test]
fn a_lane_opens_runs_steps_and_ends_with_a_file_the_desktop_can_read() {
    let (l, dir) = lanes_with(FAKE);
    let id = open(&l);
    let m = meta(&dir, &id);
    assert_eq!(m["state"], "running");
    assert_eq!(m["target"], "http://localhost:3000");
    assert_eq!(m["engine"], "ekyuma");
    assert!(m["ended_at"].is_null());
    let r = l
        .call(&json!({"lane": id, "request": {"op":"open","url":"http://localhost:3000/login?token=abc"}}))
        .unwrap();
    assert_eq!(r["ok"], true);
    let m = meta(&dir, &id);
    assert_eq!(m["steps_done"], 1);
    assert_eq!(
        m["step"], "open http://localhost:3000",
        "no path or query in the step"
    );
    let done = l.close(&json!({"lane": id, "outcome": "passed"})).unwrap();
    assert_eq!(done["state"], "passed");
    let m = meta(&dir, &id);
    assert_eq!(m["state"], "passed");
    assert!(m["ended_at"].as_u64().is_some());
    assert!(
        dir.path()
            .join("browser/runs")
            .join(&id)
            .join("events.json")
            .exists()
    );
    assert_eq!(l.list(&json!({}))["lanes"].as_array().unwrap().len(), 0);
}

#[test]
fn an_ekyuma_run_is_given_longer_than_the_engines_own_minute() {
    let said = tempfile::NamedTempFile::new().unwrap();
    let path = said.path().display();
    let script = FAKE.replace(
        "case \"$l\" in",
        &format!("echo \"$l\" >> '{path}'; case \"$l\" in"),
    );
    let (l, _d) = lanes_with(&script);
    open(&l);
    let sent = std::fs::read_to_string(said.path()).unwrap();
    let init: Value = serde_json::from_str(sent.lines().next().unwrap()).unwrap();
    assert_eq!(init["op"], "init");
    assert_eq!(init["policy"]["max_millis"], EKYUMA_RUN_MILLIS);
    assert_eq!(init["policy"]["max_requests"], EKYUMA_RUN_REQUESTS);
}

#[test]
fn only_the_known_ops_pass_and_init_is_not_one() {
    let (l, _d) = lanes_with(FAKE);
    let id = open(&l);
    for op in ["init", "close", "exec", ""] {
        let e = l
            .call(&json!({"lane": id, "request": {"op": op}}))
            .unwrap_err();
        assert_eq!(e.0, "bad_request", "{op}");
    }
}

#[test]
fn a_bad_target_or_origin_is_refused_before_anything_starts() {
    let (l, _d) = lanes_with(FAKE);
    for t in [
        "",
        "ftp://x",
        "http://u:p@host",
        "localhost:3000",
        "http://",
    ] {
        assert_eq!(
            l.open(&json!({"target": t})).unwrap_err().0,
            "bad_target",
            "{t}"
        );
    }
    let e = l
        .open(&json!({"target":"http://localhost:3000","allow":["not an origin"]}))
        .unwrap_err();
    assert_eq!(e.0, "bad_target");
    assert_eq!(l.list(&json!({}))["lanes"].as_array().unwrap().len(), 0);
}

#[test]
fn a_worker_that_does_not_say_hello_is_not_kept() {
    let (l, _d) = lanes_with(r#"echo '{"hello":"other","protocol":1}'; sleep 5"#);
    let e = l
        .open(&json!({"target":"http://localhost:3000"}))
        .unwrap_err();
    assert_eq!(e.0, "lane_protocol");
    let (l, _d) = lanes_with(r#"echo '{"hello":"ekyuma","protocol":2}'; sleep 5"#);
    assert_eq!(
        l.open(&json!({"target":"http://localhost:3000"}))
            .unwrap_err()
            .0,
        "lane_protocol"
    );
}

#[test]
fn a_dead_worker_ends_the_lane_as_failed() {
    let (l, dir) = lanes_with(
        r#"printf '{"hello":"ekyuma","protocol":1}\n'; read -r l; id=${l#*\"id\":}; id=${id%%[,\}]*}; printf '{"id":%s,"ok":true,"result":{"profiles":0}}\n' "$id"; exit 0"#,
    );
    let id = open(&l);
    let e = l
        .call(&json!({"lane": id, "request": {"op":"snapshot"}}))
        .unwrap_err();
    assert!(matches!(e.0, "lane_gone" | "lane_protocol"), "{e:?}");
    assert_eq!(meta(&dir, &id)["state"], "failed");
}

#[test]
fn the_worker_gets_an_empty_environment() {
    unsafe { std::env::set_var("HQ_E2E_TEST_LEAK", "yes") };
    // The worker answers init with whatever it sees in that variable.
    let script = r#"printf '{"hello":"ekyuma","protocol":1}\n'; while IFS= read -r l; do id=${l#*\"id\":}; id=${id%%[,\}]*}; printf '{"id":%s,"ok":true,"result":{"profiles":"%s"}}\n' "$id" "${HQ_E2E_TEST_LEAK:-clean}"; done"#;
    let (l, _d) = lanes_with(script);
    let r = l.open(&json!({"target":"http://localhost:3000"})).unwrap();
    assert_eq!(r["profiles"], "clean");
}

#[test]
fn profiles_are_read_from_the_owners_folder_and_must_be_private() {
    let (l, dir) = lanes_with(FAKE);
    let pdir = dir.path().join("browser/profiles");
    std::fs::create_dir_all(&pdir).unwrap();
    let file = pdir.join("demo.json");
    std::fs::write(
        &file,
        r#"{"name":"demo","origins":["http://localhost:3000"],"secrets":{"pass":"s3cret"}}"#,
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    let e = l
        .open(&json!({"target":"http://localhost:3000","profiles":["demo"]}))
        .unwrap_err();
    assert_eq!(e.0, "profile_too_open");
    assert!(!e.1.contains("s3cret"));
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let r = l
        .open(&json!({"target":"http://localhost:3000","profiles":["demo"]}))
        .unwrap();
    assert!(!r.to_string().contains("s3cret"));
    for bad in ["../x", "a/b", "", "demo.json"] {
        assert!(
            l.open(&json!({"target":"http://localhost:3000","profiles":[bad]}))
                .is_err(),
            "{bad}"
        );
    }
    assert_eq!(
        l.open(&json!({"target":"http://localhost:3000","profiles":["missing"]}))
            .unwrap_err()
            .0,
        "no_profile"
    );
}

#[test]
fn only_so_many_lanes_run_at_once() {
    let (l, _d) = lanes_with(FAKE);
    for _ in 0..MAX_LANES {
        open(&l);
    }
    assert_eq!(
        l.open(&json!({"target":"http://localhost:3000"}))
            .unwrap_err()
            .0,
        "too_many_lanes"
    );
    l.stop_all();
    assert_eq!(l.list(&json!({}))["lanes"].as_array().unwrap().len(), 0);
}

#[test]
fn private_hosts_go_in_allow_private_and_public_ones_in_allow() {
    assert!(is_private_host("http://localhost:3000"));
    assert!(is_private_host("http://127.0.0.1:8080"));
    assert!(is_private_host("http://192.168.1.5"));
    assert!(is_private_host("http://172.20.0.1"));
    assert!(!is_private_host("http://172.40.0.1"));
    assert!(!is_private_host("https://app.example.com"));
    assert_eq!(
        origin_of("https://app.example.com/a?b#c").as_deref(),
        Some("https://app.example.com")
    );
}

/// A login that came with the call is used instead of a file of that name, and leaves none behind.
#[test]
fn a_login_from_the_lockbox_reaches_the_lane_and_no_file() {
    let (l, dir) = lanes_with(FAKE);
    let mut p = json!({"target": "http://localhost:3000", "profiles": ["shop"], "lent_logins": {"shop": {
        "origins": ["http://localhost:3000"], "username": "sam@example.com", "password": "s3cret-word"}}});
    let r = l.open(&p).unwrap();
    assert!(!r.to_string().contains("s3cret"));
    fn files(dir: &std::path::Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() {
                files(&e.path(), out);
            } else {
                out.push(String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).into());
            }
        }
    }
    let mut kept = Vec::new();
    files(dir.path(), &mut kept);
    assert!(
        kept.iter()
            .all(|t| !t.contains("s3cret") && !t.contains("sam@"))
    );
    p["lent_logins"]["shop"]["origins"] = json!([]);
    assert_eq!(l.open(&p).unwrap_err().0, "bad_profile");
}

#[test]
fn a_lane_answers_only_whoever_opened_it() {
    let (l, _d) = lanes_with(FAKE);
    let start = |holder: &str| {
        l.open(&json!({"target":"http://localhost:3000","holder":holder}))
            .map(|r| r["lane"].as_str().unwrap().to_string())
    };
    let mine = start("helper:one").unwrap();
    let look = |holder: &str| {
        l.call(&json!({"lane": mine, "holder": holder, "request": {"op":"snapshot"}}))
            .map_err(|e| e.0)
    };
    assert!(look("helper:one").is_ok());
    assert_eq!(look("helper:two").unwrap_err(), "no_lane");
    assert_eq!(look("").unwrap_err(), "no_lane");
    let seen = |holder: &str| {
        l.list(&json!({"holder": holder}))["lanes"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(
        (seen("helper:one"), seen("helper:two"), seen("")),
        (1, 0, 1)
    );
    let end = |holder: &str| {
        l.close(&json!({"lane": mine, "holder": holder}))
            .map_err(|e| e.0)
    };
    assert_eq!(end("helper:two").unwrap_err(), "no_lane");
    // HQ's own chat may stop anybody's.
    assert!(end("").is_ok());

    for _ in 0..MAX_PER_HOLDER {
        start("helper:two").unwrap();
    }
    assert_eq!(start("helper:two").unwrap_err().0, "too_many_lanes");
    assert!(start("helper:one").is_ok());
    l.stop_all();
}

#[test]
fn a_login_kept_on_the_computer_is_for_hqs_own_chat() {
    let (l, _d) = lanes_with(FAKE);
    let e = l
        .open(&json!({"target":"http://localhost:3000","holder":"helper:one","profiles":["demo"]}))
        .unwrap_err();
    assert_eq!(e.0, "no_profile");
    assert!(e.1.contains("to use"), "{}", e.1);
}

/// The worker against a stand-in for a phone: `adb`, its server and the browser there. It signs in
/// through the phone's own way out, `adb` is told nothing of the login, another app gets none of it, and
/// the phone is left as it was, also when the worker was killed.
#[cfg(target_os = "linux")]
#[test]
fn a_lane_on_a_phone_signs_in_and_leaves_the_phone_as_it_was() {
    let driver = std::process::Command::new("node")
        .args(["-e", "require('playwright')"])
        .stderr(Stdio::null())
        .status();
    if !driver.is_ok_and(|s| s.success()) {
        eprintln!("skipped: node with playwright is not installed here");
        return;
    }
    let (l, dir) = lanes_with(FAKE);
    let l = l.with_node("node");
    l.chromium_command().unwrap();
    let state = dir.path().join("state");
    std::fs::create_dir_all(&state).unwrap();
    let out = std::process::Command::new("node")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/phone_lane/stand_in.cjs"
        ))
        .args([dir.path().join("browser/chromium"), state.clone()])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let said: Value = serde_json::from_str(text.trim()).unwrap_or_else(|_| panic!("{text}"));

    let run = said["signedIn"].as_array().unwrap();
    assert_eq!(run[1]["result"]["outcome"], "signed_in", "{said}");
    assert!(
        run[3]["result"]["text"]
            .as_str()
            .unwrap()
            .contains("Welcome")
    );
    assert_eq!(run[4]["error"]["code"], "refused_origin_not_allowed");
    assert!(run[6]["result"]["width"].as_u64() > Some(0), "{}", run[6]);
    assert!(said["sent"].as_str().unwrap().contains("CANARY-pass"));
    for told in ["signedIn", "calls"] {
        assert!(!said[told].to_string().contains("CANARY"), "{told}");
    }
    let calls = said["calls"].to_string();
    assert!(!calls.contains("com.android.chrome"), "{calls}");
    assert_eq!(said["packets"], 0, "a page went round the door");
    let as_it_was = json!({ "flags": null, "debugged": "com.example.mine", "browser": null });
    assert_eq!(said["left"], as_it_was);

    for (case, code) in [
        ("stranger", "phone_failed"),
        ("other", "phone_failed"),
        ("old", "needs_setup"),
        ("lived_in", "phone_in_use"),
        ("busy", "phone_busy"),
    ] {
        assert_eq!(said[case]["error"]["code"], code, "{case}");
    }
    assert_eq!(said["visits"], json!([]), "the app's own tabs went out");
    assert_eq!(said["leftAfter"], as_it_was);
    assert_eq!(said["theirs"], "_ --theirs");
    assert_eq!(said["relay"], json!(["", "HTTP/1.1 101 In", ""]));
    let stayed_left_said_more = json!([true, false, false, true, false, false]);
    assert_eq!(said["guests"], stayed_left_said_more);

    assert_eq!(said["killed"], json!([]));
    assert_eq!(said["leftKilled"]["debugged"], "com.chrome.dev");
    let there = |name: &str| std::fs::read_to_string(state.join(name)).ok();
    assert!(there("flags").is_some() && there("browser").is_some());
    let adb = Some(state.join("adb"));
    let phone = phone::Phone::find(adb, "PHONE1", "com.chrome.dev", &state);
    assert!(phone.is_ok(), "{:?}", phone.err());
    assert_eq!(there("debugged").as_deref(), Some("com.example.mine"));
    assert_eq!(there("flags"), None);
    assert_eq!(there("browser"), None);
    assert_eq!(there("PHONE1.json"), None);
}

/// An `adb` with two phones on it: one that is open, one that is locked. Only they have a test browser.
fn two_phones() -> Option<PathBuf> {
    Some(std::env::temp_dir().join(format!("hq-two-phones-{}", std::process::id())))
}

#[test]
fn a_phone_is_found_by_its_id_for_one_lane_at_a_time_and_only_when_it_is_unlocked() {
    use std::os::unix::fs::PermissionsExt;
    let adb = two_phones().unwrap();
    let script = "#!/bin/sh\ncase \"$*\" in\n\
        'devices -l') printf 'List of devices attached\\nAAA1 device model:Pixel_9\\nBBB2 device model:Galaxy\\nCCC3 unauthorized\\nDDD4 device model:Bare\\n';;\n\
        '-s DDD4 shell pm list packages -e -U') printf 'package:com.android.chrome uid:10100\\npackage:com.chrome.dev.other uid:10101\\n';;\n\
        *'pm list packages -e -U') printf 'package:com.android.chrome uid:10100\\npackage:com.chrome.canary uid:10102,1010102\\n';;\n\
        *'dumpsys power') echo 'mWakefulness=Awake';;\n\
        '-s AAA1 shell dumpsys window policy') echo '  showing=false';;\n\
        *'dumpsys window policy') echo '  showing=true';;\nesac\n";
    std::fs::write(&adb, script).unwrap();
    std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o755)).unwrap();
    let notes = tempfile::tempdir().unwrap();
    let find =
        |id: &str, app: &str| phone::Phone::find(two_phones(), id, app, &notes.path().join("n"));
    let canary = "com.chrome.canary";
    let held = find("AAA1", canary).ok().unwrap();
    assert_eq!(held.name, "Pixel 9");
    assert_eq!(held.for_worker()["uid"], 10102);
    assert_eq!(find("AAA1", canary).err().unwrap().0, "phone_busy");
    drop(held);
    assert!(find("AAA1", canary).is_ok(), "free again");
    for _ in 0..2 {
        assert_eq!(find("BBB2", canary).err().unwrap().0, "phone_locked");
    }
    for (id, app) in [
        ("CCC3", canary),
        ("Pixel 9", canary),
        ("-s", canary),
        ("AAA1", "com.android.chrome"),
        ("AAA1", "com.chrome.dev"),
        ("AAA1", ""),
        ("DDD4", "com.chrome.dev"),
    ] {
        assert_eq!(find(id, app).err().unwrap().0, "no_phone", "{id} {app}");
    }
    let none = phone::Phone::find(None, "AAA1", canary, notes.path());
    assert_eq!(none.err().unwrap().0, "adb_missing");

    let (l, _d) = lanes_with(FAKE);
    let l = l.with_adb(two_phones);
    assert_eq!(l.list(&json!({}))["phones"], Value::Null);
    let there = l.list(&json!({ "phones": true, "holder": "helper:x" }));
    assert_eq!(
        there["phones"][0],
        json!({ "name": "Pixel 9", "id": "AAA1", "browser": { "app": canary, "name": "Chrome Canary" } })
    );
    assert_eq!(there["phones"].as_array().unwrap().len(), 3);
    assert_eq!(there["phones"][2]["browser"], Value::Null);
    // Our own engine draws no page on a phone, so it never opens one here in its place.
    let ours = l.open(&json!({ "target": "http://localhost:3000", "phone": "AAA1" }));
    assert_eq!(ours.unwrap_err().0, "unsupported");
    std::fs::remove_file(adb).unwrap();
}

/// A worker whose `pdf` answers with a file longer than one piece.
const WITH_FILE: &str = r#"printf '{"hello":"ekyuma","protocol":1,"version":"t"}\n'; while IFS= read -r l; do id=${l#*\"id\":}; id=${id%%[,\}]*}; case "$l" in *'"op":"init"'*) printf '{"id":%s,"ok":true,"result":{"profiles":0}}\n' "$id";; *'"op":"pdf"'*) printf '{"id":%s,"ok":true,"result":{"pdf":"' "$id"; head -c 700000 /dev/zero | tr '\0' A; printf '","pages":1}}\n';; *'"op":"log"'*) printf '{"id":%s,"ok":true,"result":{"events":[]}}\n' "$id";; *) printf '{"id":%s,"ok":true,"result":{"seen":true}}\n' "$id";; esac; done"#;

fn keeping(l: &Lanes, extra: Value) -> String {
    let mut p = json!({"target":"http://localhost:3000","keep_files":true});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    let opened = l.open(&p).unwrap();
    assert_eq!(opened["keep_files"], true);
    opened["lane"].as_str().unwrap().to_string()
}

#[test]
fn a_file_is_held_and_read_in_pieces() {
    let (l, _d) = lanes_with(WITH_FILE);
    let id = keeping(&l, json!({}));
    let ask = |request: Value| l.call(&json!({"lane": id, "request": request})).unwrap();
    let made = ask(json!({"op":"pdf"}));
    assert_eq!(made["result"]["held"], 700_000);
    assert!(made["result"].get("pdf").is_none(), "the bytes stay here");
    let first = ask(json!({"op":"piece","at":0}));
    let first = first["result"]["data"].as_str().unwrap().len();
    let rest = ask(json!({"op":"piece","at":first}));
    assert_eq!(
        first + rest["result"]["data"].as_str().unwrap().len(),
        700_000
    );
    assert_eq!(ask(json!({"op":"piece","at":700_000}))["ok"], false);
}

#[test]
fn files_and_branches_are_refused_where_they_cannot_be() {
    let (l, _d) = lanes_with(FAKE);
    let plain = open(&l);
    let why = |id: &str, request: Value| {
        let r = l.call(&json!({"lane": id, "request": request})).unwrap();
        assert_eq!(r["ok"], false, "{r}");
        r["error"]["message"].as_str().unwrap().to_string()
    };
    assert!(why(&plain, json!({"op":"pdf"})).contains("keep_files"));
    assert!(why(&plain, json!({"op":"download","file":1})).contains("keep_files"));
    let limited = keeping(&l, json!({"data_limit_kb": 50}));
    assert!(why(&limited, json!({"op":"fork"})).contains("data limit"));
    // A branch can be closed, the run itself cannot be closed this way, and a name is a name.
    for request in [
        json!({"op":"close"}),
        json!({"op":"close","branch":"b 1"}),
        json!({"op":"look","branch":7}),
    ] {
        let e = l
            .call(&json!({"lane": plain, "request": request}))
            .unwrap_err();
        assert_eq!(e.0, "bad_request", "{request}");
    }
    let closed = l
        .call(&json!({"lane": plain, "request": {"op":"close","branch":"b1"}}))
        .unwrap();
    assert_eq!(closed["ok"], true);
    let e = l
        .open(&json!({"target":"http://localhost:3000","engine":"chromium","keep_files":true}))
        .unwrap_err();
    assert_eq!(e.0, "unsupported");
}

/// `FAKE`, but a `wait` is answered only once the file `go` is there.
fn slow_waits(go: &std::path::Path) -> String {
    FAKE.replace(
        "case \"$l\" in ",
        &format!(
            "case \"$l\" in *'\"op\":\"wait\"'*) while [ ! -e '{}' ]; do sleep 0.02; done; printf '{{\"id\":%s,\"ok\":true,\"result\":{{}}}}\\n' \"$id\";; ",
            go.display()
        ),
    )
}

/// Waits until the lane is in the middle of a call.
fn until_busy(l: &Lanes, id: &str) {
    for _ in 0..500 {
        if l.lock().get(id).is_some_and(|lane| lane.busy > 0) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the call never reached the lane");
}

fn wait_on(l: &Lanes, id: &str) -> Result<Value, Failure> {
    l.call(&json!({"lane": id, "request": {"op": "wait", "ms": 1}}))
}

#[test]
fn a_busy_lane_is_still_counted_listed_and_takes_its_turn() {
    let dir = tempfile::tempdir().unwrap();
    let go = dir.path().join("go");
    let (l, files) = lanes_with(&slow_waits(&go));
    let slow = open(&l);
    for _ in 1..MAX_LANES {
        open(&l);
    }
    std::thread::scope(|s| {
        let first = s.spawn(|| wait_on(&l, &slow));
        until_busy(&l, &slow);
        let full = l.open(&json!({"target":"http://localhost:3000"}));
        assert_eq!(full.unwrap_err().0, "too_many_lanes");
        let listed = l.list(&json!({}));
        assert_eq!(listed["lanes"].as_array().unwrap().len(), MAX_LANES);
        l.tidy();
        assert_eq!(meta(&files, &slow)["state"], "running");
        let second = s.spawn(|| l.call(&json!({"lane": slow, "request": {"op": "snapshot"}})));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!second.is_finished(), "it waits for the first");
        std::fs::write(&go, "").unwrap();
        assert_eq!(first.join().unwrap().unwrap()["ok"], true);
        assert_eq!(second.join().unwrap().unwrap()["ok"], true);
    });
    assert_eq!(meta(&files, &slow)["steps_done"], 2);
    l.stop_all();
}

#[test]
fn stopping_a_lane_does_not_wait_for_its_call() {
    let dir = tempfile::tempdir().unwrap();
    let (l, files) = lanes_with(&slow_waits(&dir.path().join("never")));
    let id = open(&l);
    std::thread::scope(|s| {
        let stuck = s.spawn(|| wait_on(&l, &id));
        until_busy(&l, &id);
        let began = Instant::now();
        let done = l.close(&json!({"lane": id, "outcome": "stopped"})).unwrap();
        assert_eq!(done["state"], "stopped");
        assert_eq!(stuck.join().unwrap().unwrap_err().0, "lane_gone");
        assert!(began.elapsed() < Duration::from_secs(10));
    });
    assert_eq!(meta(&files, &id)["state"], "stopped");
}

#[test]
fn a_lane_that_is_starting_has_its_place_and_can_be_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let go = dir.path().join("go");
    let script = format!(
        "while [ ! -e '{}' ]; do sleep 0.02; done; {FAKE}",
        go.display()
    );
    let (l, _files) = lanes_with(&script);
    std::thread::scope(|s| {
        let start = || l.open(&json!({"target":"http://localhost:3000", "holder":"helper:one"}));
        let starts: Vec<_> = (0..MAX_PER_HOLDER).map(|_| s.spawn(start)).collect();
        let listed = loop {
            let listed = l.list(&json!({}))["lanes"].as_array().unwrap().clone();
            if listed.len() == MAX_PER_HOLDER {
                break listed;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(listed.iter().all(|lane| lane["state"] == "starting"));
        assert_eq!(start().unwrap_err().0, "too_many_lanes");
        let stopped = &listed[0]["id"];
        l.close(&json!({"lane": stopped, "outcome": "stopped"}))
            .unwrap();
        std::fs::write(&go, "").unwrap();
        let ends: Vec<_> = starts.into_iter().map(|t| t.join().unwrap()).collect();
        let refused: Vec<_> = ends.iter().filter_map(|e| e.as_ref().err()).collect();
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].0, "stopped");
    });
    let left = l.list(&json!({}))["lanes"].as_array().unwrap().len();
    assert_eq!(left, MAX_PER_HOLDER - 1);
    l.stop_all();
}

#[test]
fn test_files_are_few_small_plainly_named_and_only_for_our_engine() {
    let (l, _d) = lanes_with(FAKE);
    let open_with = |uploads: Value, engine: &str| {
        l.open(&json!({"target":"http://localhost:3000","engine":engine,"uploads":uploads}))
    };
    let one = json!([{"name":"a.csv","data":"YQ=="}]);
    let opened = open_with(one.clone(), "ekyuma").unwrap();
    assert_eq!(opened["uploads"], json!(["a.csv"]));
    for bad in [
        json!("a.csv"),
        json!([{"name":"../a","data":"YQ=="}]),
        json!([{"name":"a.csv"}]),
        json!([{"name":"a","data":"YQ=="},{"name":"a","data":"YQ=="}]),
        json!([{"name":"big","data":"A".repeat(90_000)}]),
    ] {
        assert_eq!(open_with(bad, "ekyuma").unwrap_err().0, "bad_request");
    }
    assert_eq!(open_with(one, "chromium").unwrap_err().0, "unsupported");
}
