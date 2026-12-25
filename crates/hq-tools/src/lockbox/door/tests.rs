use super::*;
use hq_db::harness_sessions_registry::{NewSession, Placement, insert};
use hq_lockbox::{FileKey, Kind, LockboxError, NewItem, Secret, SendAs, field};
use serde_json::json;

fn rig() -> (tempfile::TempDir, Lockbox, Arc<Database>, Meta) {
    let tmp = tempfile::tempdir().unwrap();
    let lockbox = Lockbox::new(
        tmp.path().join("lockbox"),
        Arc::new(FileKey(tmp.path().join("key"))),
    );
    let item = put(&lockbox, "mail", false);
    (
        tmp,
        lockbox,
        Arc::new(Database::open_memory().unwrap()),
        item,
    )
}

fn put(lockbox: &Lockbox, name: &str, replace: bool) -> Meta {
    let new = NewItem {
        name: name.into(),
        label: "Mail, work".into(),
        kind: Kind::ApiKey,
        origins: vec!["api.example.com".into()],
        send_as: SendAs::Bearer,
        on: true,
    };
    let secret = Secret::new()
        .with(field::KEY, "planted".to_string())
        .unwrap();
    lockbox.put(&new, &secret, replace).unwrap();
    lockbox.meta(name).unwrap()
}

fn helper(db: &Database, id: &str, harness: &str, host: &str) -> String {
    db.with_conn(|c| {
        insert(
            c,
            &NewSession {
                id,
                harness,
                label: "t",
                cwd: "/t",
                mission_id: None,
                placement: Placement {
                    host,
                    agent_name: id,
                    workspace_id: id,
                    pane_id: id,
                },
                purpose: None,
            },
        )
    })
    .unwrap();
    actors::helper(id)
}

