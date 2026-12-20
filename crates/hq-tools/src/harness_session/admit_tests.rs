use super::*;
use chrono::Duration;
use hq_core::config::HarnessProfileConfig;
use hq_core::quota::{Confidence, LaneQuota, QuotaSource, QuotaWindow, WindowKind};
use hq_db::harness_sessions_registry::{NewSession, Placement};
use hq_db::lane_quota_samples as store;

const HOST: &str = "laptop";

fn session(db: &Database, id: &str, harness: &str, parent: Option<&str>) {
    db.with_conn(|c| {
        registry::insert(
            c,
            &NewSession {
                id,
                harness,
                label: "work",
                cwd: "/tmp/repo",
                mission_id: None,
                placement: Placement {
                    host: HOST,
                    agent_name: id,
                    workspace_id: "w",
                    pane_id: "w:p",
                },
                purpose: None,
            },
        )?;
        if let Some(p) = parent {
            c.execute(
                "UPDATE harness_sessions SET parent_session_id = ?2 WHERE id = ?1",
                rusqlite::params![id, p],
            )?;
        }
        Ok(())
    })
    .unwrap();
}

fn many(db: &Database, n: usize) {
    for i in 0..n {
        session(db, &format!("s{i}"), "claude-code", None);
    }
}

fn run_row(db: &Database, id: &str, status: &str) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO subagent_runs (run_id, child_id, goal, exec_status, started_at, last_activity_at)
             VALUES (?1, ?1, 'look', ?2, 1, 1)",
            rusqlite::params![id, status],
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_helper_past_the_ceiling_waits_and_the_error_says_so() {
    let db = Database::open_memory().unwrap();
    many(&db, 3);
    let err = claim(&db, 3, None).unwrap_err().to_string();
    assert!(
        err.contains(WAIT_WORDS) && err.contains("agent_host.max_live_helpers"),
        "{err}"
    );
    assert!(
        super::super::choose::is_lane_wait(&err),
        "the pipeline's refill queue retries it"
    );
    assert!(claim(&db, 4, None).is_ok());
}

#[test]
fn sessions_and_in_process_runs_share_one_count() {
    let db = Database::open_memory().unwrap();
    many(&db, 2);
    run_row(&db, "r1", "running");
    assert!(
        claim(&db, 3, None).is_err(),
        "2 sessions + 1 run is already 3"
    );
    assert!(claim(&db, 4, None).is_ok());
}

#[test]
fn a_start_in_flight_holds_its_slot_until_it_is_dropped() {
    let db = Database::open_memory().unwrap();
    many(&db, 2);
    let first = claim(&db, 3, None).unwrap();
    assert!(claim(&db, 3, None).is_err(), "the last slot is taken");
    drop(first);
    assert!(claim(&db, 3, None).is_ok());
}

