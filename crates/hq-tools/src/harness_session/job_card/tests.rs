use super::*;
use serde_json::json;

fn db() -> Arc<Database> {
    Arc::new(Database::open_memory().unwrap())
}

fn card(db: &Database, scope: &str, now: i64) -> CardRow {
    job_cards::create(
        db,
        scope,
        ("/work/app", "acme/app", "hq/build"),
        (3600, 2),
        now,
    )
    .unwrap()
}

fn spawn(cwd: &str) -> Value {
    json!({ "harness": "claude-code", "cwd": cwd, "job_card": true })
}

#[test]
fn a_start_needs_the_chats_own_card_in_its_folder() {
    let db = db();
    let now = 1000;
    assert!(
        admit(&db, &spawn("/work/app"), Some("s1"), now).is_err(),
        "no card yet"
    );
    let c = card(&db, "s1", now);
    let (row, branch) = admit(&db, &spawn("/work/app/sub"), Some("s1"), now + 1).unwrap();
    assert_eq!(
        (row.id.as_str(), branch.as_str()),
        (c.id.as_str(), "hq/build")
    );
    assert!(
        admit(&db, &spawn("/work/other"), Some("s1"), now + 1).is_err(),
        "outside the folder"
    );
    assert!(
        admit(&db, &spawn("/work/app"), Some("s2"), now + 1).is_err(),
        "another chat"
    );
    assert!(
        admit(&db, &spawn("/work/app"), None, now + 1).is_err(),
        "no chat"
    );
    assert!(
        admit(&db, &spawn("/work/app"), Some("s1"), now + 3600).is_err(),
        "time is up"
    );
}

#[test]
fn a_helper_a_connector_or_a_wider_sandbox_never_gets_the_card() {
    let db = db();
    card(&db, "s1", 1000);
    for extra in [
        json!({ "from_session": "h1" }),
        json!({ "_hq_connector": "c" }),
        json!({ "sandbox": "off" }),
        json!({ "sandbox": "none" }),
        json!({ "policy": "none" }),
    ] {
        let mut args = spawn("/work/app");
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(admit(&db, &args, Some("s1"), 1001).is_err(), "{extra}");
    }
}

#[tokio::test]
async fn a_started_helper_is_held_strict_and_counted_against_the_cap() {
    let db = db();
    let c = card(&db, "s1", 1000);
    let now = chrono::Utc::now().timestamp();
    // attach reads the card from the task-local, so only a start admitted under it links.
    attach(&db, "plain", now).unwrap();
    assert!(!is_job_session(&db, "plain"));
    for n in 0..2 {
        scoped(c.id.clone(), async { attach(&db, &format!("h{n}"), 1001) })
            .await
            .unwrap();
    }
    assert!(is_job_session(&db, "h0"));
    let strict = db
        .with_conn(|c| hq_db::session_policies::is_held_strict(c, "h1"))
        .unwrap();
    assert!(strict, "held to the strict sandbox for every later launch");
    let third = scoped(c.id.clone(), async { attach(&db, "h2", 1002) }).await;
    assert!(third.is_err(), "the cap holds");
    assert!(!is_job_session(&db, "h2"));
}

#[test]
fn the_card_allows_its_one_repository_and_branch_to_publish_and_nothing_else() {
    let db = db();
    let c = card(&db, "s1", 1000);
    assert!(job_cards::link_session(&db, &c, "h1", 1001).unwrap());
    let ok = |repo: &str, branch: &str| allows_publish(&db, "h1", repo, branch, 1002);
    assert!(ok("acme/app", "hq/build"));
    assert!(!ok("acme/app", "main"));
    assert!(!ok("acme/app", "hq/other"));
    assert!(!ok("evil/app", "hq/build"));
    assert!(!allows_publish(
        &db,
        "unrelated",
        "acme/app",
        "hq/build",
        1002
    ));
    assert!(
        !allows_publish(&db, "h1", "acme/app", "hq/build", 1000 + 3600),
        "time is up"
    );
}

#[test]
fn the_registries_are_package_hosts_on_443_only() {
    let r = registries();
    assert!(r.iter().any(|(h, _)| h == "registry.npmjs.org"));
    assert!(r.iter().all(|(_, p)| *p == 443));
    assert!(!r.iter().any(|(h, _)| h.contains("github")), "no code host");
}