fn cards(db: &Database) -> Vec<(String, String, String)> {
    db.with_conn(|c| {
        let mut s = c.prepare("SELECT id, title, body FROM value_items ORDER BY rowid")?;
        let rows = s
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .unwrap()
}

async fn open(
    db: &Arc<Database>,
    lockbox: &Lockbox,
    actor: &str,
    item: &Meta,
    access: Access,
) -> Result<Opened> {
    Door::Mcp(db.clone())
        .open(
            lockbox,
            &json!({"_hq_actor": actor}),
            item,
            access,
            "GET x",
            false,
        )
        .await
}

#[tokio::test]
async fn one_card_the_first_time_and_none_after_a_yes() {
    let (_tmp, lockbox, db, item) = rig();
    let first = helper(&db, "hs-1", "claude", "air");
    for _ in 0..3 {
        let e = open(&db, &lockbox, &first, &item, Access::Read)
            .await
            .err()
            .unwrap();
        assert!(e.to_string().starts_with("Not done yet"), "{e}");
    }
    let all = cards(&db);
    assert_eq!(all.len(), 1, "asking again finds the same card");
    assert_eq!(all[0].1, "Let claude helpers on air use Mail, work?");
    assert!(!all[0].2.contains("planted"));

    value_items::answer_by_id(&db, &all[0].0, "approved").unwrap();
    let mut args_open = open(&db, &lockbox, &first, &item, Access::Read)
        .await
        .unwrap();
    assert_eq!(args_open.secret.get(field::KEY), Some("planted"));
    // Another helper of that kind there needs no card of its own; elsewhere, or to change, it does.
    let second = helper(&db, "hs-2", "claude", "air");
    args_open = open(&db, &lockbox, &second, &item, Access::Read)
        .await
        .unwrap();
    drop(args_open);
    assert_eq!(cards(&db).len(), 1);
    let elsewhere = helper(&db, "hs-3", "claude", "pro");
    assert!(
        open(&db, &lockbox, &elsewhere, &item, Access::Read)
            .await
            .is_err()
    );
    assert!(
        open(&db, &lockbox, &second, &item, Access::Change)
            .await
            .is_err()
    );
    assert_eq!(cards(&db).len(), 3);

    // Taken back in Settings: the old yes does not bring it back.
    let who = caller(&db, Some(&first)).unwrap();
    lockbox.disallow(&who, "mail").unwrap();
    assert!(
        open(&db, &lockbox, &first, &item, Access::Read)
            .await
            .is_err()
    );
    assert_eq!(cards(&db).len(), 4);
}

#[tokio::test]
async fn a_no_stands_and_an_unsigned_yes_is_none() {
    let (_tmp, lockbox, db, item) = rig();
    let actor = actors::agent_key("reviewer");
    assert!(
        open(&db, &lockbox, &actor, &item, Access::Read)
            .await
            .is_err()
    );
    let id = cards(&db)[0].0.clone();
    // Written straight into the database, without the owner's key.
    db.with_conn(|c| {
        c.execute(
            "UPDATE value_items SET state='engaged', engagement='approved' WHERE id=?1",
            [&id],
        )
        .map_err(Into::into)
    })
    .unwrap();
    assert!(
        open(&db, &lockbox, &actor, &item, Access::Read)
            .await
            .is_err()
    );
    assert!(lockbox.grants().unwrap().is_empty());

    let (_tmp, lockbox, db, item) = rig();
    assert!(
        open(&db, &lockbox, &actor, &item, Access::Read)
            .await
            .is_err()
    );
    value_items::answer_by_id(&db, &cards(&db)[0].0, "dismissed").unwrap();
    let e = open(&db, &lockbox, &actor, &item, Access::Read)
        .await
        .err()
        .unwrap();
    assert!(e.to_string().contains("declined"), "{e}");
    assert_eq!(cards(&db).len(), 1);
}

#[tokio::test]
async fn a_yes_for_a_key_is_not_a_yes_for_what_takes_its_name() {
    let (_tmp, lockbox, db, item) = rig();
    let actor = actors::agent_key("reviewer");
    assert!(
        open(&db, &lockbox, &actor, &item, Access::Read)
            .await
            .is_err()
    );
    value_items::answer_by_id(&db, &cards(&db)[0].0, "approved").unwrap();
    lockbox.remove("mail").unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let next = put(&lockbox, "mail", false);
    assert!(
        open(&db, &lockbox, &actor, &next, Access::Read)
            .await
            .is_err()
    );
    assert_eq!(cards(&db).len(), 2);
}

#[tokio::test]
async fn nobody_unknown_gets_in_and_a_shut_lockbox_stays_shut() {
    let (_tmp, lockbox, db, item) = rig();
    for actor in [
        "",
        "Hq",
        "the owner",
        "env:notes",
        "env:dev-open",
        "helper:gone",
        "grant:gone",
        "owner@abcdef",
    ] {
        assert!(
            open(&db, &lockbox, actor, &item, Access::Read)
                .await
                .is_err()
        );
    }
    let none = Door::Mcp(db.clone());
    let unnamed = none
        .open(&lockbox, &json!({}), &item, Access::Read, "x", true)
        .await;
    assert!(
        unnamed.is_err(),
        "a call with no actor is not HQ's own chat"
    );
    assert!(cards(&db).is_empty());

    lockbox.freeze().unwrap();
    let args = json!({"_hq_actor": actors::env("full")});
    let e = none
        .open(&lockbox, &args, &item, Access::Change, "x", true)
        .await
        .err()
        .unwrap();
    assert!(matches!(
        e.downcast_ref::<LockboxError>(),
        Some(LockboxError::Frozen)
    ));
}

#[test]
fn callers_of_different_kinds_never_share_a_name() {
    let (_tmp, _lockbox, db, _item) = rig();
    let mut names = vec![
        caller(&db, Some(&actors::agent_key("air"))).unwrap(),
        caller(&db, Some(&actors::env("full"))).unwrap(),
        caller(&db, Some(&helper(&db, "hs-1", "claude", "air"))).unwrap(),
    ];
    assert_eq!(names[0].to_string(), "pr_air (its own key)");
    names.dedup();
    assert_eq!(names.len(), 3);
}

#[test]
fn two_long_key_names_that_begin_alike_are_two_callers() {
    let (_tmp, _lockbox, db, _item) = rig();
    let name = |end: &str| {
        let key = actors::agent_key(&format!("{}{end}", "a".repeat(MAX_NAME_CHARS)));
        caller(&db, Some(&key)).unwrap().to_string()
    };
    assert_ne!(name("x"), name("y"));
}

#[test]
fn two_connections_with_one_label_are_two_callers() {
    let (_tmp, _lockbox, db, _item) = rig();
    let name = |id: &str| {
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO mcp_oauth_grants (id, client_id, client_name, label, grant_scope, scope,
                    resource, created_at, expires_at, refresh_key)
                 VALUES (?1, 'c', 'Claude', 'Claude', 'full', 's', 'r', 0, 9999999999, 'k')",
                [id],
            )?;
            Ok(())
        })
        .unwrap();
        caller(&db, Some(&actors::grant(id))).unwrap().to_string()
    };
    let (one, two) = (name("grant-0a1b2c3d4e5f"), name("grant-0a1b2c3d4e60"));
    assert_eq!(one, "Claude (connection 0a1b2c3d4e5f)");
    assert_ne!(one, two);
}