#[test]
fn idle_done_and_desktop_panes_cost_no_slot_and_a_resume_is_not_counted_twice() {
    let db = Database::open_memory().unwrap();
    many(&db, 3);
    db.with_conn(|c| {
        c.execute(
            "UPDATE harness_sessions SET last_agent_status = 'idle' WHERE id = 's0'",
            [],
        )?;
        c.execute(
            "UPDATE harness_sessions SET last_agent_status = 'done' WHERE id = 's1'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(
        claim(&db, 2, None).is_ok(),
        "one active session leaves room under 2"
    );
    // The session being resumed is itself marked running: it must not take its own slot.
    assert!(claim(&db, 1, Some("s2")).is_ok());
    assert!(claim(&db, 1, None).is_err());
}

#[test]
fn an_in_process_child_starts_only_with_room_and_is_then_counted() {
    let db = Database::open_memory().unwrap();
    many(&db, 1);
    run_row(&db, "r1", "queued");
    run_row(&db, "r2", "queued");
    let mark = |id: &'static str| {
        let db = &db;
        move || {
            db.with_conn(|c| hq_db::subagent_runs::mark_running(c, id, 5, 60))
                .unwrap();
        }
    };
    assert!(
        start_in_process(&db, 2, mark("r1")),
        "1 session + 0 runs leaves room"
    );
    assert!(!start_in_process(&db, 2, mark("r2")), "now it is full");
    let status: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT exec_status FROM subagent_runs WHERE run_id = 'r2'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(
        status, "queued",
        "a child that had to wait was not marked running"
    );
}

fn quota_reading(db: &Database, lane: &str, used: f64) {
    let q = LaneQuota {
        lane: lane.into(),
        account: None,
        windows: vec![QuotaWindow {
            pool: None,
            label: "week".into(),
            kind: WindowKind::Weekly,
            used_percent: Some(used),
            remaining: None,
            resets_at: Some(Utc::now() + Duration::days(2)),
        }],
        source: QuotaSource::Api,
        observed_at: Utc::now() - Duration::minutes(1),
        confidence: Confidence::Live,
        reason: None,
    };
    db.with_conn(|c| store::insert(c, HOST, &q)).unwrap();
}

/// `claude-code` falls back to `codex`, then `cursor`.
fn cfg() -> HqConfig {
    let mut cfg = HqConfig::default();
    cfg.agent_host.harness_profiles.insert(
        "claude-code".into(),
        HarnessProfileConfig {
            base: "claude-code".into(),
            fallback: vec!["codex".into(), "cursor".into()],
            ..Default::default()
        },
    );
    cfg
}

fn lanes(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

#[test]
fn a_delegation_to_a_lane_at_its_quota_moves_like_a_plain_spawn() {
    let db = Database::open_memory().unwrap();
    quota_reading(&db, "claude", 97.0);
    let lane = delegation_lane(
        &db,
        &cfg(),
        HOST,
        "claude-code",
        &lanes(&["claude-code", "codex"]),
    )
    .unwrap();
    assert_eq!(lane.harness, "codex");
    let (from, why) = lane.moved_from.expect("says where it came from");
    assert_eq!(from, "claude-code");
    assert!(why.contains("quota"), "{why}");
}

#[test]
fn a_fallback_the_delegator_may_not_use_is_passed_over() {
    let db = Database::open_memory().unwrap();
    quota_reading(&db, "claude", 97.0);
    quota_reading(&db, "codex", 99.0);
    // `cursor` is next in line but the owner opened only codex to teams, and codex is at its line
    // too: nothing usable is open, so the start stays on the lane asked for, with a warning.
    let lane = delegation_lane(
        &db,
        &cfg(),
        HOST,
        "claude-code",
        &lanes(&["claude-code", "codex"]),
    )
    .unwrap();
    assert_eq!(lane.harness, "claude-code");
    assert!(lane.moved_from.is_none());
    assert_eq!(lane.warning.unwrap()["lane"], "claude");
}

#[test]
fn a_lane_with_room_and_no_readings_is_left_alone() {
    let db = Database::open_memory().unwrap();
    let lane = delegation_lane(&db, &cfg(), HOST, "claude-code", &lanes(&["claude-code"])).unwrap();
    assert_eq!(
        (lane.harness.as_str(), lane.moved_from, lane.warning),
        ("claude-code", None, None)
    );
}

#[test]
fn a_lane_cap_counts_team_members_and_a_full_lane_is_passed_over() {
    let db = Database::open_memory().unwrap();
    session(&db, "root", "codex", None);
    session(&db, "w1", "claude-code", Some("root"));
    session(&db, "w2", "claude-code", Some("root"));
    let mut cfg = cfg();
    cfg.agent_host
        .spawn_limits
        .max_live_per_harness
        .insert("claude-code".into(), 2);
    let lane = delegation_lane(
        &db,
        &cfg,
        HOST,
        "claude-code",
        &lanes(&["claude-code", "codex"]),
    )
    .unwrap();
    assert_eq!(
        lane.harness, "codex",
        "two team members already fill claude-code"
    );
    assert!(
        lane.moved_from
            .unwrap()
            .1
            .contains("lane claude-code is full")
    );
}

#[test]
fn when_every_lane_the_team_may_use_is_full_the_delegation_waits() {
    let db = Database::open_memory().unwrap();
    session(&db, "w1", "claude-code", Some("root"));
    let mut cfg = cfg();
    cfg.agent_host
        .spawn_limits
        .max_live_per_harness
        .insert("claude-code".into(), 1);
    let err = delegation_lane(&db, &cfg, HOST, "claude-code", &lanes(&["claude-code"]))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains(WAIT_WORDS) && err.contains("lane claude-code is full"),
        "{err}"
    );
}

#[test]
fn a_started_helper_joins_its_roots_team_once() {
    let db = Arc::new(Database::open_memory().unwrap());
    session(&db, "root", "claude-code", None);
    session(&db, "w1", "codex", Some("root"));
    session(&db, "w2", "codex", Some("root"));
    let first = join_team(&db, "root", "w1").unwrap();
    let second = join_team(&db, "root", "w2").unwrap();
    assert_eq!(first, second);
    let of = |id: &str| db.with_conn(|c| hq_db::teams::of_session(c, id)).unwrap();
    assert_eq!(
        (of("root"), of("w1"), of("w2")),
        (Some(first.clone()), Some(first.clone()), Some(first))
    );
}

mod at_the_launch {
    use super::*;
    use crate::harness_session::brain_guard::tests::WithConfig;
    use crate::harness_session::tests::{CREATED, OK, calls, fake_host, harness, launch};

    fn at_most(n: u32) -> WithConfig {
        let mut cfg = HqConfig::default();
        cfg.agent_host.max_live_helpers = n;
        WithConfig::new(cfg)
    }

    #[tokio::test]
    async fn a_start_past_the_ceiling_waits_and_touches_no_host() {
        let _cfg = at_most(1);
        let (dir, host) = fake_host(&[
            ("workspace create", CREATED.into(), None),
            ("agent start", OK.into(), None),
        ]);
        let db = Arc::new(Database::open_memory().unwrap());
        session(&db, "busy", "claude-code", None);
        let err = crate::harness_session::launch::launch_session(
            &db,
            &harness("claude-code"),
            launch(host, "hs-new", Some("go")),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains(WAIT_WORDS), "{err}");
        assert_eq!(calls(&dir), "", "nothing reached the host");
    }

    #[tokio::test]
    async fn a_refused_start_leaves_no_session_row_with_a_parent_or_without() {
        // Delegations, reviews, handoffs and stack jobs all end in `launch_session`, and
        // `tests/spawn_choke_point.rs` fails when a new start path does not. This pins the part
        // that matters: a start the ceiling refuses leaves no session row behind.
        let _cfg = at_most(1);
        let db = Arc::new(Database::open_memory().unwrap());
        session(&db, "busy", "claude-code", None);
        for (id, parent) in [("hs-del", Some(("busy", 1))), ("hs-rev", None)] {
            let (_dir, host) = fake_host(&[("workspace create", CREATED.into(), None)]);
            let mut l = launch(host, id, Some("go"));
            l.parent = parent;
            assert!(
                crate::harness_session::launch::launch_session(&db, &harness("claude-code"), l)
                    .await
                    .is_err()
            );
            assert!(db.with_conn(|c| registry::get(c, id)).unwrap().is_none());
        }
    }

    #[tokio::test]
    async fn a_resume_does_not_take_a_second_slot_for_the_session_it_brings_back() {
        let _cfg = at_most(1);
        let (_dir, host) = fake_host(&[
            ("workspace create", CREATED.into(), None),
            ("agent start", OK.into(), None),
        ]);
        let db = Arc::new(Database::open_memory().unwrap());
        // The one slot is the session being resumed itself.
        session(&db, "hs-r", "claude-code", None);
        let mut l = launch(host, "hs-r", Some("carry on"));
        l.resuming = true;
        let result =
            crate::harness_session::launch::launch_session(&db, &harness("claude-code"), l).await;
        let wait = result.err().map(|e| e.to_string().contains(WAIT_WORDS));
        assert_ne!(
            wait,
            Some(true),
            "the ceiling must not refuse a session's own resume"
        );
    }
}

/// A charter says how many helpers run together (`helpers_at_once`): past it a start waits, said in
/// the words the pipeline's refill queue already reads as "try again later".
#[test]
fn a_charter_holds_the_helpers_running_together_to_its_number() {
    use hq_core::charter::{Charter, Fields, Scope};
    let db = Database::open_memory().unwrap();
    let c = Charter::from_fields(Fields {
        goal: "Ship it",
        scope: Scope {
            folders: vec!["/work/app".into()],
            ..Scope::default()
        },
        helpers_at_once: Some(2),
        ..Fields::default()
    })
    .unwrap();
    let id = hq_db::charters::create(&db, "web:t1", &c, chrono::Utc::now().timestamp())
        .unwrap()
        .id;
    let full = super::super::charter_pacing::helpers_full;
    many(&db, 1);
    assert!(full(&db, &id).is_none(), "one of two is running");
    session(&db, "s-two", "codex", None);
    let said = format!("{:#}", full(&db, &id).expect("two of two is full"));
    assert!(
        said.contains(WAIT_WORDS) && said.contains("helpers_at_once"),
        "{said}"
    );
    assert!(super::super::choose::is_lane_wait(&said));
    // A helper that has finished frees its place.
    db.with_conn(|c| {
        c.execute(
            "UPDATE harness_sessions SET status = 'exited' WHERE id = 's-two'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(full(&db, &id).is_none());
}

/// What the charter's metered soft line reads: only the lanes named, only since the charter began.
#[test]
fn lane_spend_adds_up_the_named_lanes_since_the_start() {
    let db = Database::open_memory().unwrap();
    session(&db, "paid", "gateway", None);
    session(&db, "plan", "claude-code", None);
    let outcome = |session: &str, usd: f64, at: i64| {
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO task_outcomes (session_id, turn_idx, model, provider, task_hint,
                    latency_ms, cost_usd, success, recorded_at, origin)
                 VALUES (?1, 0, 'm', 'p', 'code', 1, ?2, 1, ?3, 'harness')",
                rusqlite::params![session, usd, at],
            )?;
            Ok(())
        })
        .unwrap();
    };
    outcome("paid", 1.25, 100);
    outcome("paid", 0.50, 200);
    outcome("paid", 9.00, 10);
    outcome("plan", 4.00, 150);
    let spent = |since, names: &[&str]| {
        hq_db::charters::lane_spend_cents(&db, since, &lanes(names)).unwrap()
    };
    assert_eq!(
        spent(50, &["gateway"]),
        175,
        "before the start is not counted"
    );
    assert_eq!(spent(50, &["gateway", "claude-code"]), 575);
    assert_eq!(spent(50, &[]), 0);
}
