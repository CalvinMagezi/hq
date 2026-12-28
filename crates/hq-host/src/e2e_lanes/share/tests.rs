use super::super::Lanes;
use serde_json::{Value, json};

/// A worker that says hello, then answers each request with the op it was sent.
const FAKE: &str = r#"printf '{"hello":"ekyuma","protocol":1,"version":"t"}\n'; while IFS= read -r l; do id=${l#*\"id\":}; id=${id%%[,\}]*}; op=${l#*\"op\":\"}; op=${op%%\"*}; case "$op" in init) printf '{"id":%s,"ok":true,"result":{"profiles":0}}\n' "$id";; log) printf '{"id":%s,"ok":true,"result":{"events":[]}}\n' "$id";; *) printf '{"id":%s,"ok":true,"result":{"sent":"%s"}}\n' "$id" "$op";; esac; done"#;

const ONE: &str = "agent:one";
const TWO: &str = "agent:two";

fn lanes() -> (Lanes, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let l = Lanes::new(
        dir.path().join("lanes"),
        dir.path().join("browser"),
        vec!["/bin/sh".into(), "-c".into(), FAKE.into()],
    );
    (l, dir)
}

fn open(l: &Lanes) -> String {
    l.open(&json!({"target":"http://localhost:3000","holder":ONE,"name":"ChatGPT"}))
        .unwrap()["lane"]
        .as_str()
        .unwrap()
        .to_string()
}

fn send(l: &Lanes, lane: &str, holder: &str, request: Value) -> Result<Value, &'static str> {
    l.call(&json!({"lane": lane, "holder": holder, "request": request}))
        .map_err(|e| e.0)
}

fn invite(l: &Lanes, lane: &str, role: &str) -> String {
    let r = send(l, lane, ONE, json!({"op":"share","role":role})).unwrap();
    r["result"]["invite"].as_str().unwrap().to_string()
}

fn join(l: &Lanes, lane: &str, holder: &str, name: &str, code: &str) -> Value {
    send(
        l,
        lane,
        holder,
        json!({"op":"join","invite":code,"name":name}),
    )
    .unwrap()
}

const CLICK: &str = r#"{"op":"act","action":{"type":"click","reference":"e1-a"}}"#;

fn click() -> Value {
    serde_json::from_str(CLICK).unwrap()
}

#[test]
fn a_watcher_reads_and_changes_nothing() {
    let (l, _dir) = lanes();
    let lane = open(&l);
    let code = invite(&l, &lane, "watch");
    join(&l, &lane, TWO, "Claude Duet", &code);
    for op in ["snapshot", "screenshot", "log", "problems", "usage"] {
        let r = send(&l, &lane, TWO, json!({ "op": op })).unwrap();
        assert_eq!(r["ok"], true, "{op}");
        assert_eq!(r["watching"], true, "{op}");
    }
    for request in [
        json!({"op":"open","url":"http://localhost:3000/a"}),
        click(),
        json!({"op":"sign_in"}),
        json!({"op":"wait","ms":100}),
        json!({"op":"network","network":"offline"}),
        json!({"op":"screenshot","reference":"e1-a"}),
        json!({"op":"fork"}),
        json!({"op":"pdf"}),
        json!({"op":"piece","at":0}),
        json!({"op":"close","branch":"b1"}),
    ] {
        let r = send(&l, &lane, TWO, request.clone()).unwrap();
        assert_eq!(r["error"]["code"], "not_your_turn", "{request}");
    }
    // A watcher cannot be handed the wheel, end the run or invite others.
    let r = send(&l, &lane, ONE, json!({"op":"pass","to":"Claude Duet"})).unwrap();
    assert_eq!(r["error"]["code"], "watcher");
    let end = l.close(&json!({"lane": lane, "holder": TWO}));
    assert_eq!(end.unwrap_err().0, "not_yours");
    let r = send(&l, &lane, TWO, json!({"op":"share"})).unwrap();
    assert_eq!(r["error"]["code"], "not_yours");
    let r = send(&l, &lane, TWO, json!({"op":"pass","to":"Claude Duet"})).unwrap();
    assert_eq!(r["error"]["code"], "not_yours");
}

