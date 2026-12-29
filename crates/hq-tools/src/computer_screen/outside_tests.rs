use std::sync::Arc;

use super::*;

const CLAUDE: &str = "grant:g1";
const OTHER: &str = "grant:g2";

fn db() -> Arc<Database> {
    // The approval key lives beside the config file.
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
    // SAFETY: set once to the same value before any approval is signed.
    unsafe { std::env::set_var("HQ_CONFIG_PATH", dir.path().join("config.yaml")) };
    Arc::new(Database::open_memory().unwrap())
}

/// HQ's own phone needs no connected computer, and with no app linked a call that is let through
/// fails on "Screen control", which is how these tests tell it got past the door.
fn look(reason: &str) -> Value {
    json!({"action": "look", "host": phone_app::HOST, "reason": reason, "_hq_connector": "Claude"})
}

/// One pass, as a call that does not wait sees it.
fn call(db: &Database, who: &str, args: &Value) -> Result<Value> {
    Ok(match run_for(db, who, args, Path::new("/nowhere"))? {
        Pass::Done(out) => out,
        Pass::Waits(_) => waiting(),
    })
}

fn cards(db: &Database) -> Vec<(String, String, String)> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT id, title, body FROM value_items
             WHERE source_task = 'screen-control' AND owner_only = 1 ORDER BY rowid",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
    .unwrap()
}

fn got_through(out: Result<Value>) {
    let why = out.unwrap_err().to_string();
    assert!(why.contains("Screen control"), "{why}");
}

#[test]
fn a_full_pass_is_the_yes_for_its_computers_and_never_for_hqs_own_phone() {
    let _turn = my_turn();
    let db = db();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO mcp_oauth_grants (id, client_id, client_name, label, grant_scope, scope,
                 resource, created_at, expires_at)
             VALUES ('g1', 'app', 'Claude', 'Claude', 'full', 'mcp', 'https://hq.example.com/mcp',
                 1, 9999999999)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let now = chrono::Utc::now().timestamp();
    hq_db::full_passes::start(
        &db,
        &hq_db::full_passes::Pass {
            id: "0123456789ab".into(),
            actor: CLAUDE.into(),
            name: "An agent".into(),
            hosts: vec!["laptop".into(), phone_app::HOST.into()],
            started_at: now,
            ends_at: now + 600,
        },
    )
    .unwrap();

    let screen = Target::Scripted(Box::new(|_, _| Ok(json!({}))));
    let args = json!({"action": "look", "host": "laptop"});
    assert_eq!(permitted(&db, CLAUDE, &screen, &args).unwrap(), None);
    assert!(cards(&db).is_empty());
    // A step that pays still asks.
    let pays =
        json!({"action": "act", "host": "laptop", "actions": [{"click": [1, 2], "effect": "pay"}]});
    assert!(permitted(&db, CLAUDE, &screen, &pays).unwrap().is_some());

    // HQ's own phone asks as before, also if a pass somehow named it.
    let out = call(&db, CLAUDE, &look("to check")).unwrap();
    assert_eq!(out["status"], "waiting_for_owner", "{out}");
    // Another caller has no part in the pass.
    assert!(permitted(&db, OTHER, &screen, &args).is_err());
}

#[tokio::test]
async fn a_caller_hq_cannot_name_is_refused() {
    let tool = OutsideScreenTool::new(db());
    let why = tool.execute(look("to sign in")).await.unwrap_err();
    assert!(why.to_string().contains("/mcp"), "{why}");
}

