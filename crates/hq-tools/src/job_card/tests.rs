use super::*;
use crate::harness_session::job_card::SCOPE_ARG;

fn db() -> Arc<Database> {
    Arc::new(Database::open_memory().unwrap())
}

const CHAT: &str = "web:t1";

fn start() -> Value {
    json!({
        "action": "start", "host": "laptop", "folder": "/work/app", "repo": "acme/app",
        "branch": "hq/build", "time_limit_minutes": 60, "max_helpers": 2,
    })
}

/// A call as governance hands it over: the chat is the approval layer's word, and each turn of the
/// chat has a session id of its own that the tool must not mistake for the chat.
fn turn(mut args: Value, chat: &str, turn_session: &str) -> Value {
    args[SCOPE_ARG] = json!(chat);
    args["_hq_native_session"] = json!(turn_session);
    args
}

fn approved(mut args: Value) -> Value {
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
    let plain = tool.execute(turn(start(), CHAT, "t1")).await.unwrap_err();
    assert_eq!(plain.to_string(), owner_attestation::REFUSED);
    for guess in [
        json!({ owner_attestation::APPROVED_ARG: "guess" }),
        json!({ owner_attestation::APPROVED_ARG: true }),
        json!({ "approved": true, "owner_approved": true }),
    ] {
        let mut args = turn(start(), CHAT, "t1");
        args.as_object_mut()
            .unwrap()
            .extend(guess.as_object().unwrap().clone());
        assert!(tool.execute(args).await.is_err());
    }
    assert_eq!(rows(&db), 0);
}

/// Finding 1: a card made in one turn is seen, and ended, by every later turn of the same chat.
#[tokio::test]
async fn a_card_lasts_across_turns_of_its_chat_and_no_other_chat_sees_it() {
    let db = db();
    let tool = JobCardTool::new(db.clone());
    let made = tool
        .execute(approved(turn(start(), CHAT, "turn-1")))
        .await
        .unwrap();
    assert_eq!(made["status"], "started");
    assert_eq!(made["card"]["host"], "laptop");
    let status = |chat: &'static str, session: &'static str| {
        let tool = JobCardTool::new(db.clone());
        async move {
            tool.execute(turn(json!({"action": "status"}), chat, session))
                .await
                .unwrap()
        }
    };
    assert_eq!(status(CHAT, "turn-2").await["status"], "in_force");
    assert_eq!(status(CHAT, "turn-3").await["status"], "in_force");
    assert_eq!(status("web:t2", "turn-2").await["status"], "none");
    // Ending from a later turn really ends it, and a second end says there was nothing.
    let ended = tool
        .execute(turn(json!({"action": "end"}), CHAT, "turn-4"))
        .await
        .unwrap();
    assert_eq!(ended["status"], "ended");
    assert_eq!(status(CHAT, "turn-5").await["status"], "none");
    let again = tool
        .execute(turn(json!({"action": "end"}), CHAT, "turn-6"))
        .await
        .unwrap();
    assert_eq!(
        again["status"], "none",
        "never `ended` when nothing was found"
    );
}

#[tokio::test]
async fn the_chat_is_only_what_the_runtime_names() {
    let db = db();
    let tool = JobCardTool::new(db.clone());
    let mut no_chat = approved(start());
    no_chat["_hq_native_session"] = json!("turn-1");
    no_chat["scope"] = json!(CHAT);
    assert!(
        tool.execute(no_chat).await.is_err(),
        "a turn's session id is no chat"
    );
    let new_chat = approved(turn(start(), "web:new", "turn-1"));
    assert!(
        tool.execute(new_chat).await.is_err(),
        "a chat with no thread has no card"
    );
    assert_eq!(rows(&db), 0);
}

