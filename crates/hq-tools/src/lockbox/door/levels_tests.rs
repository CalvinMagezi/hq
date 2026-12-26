use super::*;
use hq_db::principals;
use hq_lockbox::{FileKey, NewItem, Secret, SendAs, field};
use serde_json::json;
use std::sync::Arc;

const NOW: i64 = 1_000;

fn grant(db: &Database, id: &str, label: &str, scope: &str) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO mcp_oauth_grants
                 (id, client_id, client_name, label, grant_scope, scope, resource, created_at, expires_at)
             VALUES (?1, 'c', 'c', ?2, ?3, 's', 'r', ?4, ?4)",
            rusqlite::params![id, label, scope, NOW],
        )?;
        Ok(())
    })
    .unwrap();
}

fn lockbox(dir: &std::path::Path) -> Arc<Lockbox> {
    let b = Lockbox::new(dir.join("lockbox"), Arc::new(FileKey(dir.join("key"))));
    let new = NewItem {
        name: "mail".into(),
        label: "Mail".into(),
        kind: Kind::ApiKey,
        origins: vec!["api.example.com".into()],
        send_as: SendAs::Bearer,
        on: true,
    };
    let secret = Secret::new()
        .with(field::KEY, "planted".to_string())
        .unwrap();
    b.put(&new, &secret, false).unwrap();
    Arc::new(b)
}

#[test]
fn everybody_who_can_have_a_level_is_listed_by_the_name_the_door_knows() {
    let db = Database::open_memory().unwrap();
    for (id, label, scope) in [
        ("grant-1", "Claude", "full"),
        ("grant-2", "ChatGPT", "notes"),
        ("grant-3", "Gemini", "agent"),
        ("grant-4", "Reader", "read_only"),
        ("grant-5", "Board", "tasks"),
    ] {
        grant(&db, id, label, scope);
    }
    db.with_conn(|c| principals::create(c, "robot", "other", "other", "agent"))
        .unwrap();
    let all = callers(&db).unwrap();
    let of = |name: &str| all.iter().find(|c| c.name == name).cloned();
    assert!(
        of("Board").is_none(),
        "one for tasks only has no business here"
    );
    for (name, max, asks) in [
        ("Claude", Access::Act, true),
        ("ChatGPT", Access::Act, false),
        ("Gemini", Access::Act, true),
        ("Reader", Access::Read, false),
        ("Coding helpers", Access::Change, true),
    ] {
        let c = of(name).unwrap();
        assert_eq!((c.max, c.asks), (max, asks), "{name}");
    }
    assert_eq!(
        of("Claude").unwrap().who,
        caller(&db, Some(&actors::grant("grant-1"))).unwrap()
    );
    let key = all.iter().find(|c| c.kind == CallerKind::Key).unwrap();
    assert_eq!(key.max, Access::Change);
}

/// The door goes by the level: Off asks nobody, Look saves only after a card, and a yes to one call does
/// not go past what the owner set.
#[tokio::test]
async fn the_door_goes_by_the_level_the_owner_set() {
    let tmp = tempfile::tempdir().unwrap();
    let b = lockbox(tmp.path());
    let db = Arc::new(Database::open_memory().unwrap());
    grant(&db, "grant-1", "Claude", "full");
    let actor = actors::grant("grant-1");
    let who = caller(&db, Some(&actor)).unwrap();
    let item = b.meta("mail").unwrap();
    let door = Door::Mcp(db.clone());
    let open = async |access, approved, extra: Value| {
        let mut args = json!({actors::ACTOR_ARG: actor});
        if extra == json!(true) {
            args[super::super::BY_LEVEL_ARG] = extra;
        }
        door.open(&b, &args, &item, access, "x", approved)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    let cards = || {
        db.with_conn(|c| {
            Ok(c.query_row("SELECT count(*) FROM value_items", [], |r| {
                r.get::<_, i64>(0)
            })?)
        })
        .unwrap()
    };

    // It has the tool only through a level for something else: this item is not there for it.
    let e = open(Access::Read, false, json!(true)).await.unwrap_err();
    assert!(!e.contains("asked the owner"), "{e}");
    assert_eq!(cards(), 0);

    b.allow(who.clone(), "mail", Access::Off, None).unwrap();
    for approved in [false, true] {
        let e = open(Access::Read, approved, Value::Null).await.unwrap_err();
        assert!(e.contains("shut Claude"), "{e}");
    }
    assert_eq!(cards(), 0);

    b.allow(who.clone(), "mail", Access::Read, None).unwrap();
    open(Access::Read, false, Value::Null).await.unwrap();
    let e = open(Access::Act, true, Value::Null).await.unwrap_err();
    assert!(e.contains("only look"), "{e}");
    let e = open(Access::Change, false, Value::Null).await.unwrap_err();
    assert!(e.contains("asked the owner"), "{e}");
    assert_eq!(cards(), 1);

    b.allow(who, "mail", Access::Act, None).unwrap();
    open(Access::Act, true, Value::Null).await.unwrap();
    let e = open(Access::Act, false, Value::Null).await.unwrap_err();
    assert!(e.contains("only looking runs"), "{e}");
}

#[test]
fn a_computer_named_with_a_bracket_still_has_its_helper_permission_cleared() {
    let agent = |name: &str| Who::Agent(name.to_string());
    for one in ["claude helpers on air", "claude helpers on MacBook (work)"] {
        assert!(is_one_kind_of_helper(&agent(one)), "{one}");
    }
    for other in [
        "claude helpers on air (its own key)",
        "claude helpers on air (connection ab12)",
        "Claude",
    ] {
        assert!(!is_one_kind_of_helper(&agent(other)), "{other}");
    }
}