#[test]
fn the_wheel_passes_and_every_change_is_under_the_name_that_made_it() {
    let (l, dir) = lanes();
    let lane = open(&l);
    let code = invite(&l, &lane, "drive");
    join(&l, &lane, TWO, "Claude Duet", &code);
    assert_eq!(send(&l, &lane, ONE, click()).unwrap()["ok"], true);
    send(&l, &lane, ONE, json!({"op":"pass","to":"claude duet"})).unwrap();
    let r = send(&l, &lane, ONE, click()).unwrap();
    assert_eq!(r["error"]["code"], "not_your_turn");
    assert_eq!(send(&l, &lane, TWO, click()).unwrap()["ok"], true);
    // The owner takes it back with no name.
    send(&l, &lane, ONE, json!({"op":"pass"})).unwrap();
    let r = send(&l, &lane, TWO, click()).unwrap();
    assert_eq!(r["error"]["code"], "not_your_turn");

    let who = send(&l, &lane, TWO, json!({"op":"who"})).unwrap();
    let did: Vec<String> = who["result"]["did"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            format!(
                "{}: {}",
                d["who"].as_str().unwrap(),
                d["step"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        did,
        [
            "Claude Duet: joined",
            "ChatGPT: act click",
            "ChatGPT: passed the wheel to Claude Duet",
            "Claude Duet: act click",
            "ChatGPT: passed the wheel to ChatGPT",
        ]
    );
    let done = l.close(&json!({"lane": lane, "holder": ONE})).unwrap();
    assert_eq!(done["did"].as_array().unwrap().len(), 5);
    let kept = dir.path().join("browser/runs").join(&lane).join("who.json");
    assert!(
        std::fs::read_to_string(kept)
            .unwrap()
            .contains("Claude Duet")
    );
}

#[test]
fn a_run_nobody_joined_says_nothing_of_who() {
    let (l, _dir) = lanes();
    let lane = open(&l);
    send(&l, &lane, ONE, click()).unwrap();
    let done = l.close(&json!({"lane": lane, "holder": ONE})).unwrap();
    assert!(done.get("did").is_none());
}

#[test]
fn an_invite_is_good_once_and_nobody_gets_in_without_one() {
    let (l, _dir) = lanes();
    let lane = open(&l);
    for request in [
        json!({"op":"snapshot"}),
        json!({"op":"who"}),
        json!({"op":"join","invite":"guess","name":"x"}),
        json!({"op":"invite","invite":""}),
        json!({"op":"leave"}),
    ] {
        assert_eq!(
            send(&l, &lane, TWO, request.clone()),
            Err("no_lane"),
            "{request}"
        );
    }
    let code = invite(&l, &lane, "watch");
    // Looking at an invite does not use it up, and says what the run may reach.
    let facts = send(&l, &lane, TWO, json!({"op":"invite","invite":code})).unwrap();
    assert_eq!(facts["result"]["owner"], "ChatGPT");
    assert_eq!(facts["result"]["role"], "watch");
    assert_eq!(
        facts["result"]["run"]["addresses"],
        json!(["http://localhost:3000"])
    );
    join(&l, &lane, TWO, "Claude Duet", &code);
    assert_eq!(
        send(
            &l,
            &lane,
            "agent:three",
            json!({"op":"join","invite":code,"name":"z"})
        ),
        Err("no_lane")
    );
    // Each sees only the lanes they are on.
    let seen = |h: &str| {
        l.list(&json!({"holder": h}))["lanes"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!((seen(TWO), seen("agent:three")), (1, 0));
}

#[test]
fn a_run_holds_four_and_two_of_a_name_stay_apart() {
    let (l, _dir) = lanes();
    let lane = open(&l);
    for holder in [TWO, "agent:three", "agent:four"] {
        let code = invite(&l, &lane, "drive");
        join(&l, &lane, holder, "ChatGPT", &code);
    }
    let r = send(&l, &lane, ONE, json!({"op":"share"})).unwrap();
    assert_eq!(r["error"]["code"], "full");
    let who = send(&l, &lane, ONE, json!({"op":"who"})).unwrap();
    let names: Vec<&str> = who["result"]["seats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["ChatGPT", "ChatGPT 2", "ChatGPT 3", "ChatGPT 4"]);
}

#[test]
fn take_over_hands_the_wheel_and_leaving_hands_over_the_run() {
    let (l, _dir) = lanes();
    let lane = open(&l);
    let r = send(&l, &lane, ONE, json!({"op":"leave"})).unwrap();
    assert_eq!(r["error"]["code"], "owner");
    let code = invite(&l, &lane, "take_over");
    let who = join(&l, &lane, TWO, "Claude Duet", &code);
    assert_eq!(who["result"]["you_have_the_wheel"], true);
    assert_eq!(
        send(&l, &lane, ONE, json!({"op":"leave"})).unwrap()["ok"],
        true
    );
    assert_eq!(
        send(&l, &lane, ONE, json!({"op":"snapshot"})),
        Err("no_lane")
    );
    let who = send(&l, &lane, TWO, json!({"op":"who"})).unwrap();
    assert_eq!(who["result"]["you_own_it"], true);
    assert_eq!(
        l.close(&json!({"lane": lane, "holder": TWO})).unwrap()["closed"],
        lane
    );
}

#[test]
fn the_owner_can_remove_a_seat_and_gets_the_wheel_back() {
    let (l, _dir) = lanes();
    let lane = open(&l);
    let code = invite(&l, &lane, "take_over");
    join(&l, &lane, TWO, "Claude Duet", &code);
    let r = send(&l, &lane, TWO, json!({"op":"leave","who":"ChatGPT"})).unwrap();
    assert_eq!(r["error"]["code"], "not_yours");
    send(&l, &lane, ONE, json!({"op":"leave","who":"Claude Duet"})).unwrap();
    assert_eq!(
        send(&l, &lane, TWO, json!({"op":"snapshot"})),
        Err("no_lane")
    );
    assert_eq!(send(&l, &lane, ONE, click()).unwrap()["ok"], true);
}

#[test]
fn changes_after_somebody_else_looked_is_the_whole_page() {
    let (l, _dir) = lanes();
    let lane = open(&l);
    let code = invite(&l, &lane, "watch");
    join(&l, &lane, TWO, "Claude Duet", &code);
    let changes =
        |holder: &str| send(&l, &lane, holder, json!({"op":"diff"})).unwrap()["result"].clone();
    send(&l, &lane, ONE, json!({"op":"snapshot"})).unwrap();
    assert_eq!(changes(ONE)["sent"], "diff");
    send(&l, &lane, TWO, json!({"op":"snapshot"})).unwrap();
    let mine = changes(ONE);
    assert_eq!(
        (mine["sent"].as_str(), mine["whole_page"].as_bool()),
        (Some("snapshot"), Some(true))
    );
    assert_eq!(changes(ONE)["sent"], "diff");
}

#[test]
fn a_run_with_a_login_kept_on_the_computer_is_not_shared() {
    use std::os::unix::fs::PermissionsExt;
    let (l, dir) = lanes();
    let profiles = dir.path().join("browser/profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    let file = profiles.join("demo.json");
    std::fs::write(
        &file,
        json!({"name":"demo","origins":[],"secrets":{}}).to_string(),
    )
    .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let lane = l
        .open(&json!({"target":"http://localhost:3000","profiles":["demo"]}))
        .unwrap()["lane"]
        .as_str()
        .unwrap()
        .to_string();
    let r = send(&l, &lane, "hq", json!({"op":"share"})).unwrap();
    assert_eq!(r["error"]["code"], "private_run");
}

#[test]
fn who_did_what_is_kept_when_a_run_is_stopped_for_sitting_idle() {
    let (l, dir) = lanes();
    let lane = open(&l);
    let code = invite(&l, &lane, "watch");
    join(&l, &lane, TWO, "Claude Duet", &code);
    l.lock().get_mut(&lane).unwrap().last_used =
        std::time::Instant::now() - std::time::Duration::from_secs(super::super::IDLE_SECS + 5);
    l.tidy();
    let kept = dir.path().join("browser/runs").join(&lane).join("who.json");
    assert!(std::fs::read_to_string(kept).unwrap().contains("joined"));
}

#[test]
fn a_seat_taken_away_while_its_call_waits_leaves_the_lane_idle() {
    let (l, _dir) = lanes();
    let lane = open(&l);
    let code = invite(&l, &lane, "watch");
    join(&l, &lane, TWO, "Claude Duet", &code);
    let worker = std::sync::Arc::clone(&l.lock().get(&lane).unwrap().worker);
    std::thread::scope(|s| {
        // Somebody's slow call holds the pipes, and the watcher's look waits behind it.
        let held = super::super::held(&worker.pipes);
        let look = s.spawn(|| send(&l, &lane, TWO, json!({"op":"snapshot"})));
        while l.lock().get(&lane).unwrap().busy == 0 {
            std::thread::yield_now();
        }
        let gone = send(&l, &lane, ONE, json!({"op":"leave","who":"Claude Duet"}));
        assert_eq!(gone.unwrap()["ok"], true);
        drop(held);
        assert_eq!(look.join().unwrap(), Err("no_lane"));
    });
    assert_eq!(l.lock().get(&lane).unwrap().busy, 0);
}
