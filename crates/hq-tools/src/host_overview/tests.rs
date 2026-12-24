use super::*;
use crate::agent_host::scripted::ScriptedHost;
use chrono::TimeZone;
use hq_core::quota::{LaneQuota, QuotaWindow, WindowKind};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

/// A host script that answers `status`, `agent list` and `quota` from files beside it. A `down`
/// file makes every call fail, `slow` makes `status` hang, `quota_fail` fails only `quota`.
struct Fake {
    dir: tempfile::TempDir,
}

impl Fake {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let script = r#"#!/bin/sh
d="$(dirname "$0")"
if [ -e "$d/down" ]; then echo '{"error":{"code":"gone","message":"offline"}}' >&2; exit 1; fi
case "$1" in
  status) [ -e "$d/slow" ] && sleep 20; echo "version: 9.9.9" ;;
  agent) cat "$d/agents.json" ;;
  quota)
    if [ -e "$d/quota_fail" ]; then echo '{"error":{"code":"boom","message":"quota broke"}}' >&2; exit 1; fi
    cat "$d/quota.json" ;;
  desk)
    if [ -e "$d/desk.json" ]; then cat "$d/desk.json"; else echo '{"error":{"code":"unknown_method","message":"no method"}}' >&2; exit 1; fi ;;
esac
"#;
        let path = dir.path().join("host");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let fake = Self { dir };
        fake.write(
            "agents.json",
            json!({ "result": { "agents": [{
                "name": "w1", "agent": "claude", "agent_status": "idle",
                "pane_id": "p1", "workspace_id": "w1", "cwd": "/work"
            }] } }),
        );
        fake.say(&[reading("claude", 40.0, Utc::now())]);
        fake
    }
    fn write(&self, file: &str, body: Value) {
        std::fs::write(self.dir.path().join(file), body.to_string()).unwrap();
    }
    fn say(&self, readings: &[LaneQuota]) {
        self.write("quota.json", json!({ "result": { "quotas": readings } }));
    }
    fn flag(&self, name: &str) {
        std::fs::write(self.dir.path().join(name), "").unwrap();
    }
    fn host(&self, name: &str) -> Host {
        Arc::new(
            ScriptedHost::new(self.dir.path().join("host"))
                .named(name)
                .with_command_timeout(Duration::from_secs(30)),
        )
    }
}

fn reading(lane: &str, used: f64, observed: DateTime<Utc>) -> LaneQuota {
    LaneQuota {
        lane: lane.into(),
        account: None,
        windows: vec![QuotaWindow {
            pool: None,
            label: "week".into(),
            kind: WindowKind::Weekly,
            used_percent: Some(used),
            remaining: None,
            resets_at: Some(Utc::now() + chrono::Duration::days(3)),
        }],
        source: QuotaSource::Api,
        observed_at: observed,
        confidence: Confidence::Live,
        reason: None,
    }
}

fn unknown(lane: &str) -> LaneQuota {
    LaneQuota::unknown(lane, QuotaSource::Cli, "no login on this machine")
}

fn inputs(db: &Arc<Database>, refresh: bool, per_host: Duration) -> Inputs {
    Inputs {
        db: db.clone(),
        cfg: HqConfig::default(),
        refresh,
        bounds: Bounds {
            per_host,
            overall: OVERALL_BOUND,
        },
    }
}

fn row<'a>(out: &'a Value, host: &str) -> &'a Value {
    out["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["host"] == host)
        .unwrap()
}

