use super::*;
use hq_core::grants::{AskReason, Capability, RefuseReason, SandboxDelta};
use serde_json::json;

fn db() -> Arc<Database> {
    Arc::new(Database::open_memory().unwrap())
}

fn card(db: &Database, cap: Option<i64>, now: i64) -> CardRow {
    job_cards::create_capped(
        db,
        "web:t1",
        ("/work/app", "laptop", "acme/app", "hq/build"),
        (3600, 3),
        cap,
        now,
    )
    .unwrap()
}

fn session(db: &Database, c: &CardRow, id: &str, status: &str) {
    db.with_conn(|conn| {
        registry::insert(
            conn,
            &registry::NewSession {
                id,
                harness: "claude-code",
                label: "worker",
                cwd: "/tmp",
                mission_id: None,
                placement: registry::Placement {
                    host: "nowhere",
                    agent_name: id,
                    workspace_id: "w",
                    pane_id: "p",
                },
                purpose: None,
            },
        )?;
        conn.execute(
            "UPDATE harness_sessions SET status = ?2 WHERE id = ?1",
            rusqlite::params![id, status],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(job_cards::link_session(db, c, id, 1001).unwrap());
}

fn asks(db: &Database) -> i64 {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM value_items WHERE source_task = ?1",
            [SOURCE],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

fn grant(cap: Capability, res: &str) -> GrantRequest {
    GrantRequest {
        capability: cap,
        resource: res.into(),
    }
}

#[test]
fn every_answer_is_logged_with_its_verdict() {
    let db = db();
    let c = card(&db, None, 1000);
    let spawn = |cwd| Action::SpawnHelper { host: "", cwd };
    assert!(check(&db, &c, None, &spawn("/work/app"), 1001).is_covered());
    assert!(!check(&db, &c, None, &spawn("/work/elsewhere"), 1002).is_covered());
    let push = Action::PushBranch {
        repo: "acme/app",
        branch: "main",
    };
    assert!(matches!(
        check(&db, &c, Some("h1"), &push, 1003),
        Cover::Outside(_)
    ));
    assert!(matches!(
        check(&db, &c, Some("h1"), &Action::Merge, 1004),
        Cover::Owner(_)
    ));
    let rows = envelope_audit::list(&db, &c.id, 10).unwrap();
    let seen: Vec<_> = rows
        .iter()
        .map(|r| (r.kind.as_str(), r.verdict.as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            ("spawn_helper", "covered"),
            ("spawn_helper", "outside"),
            ("push_branch", "outside"),
            ("merge", "owner"),
        ]
    );
    assert_eq!(rows[2].session_id.as_deref(), Some("h1"));
}

#[test]
fn a_halt_pauses_the_helper_refuses_the_request_and_asks_the_owner_once() {
    let db = db();
    let c = card(&db, None, 1000);
    session(&db, &c, "h1", "running");
    let req = grant(Capability::FsRead, "/home/u/.aws");
    let refused = Decision::Refuse(RefuseReason::Credentials);
    let why = observe_grant(&db, "h1", &req, &refused, 1010).expect("halted");
    assert!(why.contains("never touch"), "{why}");
    assert!(is_paused(&db, "h1"));
    assert!(refuse_if_paused(&db, "h1").is_err());
    // Nothing is typed into a paused helper either.
    let typed = super::super::control::send(
        &db,
        "h1",
        "go on",
        None,
        super::super::answer::Answerer::Owner,
    );
    assert!(typed.unwrap_err().to_string().contains("paused"));
    assert_eq!(asks(&db), 1);
    // A second halt neither asks again nor pauses twice.
    let again = grant(Capability::FsRead, "/home/u/.ssh");
    assert!(observe_grant(&db, "h1", &again, &refused, 1011).is_some());
    assert_eq!(asks(&db), 1);
    assert_eq!(helper_pauses::count_for_card(&db, &c.id).unwrap(), 1);
    let rows = envelope_audit::list(&db, &c.id, 10).unwrap();
    assert!(rows.iter().all(|r| r.verdict == "halt"));
    assert!(
        rows.iter()
            .all(|r| !r.subject.contains(".aws") && !r.subject.contains(".ssh")),
        "{rows:?}"
    );
    // Nothing else about the job is paused.
    assert!(!is_paused(&db, "h2"));
}

#[test]
fn a_raw_address_halts_and_an_ordinary_ask_does_not() {
    let db = db();
    let c = card(&db, None, 1000);
    session(&db, &c, "h1", "running");
    let ask = Decision::Ask(AskReason::OutsideProfile);
    let cache = grant(Capability::FsWrite, "/home/u/.gradle");
    assert!(observe_grant(&db, "h1", &cache, &ask, 1010).is_none());
    assert!(!is_paused(&db, "h1"));
    let ip = grant(Capability::Egress, "203.0.113.9:443");
    assert!(observe_grant(&db, "h1", &ip, &ask, 1011).is_some());
    assert!(is_paused(&db, "h1"));
}

#[test]
fn a_helper_under_no_card_is_not_the_envelopes_business() {
    let db = db();
    let req = grant(Capability::FsRead, "/home/u/.aws");
    let refused = Decision::Refuse(RefuseReason::Credentials);
    assert!(observe_grant(&db, "loose", &req, &refused, 1010).is_none());
    assert!(!is_paused(&db, "loose"));
    assert_eq!(asks(&db), 0);
    let ok = Decision::Approve(SandboxDelta::default());
    let c = card(&db, None, 1000);
    session(&db, &c, "h1", "running");
    assert!(
        observe_grant(
            &db,
            "h1",
            &grant(Capability::Egress, "pypi.org:443"),
            &ok,
            1010
        )
        .is_none()
    );
    assert_eq!(
        envelope_audit::list(&db, &c.id, 5).unwrap()[0].verdict,
        "covered"
    );
}

#[test]
fn a_card_that_reached_its_dollar_cap_pauses_its_helpers_and_asks_once() {
    use hq_db::task_outcomes::{TaskOutcome, insert_if_new};
    let db = db();
    // Real time: the sweep also trims log rows older than 90 days by the clock.
    let t = chrono::Utc::now().timestamp();
    let c = card(&db, Some(500), t);
    session(&db, &c, "h1", "stopped");
    session(&db, &c, "h2", "stopped");
    let spend = |usd: f64, ext: &str| {
        let mut o = TaskOutcome::now("h1", 0, "m", "claude", "harness");
        o.origin = "harness".into();
        o.cost_usd = usd;
        o.external_id = Some(ext.into());
        db.with_conn(|conn| insert_if_new(conn, &o)).unwrap();
    };
    spend(4.0, "a");
    sweep_pauses(&db, t + 100);
    assert!(!is_paused(&db, "h1"), "under the cap");
    spend(1.5, "b");
    sweep_pauses(&db, t + 200);
    assert!(is_paused(&db, "h1") && is_paused(&db, "h2"));
    assert_eq!(asks(&db), 2, "one question per helper, never repeated");
    sweep_pauses(&db, t + 300);
    assert_eq!(asks(&db), 2);
    let log = envelope_audit::list(&db, &c.id, 10).unwrap();
    assert_eq!(
        log.iter().filter(|r| r.kind == "spend_cap_reached").count(),
        1
    );
    // The card no longer covers a new helper or a push once the cap is reached.
    let spawn = Action::SpawnHelper {
        host: "",
        cwd: "/work/app",
    };
    assert!(!check(&db, &c, None, &spawn, t + 301).is_covered());
}

#[test]
fn the_owner_resuming_lifts_the_pause() {
    let db = db();
    let c = card(&db, None, 1000);
    session(&db, &c, "h1", "stopped");
    assert!(pause(
        &db,
        "h1",
        Some(&c.id),
        helper_pauses::BY_OWNER,
        "",
        1100
    ));
    assert_eq!(asks(&db), 0, "the owner's own pause asks nobody");
    assert!(is_paused(&db, "h1"));
    helper_pauses::resume(&db, "h1", 1200).unwrap();
    assert!(refuse_if_paused(&db, "h1").is_ok());
    let _ = json!({});
}

#[test]
fn the_brief_names_what_ran_what_was_held_and_what_it_cost() {
    let db = db();
    let t = chrono::Utc::now().timestamp();
    let c = card(&db, Some(500), t);
    session(&db, &c, "h1", "stopped");
    let spawn = Action::SpawnHelper {
        host: "",
        cwd: "/work/app",
    };
    check(&db, &c, None, &spawn, t + 1);
    check(&db, &c, Some("h1"), &Action::Merge, t + 2);
    let main = Action::PushBranch {
        repo: "acme/app",
        branch: "main",
    };
    check(&db, &c, Some("h1"), &main, t + 3);
    db.with_conn(|conn| {
        registry::record_event(
            conn,
            "h1",
            "publish",
            "h1",
            Some(r#"{"repo":"acme/app","branch":"hq/build","url":"https://github.com/acme/app/pull/7"}"#),
        )
    })
    .unwrap();
    pause(
        &db,
        "h1",
        Some(&c.id),
        helper_pauses::BY_ANOMALY,
        "x",
        t + 4,
    );
    let b = brief::of(&db, &c, t + 600);
    for must in [
        "Job on acme/app (branch hq/build): running for 10 minutes",
        "1 helper started of 3 allowed",
        "https://github.com/acme/app/pull/7",
        "Done without asking you: 1 helper start",
        "Left to you, nothing was done: 1 push, 1 merge",
        "Paused: 1 helper",
        "Spent $0.00 of $5.00",
    ] {
        assert!(b.text.contains(must), "{must}\n{}", b.text);
    }
    assert_eq!(
        b.json["pull_requests"][0],
        "https://github.com/acme/app/pull/7"
    );
    assert!(!b.text.contains('\u{2014}'));
    // Over, the brief says why and when.
    job_cards::end_card(&db, &c.id, "ended by the owner", t + 900).unwrap();
    let done = brief::of(&db, &c, t + 5000);
    assert!(
        done.text
            .contains("ended after 15 minutes (ended by the owner)"),
        "{}",
        done.text
    );
}

#[test]
fn an_expired_card_raises_one_quiet_brief() {
    let db = db();
    let t = chrono::Utc::now().timestamp() - 7200;
    let c = card(&db, None, t);
    let swept = super::super::job_card::sweep(&db, t + 3601);
    assert_eq!(swept.cards, 1);
    let kinds: Vec<String> = db
        .with_conn(|conn| {
            let mut s =
                conn.prepare("SELECT kind FROM value_items WHERE source_task = 'job-brief'")?;
            let rows = s.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
        })
        .unwrap();
    assert_eq!(kinds, ["fyi"]);
    assert!(job_cards::ended(&db, &c.id).unwrap().is_some());
}

#[tokio::test]
async fn the_owner_pauses_a_lead_with_its_team_and_one_resume_lifts_them_all() {
    let db = db();
    let c = card(&db, None, 1000);
    for id in ["lead", "w1", "other"] {
        session(&db, &c, id, "stopped");
    }
    db.with_conn(|conn| {
        Ok(conn.execute(
            "UPDATE harness_sessions SET parent_session_id = 'lead', status = 'running' WHERE id = 'w1'",
            [],
        )?)
    })
    .unwrap();
    let out = owner::pause(&db, "lead", 1100).unwrap();
    assert_eq!(out.paused, ["lead", "w1"]);
    assert!(is_paused(&db, "lead") && is_paused(&db, "w1"));
    assert!(!is_paused(&db, "other"));
    assert!(owner::pause(&db, "ghost", 1100).is_err());
    // A paused helper is not brought back by the generic resume.
    assert!(
        super::super::control::resume(&db, "lead", None)
            .await
            .is_err()
    );
    let (_, _failed) = owner::resume(&db, "lead", 1200).await.unwrap();
    assert!(!is_paused(&db, "lead") && !is_paused(&db, "w1"));
    assert!(
        owner::resume(&db, "lead", 1300).await.is_err(),
        "nothing left to resume"
    );
}