#[tokio::test]
async fn a_second_approved_start_replaces_the_first_and_only_then() {
    let db = db();
    let tool = JobCardTool::new(db.clone());
    tool.execute(approved(turn(start(), CHAT, "t1")))
        .await
        .unwrap();
    let now = chrono::Utc::now().timestamp();
    let first = hq_db::job_cards::active_for_scope(&db, CHAT, now)
        .unwrap()
        .unwrap();
    let mut wider = start();
    wider["max_helpers"] = json!(9);
    assert!(tool.execute(turn(wider.clone(), CHAT, "t2")).await.is_err());
    let still = hq_db::job_cards::active_for_scope(&db, CHAT, now)
        .unwrap()
        .unwrap();
    assert_eq!(
        (still.id.as_str(), still.max_helpers),
        (first.id.as_str(), 2)
    );
    tool.execute(approved(turn(wider, CHAT, "t3")))
        .await
        .unwrap();
    let second = hq_db::job_cards::active_for_scope(&db, CHAT, now)
        .unwrap()
        .unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(second.max_helpers, 9);
}

#[test]
fn a_bad_card_is_refused_before_the_owner_is_asked() {
    for (key, value) in [
        ("branch", json!("main")),
        ("branch", json!("hq/*")),
        ("repo", json!("not a repo")),
        ("folder", json!("relative")),
        ("host", json!("")),
        ("host", json!("a b")),
        ("time_limit_minutes", json!(100_000)),
        ("max_helpers", json!(99)),
        ("time_limit_minutes", json!(72 * 60 + 1)),
    ] {
        let mut args = start();
        args[key] = value.clone();
        assert!(refusal(&args).is_some(), "{key} {value}");
    }
    assert!(refusal(&start()).is_none());
    assert!(refusal(&json!({"action": "bogus"})).is_some());
}

#[test]
fn long_times_read_in_hours_and_days() {
    let mut args = start();
    args["time_limit_minutes"] = json!(8 * 60);
    assert!(describe(&args).unwrap().contains("8 hours"));
    args["time_limit_minutes"] = json!(72 * 60);
    assert!(describe(&args).unwrap().contains("3 days"));
    assert!(refusal(&args).is_none());
}

#[test]
fn the_card_says_the_dollar_cap() {
    let mut args = start();
    assert!(describe(&args).unwrap().contains("no dollar cap"));
    args["spend_cap_usd"] = json!(12.5);
    assert!(describe(&args).unwrap().contains("spent $12.50"));
    assert!(refusal(&args).is_none());
}

#[tokio::test]
async fn the_dollar_cap_is_stored_with_the_card() {
    let db = db();
    let mut args = start();
    args["spend_cap_usd"] = json!(12.5);
    let tool = JobCardTool::new(db.clone());
    tool.execute(approved(turn(args, CHAT, "turn-1")))
        .await
        .unwrap();
    let row = hq_db::job_cards::active_for_scope(&db, CHAT, chrono::Utc::now().timestamp())
        .unwrap()
        .unwrap();
    assert_eq!(row.spend_cap_cents, Some(1_250));
    let shown = tool
        .execute(turn(json!({"action": "status"}), CHAT, "turn-2"))
        .await
        .unwrap();
    assert_eq!(shown["card"]["spend_cap_usd"], json!(12.5));
}

#[test]
fn a_helper_a_team_or_a_connector_cannot_ask_for_a_card() {
    for key in ["from_session", "_hq_connector", "team"] {
        let mut args = start();
        args[key] = json!("x");
        assert!(refusal(&args).is_some(), "{key}");
    }
}

/// Findings 4 and 6: the card names the computer, and says the registries could be sent data.
#[test]
fn the_card_text_names_the_computer_and_the_registry_risk() {
    let text = describe(&start()).unwrap();
    for must in [
        "laptop",
        "/work/app",
        "acme/app",
        "hq/build",
        "60 minutes",
        "at most 2",
        "still ask",
        "worktree",
        ".env",
        "download from an upload",
    ] {
        assert!(text.contains(must), "{must}: {text}");
    }
    assert!(describe(&json!({"action": "status"})).is_none());
}

#[test]
fn the_tool_is_in_the_tables_that_keep_it_with_the_owner() {
    assert!(owner_attestation::attested_tools().contains(&TOOL));
    assert!(
        hq_core::self_management::TOOLS
            .iter()
            .any(|e| e.tool == TOOL && e.class == hq_core::self_management::Class::Change)
    );
}
