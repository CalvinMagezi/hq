use super::*;

fn db() -> Arc<Database> {
    Arc::new(Database::open_memory().unwrap())
}

fn start() -> Value {
    json!({
        "action": "start", "folder": "/work/app", "repo": "acme/app",
        "branch": "hq/build", "time_limit_minutes": 60, "max_helpers": 2,
    })
}

fn runtime(mut args: Value, session: &str) -> Value {
    args[SCOPE_ARG] = json!(session);
    args
}

fn approved(args: Value) -> Value {
    let mut args = args;
    args[owner_attestation::APPROVED_ARG] = json!(owner_attestation::attestation());
    args
}

fn rows(db: &Database) -> i64 {
    db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM job_cards", [], |r| r.get(0))?))
        .unwrap()
}

/// Requirement 3: nothing a model can call makes, widens or approves a card.
#[tokio::test]
async fn no_card_is_made_without_the_owners_approval_of_exactly_that_call() {
    let db = db();
    let tool = JobCardTool::new(db.clone());
    let plain = tool.execute(runtime(start(), "s1")).await.unwrap_err();
    assert_eq!(plain.to_string(), owner_attestation::REFUSED);
    // A guess at the secret, or the flag under another name, is no better.
    for guess in [
        json!({ owner_attestation::APPROVED_ARG: "guess" }),
        json!({ owner_attestation::APPROVED_ARG: true }),
        json!({ "approved": true, "owner_approved": true }),
    ] {
        let mut args = runtime(start(), "s1");
        args.as_object_mut()
            .unwrap()
            .extend(guess.as_object().unwrap().clone());
        assert!(tool.execute(args).await.is_err());
    }
    assert_eq!(rows(&db), 0);
}

#[tokio::test]
async fn an_approved_start_makes_one_card_for_the_runtimes_chat_and_a_second_replaces_it() {
    let db = db();
    let tool = JobCardTool::new(db.clone());
    let said = tool
        .execute(approved(runtime(start(), "s1")))
        .await
        .unwrap();
    assert_eq!(said["status"], "started");
    let now = chrono::Utc::now().timestamp();
    let first = hq_db::job_cards::active_for_scope(&db, "s1", now)
        .unwrap()
        .unwrap();
    assert_eq!(
        (first.repo.as_str(), first.branch.as_str()),
        ("acme/app", "hq/build")
    );
    assert!(
        hq_db::job_cards::active_for_scope(&db, "s2", now)
            .unwrap()
            .is_none()
    );
    // No scope from the runtime, no card: the model's own `scope` or `session` word is ignored.
    let mut lost = approved(start());
    lost["scope"] = json!("s1");
    assert!(tool.execute(lost).await.is_err());
    // A widened card is a second approval, and it replaces the first.
    let mut wider = start();
    wider["max_helpers"] = json!(9);
    tool.execute(approved(runtime(wider, "s1"))).await.unwrap();
    let now2 = chrono::Utc::now().timestamp();
    let second = hq_db::job_cards::active_for_scope(&db, "s1", now2)
        .unwrap()
        .unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(second.max_helpers, 9);
}

#[tokio::test]
async fn status_and_end_ask_nobody_and_only_narrow() {
    let db = db();
    let tool = JobCardTool::new(db.clone());
    assert_eq!(
        tool.execute(runtime(json!({"action": "status"}), "s1"))
            .await
            .unwrap()["status"],
        "none"
    );
    tool.execute(approved(runtime(start(), "s1")))
        .await
        .unwrap();
    let said = tool
        .execute(runtime(json!({"action": "status"}), "s1"))
        .await
        .unwrap();
    assert_eq!(said["status"], "in_force");
    assert!(!changes_hq(&json!({"action": "status"})));
    assert!(!changes_hq(&json!({"action": "end"})));
    tool.execute(runtime(json!({"action": "end"}), "s1"))
        .await
        .unwrap();
    let now = chrono::Utc::now().timestamp();
    assert!(
        hq_db::job_cards::active_for_scope(&db, "s1", now)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_bad_card_is_refused_before_the_owner_is_asked() {
    for (key, value) in [
        ("branch", json!("main")),
        ("branch", json!("hq/*")),
        ("repo", json!("not a repo")),
        ("folder", json!("relative")),
        ("time_limit_minutes", json!(100_000)),
        ("max_helpers", json!(99)),
    ] {
        let mut args = start();
        args[key] = value.clone();
        assert!(refusal(&args).is_some(), "{key} {value}");
    }
    assert!(refusal(&start()).is_none());
    assert!(refusal(&json!({"action": "bogus"})).is_some());
}

#[test]
fn a_helper_a_team_or_a_connector_cannot_ask_for_a_card() {
    for key in ["from_session", "_hq_connector", "team"] {
        let mut args = start();
        args[key] = json!("x");
        assert!(refusal(&args).is_some(), "{key}");
    }
}

#[test]
fn the_card_text_comes_from_the_fields_and_says_what_stays_asked() {
    let text = describe(&start()).unwrap();
    for must in [
        "/work/app",
        "acme/app",
        "hq/build",
        "60 minutes",
        "at most 2",
        "still ask",
    ] {
        assert!(text.contains(must), "{must}: {text}");
    }
    assert!(describe(&json!({"action": "status"})).is_none());
}

#[test]
fn the_tool_is_in_the_tables_that_keep_it_with_the_owner() {
    assert!(owner_attestation::ATTESTED_TOOLS.contains(&TOOL));
    assert!(
        hq_core::self_management::TOOLS
            .iter()
            .any(|e| e.tool == TOOL && e.class == hq_core::self_management::Class::Change)
    );
}