fn statuses(row: &Value) -> Vec<(String, String)> {
    row["quota"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["lane"].as_str().unwrap().to_string(),
                r["status"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn a_reachable_host_reports_version_agents_and_live_quota() {
    let db = Arc::new(Database::open_memory().unwrap());
    let fake = Fake::new();
    let out = overview(vec![fake.host("laptop")], &inputs(&db, true, HOST_TIMEOUT));
    let r = row(&out, "laptop");
    assert_eq!(r["reachability"], "reachable");
    assert_eq!(r["version"], "9.9.9");
    assert!(r["checked_at"].is_string());
    assert_eq!(r["agents"][0]["kind"], "claude");
    assert_eq!(statuses(r), [("claude".into(), "available".into())]);
    let q = &r["quota"]["rows"][0];
    assert_eq!(q["units"], "percent_used");
    assert_eq!(q["source"], "api");
    assert!(q["observed_at"].is_string());
    // The scripted host cannot say what is installed, so it never claims anything.
    assert!(
        r["harnesses"]
            .as_array()
            .unwrap()
            .iter()
            .all(|h| h["installed"] == "unknown")
    );
}

#[test]
fn an_unreachable_host_is_named_and_keeps_its_stored_quota_stale() {
    let db = Arc::new(Database::open_memory().unwrap());
    let (up, down) = (Fake::new(), Fake::new());
    overview(vec![down.host("laptop")], &inputs(&db, true, HOST_TIMEOUT));
    let gone: Host = Arc::new(ScriptedHost::new("/nonexistent/hq-host").named("laptop"));
    let started = Instant::now();
    let out = overview(vec![up.host("vps"), gone], &inputs(&db, true, HOST_TIMEOUT));
    assert!(started.elapsed() < Duration::from_secs(10));
    let laptop = row(&out, "laptop");
    assert_eq!(laptop["reachability"], "unreachable");
    assert!(laptop["reason"].as_str().unwrap().len() < 300);
    assert!(laptop["agents"].is_null());
    assert_eq!(statuses(laptop), [("claude".into(), "stale".into())]);
    let vps = row(&out, "vps");
    assert_eq!(vps["reachability"], "reachable");
    assert_eq!(statuses(vps), [("claude".into(), "available".into())]);
}

#[test]
fn a_host_that_hangs_is_unknown_within_the_bound_and_does_not_hide_the_rest() {
    let db = Arc::new(Database::open_memory().unwrap());
    let (ok, hung) = (Fake::new(), Fake::new());
    hung.flag("slow");
    let started = Instant::now();
    let out = overview(
        vec![hung.host("laptop"), ok.host("vps")],
        &inputs(&db, true, Duration::from_secs(4)),
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    let laptop = row(&out, "laptop");
    assert_eq!(laptop["reachability"], "unknown");
    assert_eq!(laptop["reason"], TIMED_OUT);
    assert!(laptop["agents"].is_null());
    assert_eq!(row(&out, "vps")["reachability"], "reachable");
}

#[test]
fn the_overall_bound_caps_a_longer_per_host_limit() {
    let bounds = Bounds {
        per_host: Duration::from_secs(60),
        overall: Duration::from_secs(5),
    };
    assert_eq!(bounds.effective(), Duration::from_secs(5));
}

#[test]
fn one_lane_that_cannot_be_read_does_not_drop_the_others() {
    let db = Arc::new(Database::open_memory().unwrap());
    let fake = Fake::new();
    fake.say(&[reading("claude", 40.0, Utc::now()), unknown("codex")]);
    let out = overview(vec![fake.host("laptop")], &inputs(&db, true, HOST_TIMEOUT));
    let r = row(&out, "laptop");
    assert_eq!(
        statuses(r),
        [
            ("claude".into(), "available".into()),
            ("codex".into(), "check_failed".into())
        ]
    );
    let failed = &r["quota"]["rows"][1];
    assert!(failed["used"].is_null() && failed["reason"].is_string());
}

#[test]
fn a_quota_call_that_fails_keeps_agents_and_marks_the_last_reading_stale() {
    let db = Arc::new(Database::open_memory().unwrap());
    let fake = Fake::new();
    overview(vec![fake.host("laptop")], &inputs(&db, true, HOST_TIMEOUT));
    fake.flag("quota_fail");
    let out = overview(vec![fake.host("laptop")], &inputs(&db, true, HOST_TIMEOUT));
    let r = row(&out, "laptop");
    assert_eq!(r["reachability"], "reachable");
    assert_eq!(r["agents"].as_array().unwrap().len(), 1);
    assert_eq!(statuses(r), [("claude".into(), "stale".into())]);
    assert!(r["quota"]["host_error"].is_string());
}

#[test]
fn a_ledger_lane_is_not_exposed_rather_than_failed() {
    let db = Arc::new(Database::open_memory().unwrap());
    let fake = Fake::new();
    fake.say(&[LaneQuota::unknown(
        "cursor",
        QuotaSource::Ledger,
        "no balance API",
    )]);
    let out = overview(vec![fake.host("laptop")], &inputs(&db, true, HOST_TIMEOUT));
    assert_eq!(
        statuses(row(&out, "laptop")),
        [("cursor".into(), "not_exposed".into())]
    );
}

#[test]
fn an_old_reading_is_never_available() {
    let now = Utc.with_ymd_and_hms(2026, 11, 15, 12, 0, 0).unwrap();
    let cfg = HqConfig::default();
    let q = reading("claude", 10.0, now - chrono::Duration::hours(6));
    let view = LaneView::from_reading("laptop", q, now, &cfg.quota);
    let max_age = chrono::Duration::minutes(cfg.quota.interval_minutes as i64);
    assert_eq!(quota_status(&view, false, max_age), QuotaStatus::Stale);
}

#[test]
fn the_desk_of_a_computer_with_the_desktop_app_comes_along() {
    let db = Arc::new(Database::open_memory().unwrap());
    let fake = Fake::new();
    fake.write(
        "desk.json",
        json!({ "result": {
            "app": "running", "agents_waiting_for_you": 1, "agents_working": 0,
            "spaces": [{ "name": "app", "folder": "/Users/alice/app", "stale": false,
                "panes": [{ "folder": "/Users/alice/app", "agent": "claude", "state": "blocked", "for": "12 min" }] }]
        } }),
    );
    let out = overview(vec![fake.host("laptop")], &inputs(&db, false, HOST_TIMEOUT));
    let desk = &row(&out, "laptop")["desk"];
    assert_eq!(desk["app"], "running");
    assert_eq!(desk["spaces"][0]["panes"][0]["state"], "blocked");
}

#[test]
fn a_host_too_old_for_the_desk_says_so_and_a_down_host_says_nothing() {
    let db = Arc::new(Database::open_memory().unwrap());
    let fake = Fake::new();
    let out = overview(vec![fake.host("laptop")], &inputs(&db, false, HOST_TIMEOUT));
    let desk = &row(&out, "laptop")["desk"];
    assert_eq!(desk["app"], "unknown");
    assert!(desk["reason"].as_str().unwrap().contains("host_update"));

    let down = Fake::new();
    down.flag("down");
    let out = overview(vec![down.host("off")], &inputs(&db, false, HOST_TIMEOUT));
    assert_eq!(row(&out, "off")["desk"], Value::Null);
}

#[test]
fn where_the_app_is_the_overview_names_the_host_that_shows_its_terminals() {
    let running = with_terminals_host(json!({ "app": "running" }), "mac");
    assert_eq!(running["terminals_host"], "mac:desk");
    let stale = with_terminals_host(json!({ "app": "stale" }), "mac");
    assert_eq!(stale["terminals_host"], "mac:desk");
    for quiet in [
        json!({ "app": "not_running" }),
        json!({ "app": "unknown" }),
        Value::Null,
    ] {
        assert!(
            with_terminals_host(quiet, "mac")
                .get("terminals_host")
                .is_none()
        );
    }
}

#[test]
fn the_phone_hub_is_its_own_row_not_a_host_that_failed_to_answer() {
    let db = Arc::new(Database::open_memory().unwrap());
    let native: Host = Arc::new(ScriptedHost::new("/nonexistent/hq-host").named("native"));
    let up = Fake::new();
    let started = Instant::now();
    let out = overview_on(
        vec![native.clone(), up.host("laptop")],
        &inputs(&db, true, HOST_TIMEOUT),
        true,
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    let r = row(&out, "native");
    assert_eq!(r["reachability"], "this_device");
    let why = r["reason"].as_str().unwrap();
    assert!(
        why.contains("phone") && !why.contains("operator token"),
        "{why}"
    );
    assert!(r["agents"].is_null() && r["reason_kind"].is_null());
    // It was never asked, so the registry holds no false "silent" row for it.
    assert!(
        hq_db::machines::get(&db, "native").unwrap().is_none(),
        "a phone hub's native host must not be recorded as a machine that went quiet"
    );
    // On a computer the same name is an ordinary host and is asked.
    let out = overview_on(vec![native], &inputs(&db, false, HOST_TIMEOUT), false);
    assert_eq!(row(&out, "native")["reachability"], "unreachable");
}

#[test]
fn an_unreachable_host_names_its_reason_from_a_closed_list_and_a_host_too_old_says_so() {
    let db = Arc::new(Database::open_memory().unwrap());
    // One that never answered: the host row names why, from the closed list.
    let gone: Host = Arc::new(ScriptedHost::new("/nonexistent/hq-host").named("air"));
    let out = overview_on(vec![gone], &inputs(&db, false, HOST_TIMEOUT), false);
    assert!(row(&out, "air")["reason_kind"].is_string());
    // A machine that has never answered a look is `not_reported`, with a way to remove it.
    crate::machines::record(
        &db,
        "ghost",
        "ghost",
        &crate::machines::Reading::Silent,
        1000,
    );
    let out = overview_on(vec![], &inputs(&db, false, HOST_TIMEOUT), false);
    let m = &out["machines"][0];
    assert_eq!(m["id"], "ghost");
    assert_eq!(m["status"], "not_reported");
    assert!(
        m["next_step"]
            .as_str()
            .unwrap()
            .contains("hq machines forget ghost")
    );

    // One that answers but cannot report facts (the Fake host has no `facts`): too old.
    let old = Fake::new();
    let out = overview_on(
        vec![old.host("laptop")],
        &inputs(&db, true, HOST_TIMEOUT),
        false,
    );
    let m = out["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "laptop")
        .unwrap();
    assert_eq!(m["status"], "unsupported");
    let why = m["why"].as_str().unwrap();
    assert!(why.contains("9.9.9"), "names the build it runs: {why}");
    assert!(m["next_step"].as_str().unwrap().contains("host_update"));
}

#[test]
fn an_outside_agent_sees_which_machines_answer_and_not_their_state() {
    let mut out = json!({
        "machines": [{
            "id": "laptop", "name": "laptop", "kind": "laptop", "status": "ok",
            "reachable": true, "last_seen": 5, "why": "Answered its last look.",
            "facts": {"battery_percent": 40}, "breaches": ["Battery low."],
        }],
        "hosts": [],
    });
    withhold_machine_state(&mut out);
    let m = out["machines"][0].as_object().unwrap();
    assert!(!m.contains_key("facts") && !m.contains_key("breaches"));
    assert_eq!(m["status"], "ok");
    assert!(
        out["machine_state"]
            .as_str()
            .unwrap()
            .contains("device_state")
    );
}
