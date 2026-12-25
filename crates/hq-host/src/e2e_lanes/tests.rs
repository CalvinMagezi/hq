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
fn at_most_eight_lanes_run_at_once() {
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