#[test]
fn looking_waits_for_the_owners_yes_and_the_yes_is_that_callers_alone() {
    let _turn = my_turn();
    let db = db();
    let why = call(&db, CLAUDE, &look("")).unwrap_err().to_string();
    assert!(why.contains("`reason`"), "{why}");
    assert!(
        cards(&db).is_empty(),
        "a request with no reason asks nobody"
    );

    let out = call(&db, CLAUDE, &look("to click through a sign-in")).unwrap();
    assert_eq!(out["status"], "waiting_for_owner");
    let again = call(&db, CLAUDE, &look("to click through a sign-in")).unwrap();
    assert_eq!(again["status"], "waiting_for_owner");
    let filed = cards(&db);
    assert_eq!(filed.len(), 1);
    let (id, title, body) = &filed[0];
    assert!(title.contains("this phone"), "{title}");
    assert!(
        body.contains("The claude.ai connection \"Claude\""),
        "{body}"
    );
    assert!(body.contains("to click through a sign-in"), "{body}");
    assert!(body.contains("30 minutes"), "{body}");

    assert!(value_items::approve_by_id(&db, id).unwrap());
    got_through(call(&db, CLAUDE, &look("to click through a sign-in")));
    assert!(live(CLAUDE, phone_app::HOST, ""));
    // Neither HQ's own chat nor another caller rides on it.
    assert!(!live(OWN, phone_app::HOST, ""));
    let out = call(&db, OTHER, &look("me too")).unwrap();
    assert_eq!(out["status"], "waiting_for_owner");
    // The next call needs no reason and no card.
    got_through(call(&db, CLAUDE, &look("")));
    assert_eq!(cards(&db).len(), 2);

    // A step that pays asks again, for those steps.
    let pay = json!({"action": "act", "host": phone_app::HOST,
        "actions": [{"type": "press", "name": "Pay now"}]});
    let out = call(&db, CLAUDE, &pay).unwrap();
    assert_eq!(out["status"], "waiting_for_owner");
    let (id, title, body) = cards(&db).pop().unwrap();
    assert!(title.contains("pay, send or delete"), "{title}");
    assert!(body.contains("press the \"Pay now\""), "{body}");
    assert!(value_items::approve_by_id(&db, &id).unwrap());
    // Spent by the one call; the same step asks again after it.
    let paid = call(&db, CLAUDE, &pay);
    assert!(paid.is_err(), "no app is linked: {paid:?}");
    let out = call(&db, CLAUDE, &pay).unwrap();
    assert_eq!(out["status"], "waiting_for_owner");

    // Stopping ends the caller's own control and nobody else's.
    open(OTHER, phone_app::HOST, "");
    call(&db, CLAUDE, &json!({"action": "stop"})).unwrap();
    assert!(!live(CLAUDE, phone_app::HOST, ""));
    assert!(live(OTHER, phone_app::HOST, ""));
}

#[tokio::test(start_paused = true)]
async fn a_call_holds_until_the_owner_answers() {
    let db = db();
    let tool = OutsideScreenTool::new(db.clone());
    let mut args = look("to sign in");
    args[ACTOR_ARG] = json!("grant:patient");
    args["wait_seconds"] = json!(0);
    // Not waiting: it says so at once.
    let out = tool.execute(args.clone()).await.unwrap();
    assert_eq!(out["status"], "waiting_for_owner");

    args["wait_seconds"] = json!(90);
    let (id, ..) = cards(&db).pop().unwrap();
    let owner = {
        let db = db.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(20)).await;
            value_items::dismiss_by_id(&db, &id).unwrap()
        })
    };
    let why = tool.execute(args).await.unwrap_err().to_string();
    assert!(why.contains("declined"), "{why}");
    assert!(owner.await.unwrap());
}

#[test]
fn a_call_waits_under_a_minute_unless_it_asks_and_never_long() {
    let wait = |v: Value| wait_of(&v).as_secs();
    assert_eq!(wait(json!({})), 45);
    assert_eq!(wait(json!({"wait_seconds": 0})), 0);
    assert_eq!(wait(json!({"wait_seconds": 90})), 90);
    assert_eq!(wait(json!({"wait_seconds": 9000})), 120);
}

#[test]
fn a_no_is_final() {
    let db = db();
    call(&db, "grant:refused", &look("to look around")).unwrap();
    let (id, ..) = cards(&db).pop().unwrap();
    assert!(value_items::dismiss_by_id(&db, &id).unwrap());
    let why = call(&db, "grant:refused", &look("please"))
        .unwrap_err()
        .to_string();
    assert!(why.contains("declined"), "{why}");
}

#[test]
fn only_hqs_own_chat_may_unlock_a_phone() {
    let unlock = json!({"action": "unlock", "host": "pocket", "phone": "127.0.0.1:5555"});
    assert!(not_theirs(&unlock).is_some());
    assert!(not_theirs(&json!({"action": "look", "host": "pocket"})).is_none());
}
