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

fn call(db: &Database, who: &str, args: &Value) -> Result<Value> {
    run_for(db, who, args, Path::new("/nowhere"))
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
fn a_computer_that_says_it_cannot_is_not_worth_asking_about() {
    let status = |v: Value| unusable(&v, false);
    assert!(status(json!({"supported": false})).is_some());
    let why =
        status(json!({"supported": true, "can_look": false, "missing": ["screen_recording"]}));
    assert!(why.unwrap().contains("screen_recording"));
    let none = json!({"supported": true, "can_look": false, "note": "no display"});
    assert_eq!(status(none).as_deref(), Some("no display"));
    // Asleep but usable, and an older host that gives no reason: both are asked about.
    assert!(status(json!({"supported": true, "can_look": true, "note": "asleep"})).is_none());
    assert!(status(json!({"supported": true, "can_look": false, "missing": []})).is_none());
    // Looking does not need the permission clicking does.
    let no_input = json!({"supported": true, "can_look": true, "can_act": false, "missing": ["accessibility"]});
    assert!(status(no_input.clone()).is_none());
    assert!(unusable(&no_input, true).is_some());
}

#[test]
fn only_hqs_own_chat_may_unlock_a_phone() {
    let unlock = json!({"action": "unlock", "host": "pocket", "phone": "127.0.0.1:5555"});
    assert!(not_theirs(&unlock).is_some());
    assert!(not_theirs(&json!({"action": "look", "host": "pocket"})).is_none());
}
