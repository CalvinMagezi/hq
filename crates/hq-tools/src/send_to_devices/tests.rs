use std::sync::Arc;

use hq_core::types::ValueState;
use hq_lockbox::FileKey;

use super::*;

/// Text made up for these tests.
const TEXT: &str = "ssh deploy@example.com";

fn rig() -> (tempfile::TempDir, Lockbox, Database) {
    let tmp = tempfile::tempdir().unwrap();
    let lockbox = Lockbox::new(
        tmp.path().join("lockbox"),
        Arc::new(FileKey(tmp.path().join("elsewhere/key"))),
    );
    (tmp, lockbox, Database::open_memory().unwrap())
}

fn inbox(db: &Database) -> Vec<ValueItem> {
    hq_db::value_items::list_by_state(db, ValueState::Pending).unwrap()
}

#[test]
fn the_inbox_line_says_who_and_never_what() {
    let (_tmp, lockbox, db) = rig();
    let out = SendToDevicesTool::run(
        &db,
        &lockbox,
        &Who::Device("laptop (device ab12)".into()),
        &json!({"text": TEXT}),
    )
    .unwrap();
    assert_eq!(out["sent"], true);
    assert!(out.get("id").is_none());
    assert!(!out.to_string().contains(TEXT));
    let items = inbox(&db);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Text to copy from laptop (device ab12)");
    assert_eq!(items[0].link.as_deref(), Some(PAGE));
    let said = serde_json::to_string(&items[0]).unwrap();
    assert!(!said.contains(TEXT), "{said}");
}

#[test]
fn removing_it_takes_its_line_too() {
    let (_tmp, lockbox, db) = rig();
    let one = send(&db, &lockbox, &Who::Hq, TEXT, false).unwrap();
    send(&db, &lockbox, &Who::Hq, "second", true).unwrap();
    assert_eq!(inbox(&db).len(), 2);
    assert!(remove(&db, &lockbox, &one.id).unwrap());
    assert_eq!(inbox(&db).len(), 1);
    assert_eq!(clear(&db, &lockbox).unwrap(), 1);
    assert!(inbox(&db).is_empty());
    assert!(lockbox.sent().unwrap().is_empty());
}

#[test]
fn a_model_cannot_name_itself_as_somebody_else() {
    let who = sender(&Door::Chat, &json!({"_hq_actor": "owner:forged"})).unwrap();
    assert_eq!(who, Who::Hq);
    let db = Arc::new(Database::open_memory().unwrap());
    let who = sender(&Door::Mcp(db), &json!({"from": "the owner"})).unwrap();
    assert_eq!(who, Who::Agent("a program on this computer".into()));
}

#[test]
fn it_has_no_way_to_read() {
    let tool = SendToDevicesTool::new(Arc::new(Database::open_memory().unwrap()), Door::Chat);
    let params = tool.parameters();
    let names: Vec<&String> = params["properties"].as_object().unwrap().keys().collect();
    assert_eq!(names, ["secret", "text"]);
}
