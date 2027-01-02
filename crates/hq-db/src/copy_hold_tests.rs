use super::*;
use crate::Database;
use crate::app_notes;
use crate::mcp_connector as store;
use crate::principals::{self, Standing};

const NOW: i64 = 1_000_000;

fn db() -> Database {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO mcp_oauth_grants (id, client_id, client_name, label, grant_scope, scope,
                resource, created_at, expires_at)
             VALUES ('grant-a', 'client', 'Invented client', 'Invented app', 'full', 'hq',
                'https://hq.example.com/mcp', 1, ?1)",
            params![store::NEVER],
        )?;
        Ok(())
    })
    .unwrap();
    db
}

fn agent(db: &Database) -> String {
    db.with_conn(|c| principals::create(c, "invented", "local", "cli-local", "read"))
        .unwrap()
        .key
}

fn held_grant(db: &Database) -> bool {
    db.with_conn(|c| store::list_grants(c, false, NOW)).unwrap()[0].held
}

fn standing(db: &Database, key: &str) -> Standing {
    db.with_conn(|c| principals::standing(c, key)).unwrap()
}

fn notices(db: &Database) -> i64 {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM value_items
              WHERE source_task = 'connections-held' AND state = 'pending'",
            [],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

#[test]
fn a_hold_stops_every_connection_and_says_so_once() {
    let db = db();
    let key = agent(&db);
    let held = db.with_conn(hold).unwrap();
    assert_eq!((held.connections, held.agent_keys), (1, 1));
    assert!(held_grant(&db));
    assert!(matches!(standing(&db, &key), Standing::Paused(p) if p.held));
    assert_eq!(notices(&db), 1);
    db.with_conn(hold).unwrap();
    assert_eq!(notices(&db), 1, "a second restore does not stack notices");
}

#[test]
fn the_owner_turns_each_connection_back_on_and_the_notice_goes_with_the_last() {
    let db = db();
    let key = agent(&db);
    db.with_conn(hold).unwrap();
    assert!(db.with_conn(|c| resume_grant(c, "grant-a", NOW)).unwrap());
    assert!(!held_grant(&db));
    assert_eq!(notices(&db), 1, "the agent key still waits");
    assert!(
        db.with_conn(|c| principals::resume(c, "pr_invented"))
            .unwrap()
    );
    assert!(matches!(standing(&db, &key), Standing::Active(_)));
    assert_eq!(notices(&db), 0);
    assert!(!db.with_conn(|c| resume_grant(c, "grant-a", NOW)).unwrap());
}

#[test]
fn a_planned_move_lifts_only_what_its_own_restore_held() {
    let db = db();
    let key = agent(&db);
    // An earlier unplanned move, of which the owner answered only the agent key.
    db.with_conn(hold).unwrap();
    db.with_conn(|c| principals::resume(c, "pr_invented"))
        .unwrap();
    // Then a planned one: restore, then release.
    db.with_conn(hold).unwrap();
    let left = db.with_conn(release).unwrap();
    assert_eq!((left.connections, left.agent_keys), (1, 0));
    assert!(held_grant(&db), "still unanswered from before");
    assert!(matches!(standing(&db, &key), Standing::Active(_)));
}

#[test]
fn a_hold_never_undoes_a_revoke_or_a_pause() {
    let db = db();
    let paused = agent(&db);
    db.with_conn(|c| {
        store::revoke_grant(c, "grant-a", "revoked by the owner", NOW)?;
        principals::pause(c, "pr_invented")
    })
    .unwrap();
    db.with_conn(hold).unwrap();
    assert_eq!(db.with_conn(release).unwrap(), Held::default());
    assert!(
        db.with_conn(|c| store::list_grants(c, false, NOW))
            .unwrap()
            .is_empty()
    );
    assert!(matches!(standing(&db, &paused), Standing::Paused(_)));
    assert!(!db.with_conn(|c| resume_grant(c, "grant-a", NOW)).unwrap());
}

#[test]
fn turning_a_held_connection_back_on_does_not_bring_back_what_it_had_been_allowed() {
    let db = db();
    let actor = actors::grant("grant-a");
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO full_passes (id, actor, name, hosts, started_at, ends_at)
             VALUES ('fp', ?1, 'Invented app', '[]', 1, ?2)",
            params![actor, NOW + 600],
        )?;
        c.execute(
            "INSERT INTO desk_grants (who, host, target, ask) VALUES (?1, 'laptop', 't1', 'a')",
            params![actor],
        )?;
        Ok(())
    })
    .unwrap();
    db.with_conn(hold).unwrap();
    db.with_conn(|c| resume_grant(c, "grant-a", NOW)).unwrap();
    db.with_conn(|c| {
        let left: i64 = c.query_row(
            "SELECT (SELECT COUNT(*) FROM full_passes WHERE ended_at IS NULL)
                  + (SELECT COUNT(*) FROM desk_grants)",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(left, 0);
        Ok(())
    })
    .unwrap();
}

fn app_key(db: &Database) -> (String, String) {
    let made = db
        .with_conn(|c| {
            app_notes::create(
                c,
                "Invented drawing app",
                &["Notebooks/Sketches".to_string()],
                "Notebooks/Inbox",
                false,
                "invented-secret-for-tests-only-00000000",
                NOW,
            )
        })
        .unwrap();
    (made.id, made.key)
}

fn app_gets_in(db: &Database, key: &str) -> bool {
    db.with_conn(|c| app_notes::verify(c, key, NOW))
        .unwrap()
        .is_some()
}

#[test]
fn a_hold_stops_an_app_key_until_it_is_removed() {
    let db = Database::open_memory().unwrap();
    let (id, key) = app_key(&db);
    assert!(app_gets_in(&db, &key));
    let held = db.with_conn(hold).unwrap();
    assert_eq!(held.app_keys, 1);
    assert!(held.sentence().starts_with("1 key(s) for apps"));
    assert!(!app_gets_in(&db, &key));
    assert_eq!(notices(&db), 1);
    assert!(db.with_conn(|c| app_notes::delete(c, &id)).unwrap());
    assert_eq!(notices(&db), 0);
}

#[test]
fn a_planned_move_keeps_an_app_key_working() {
    let db = Database::open_memory().unwrap();
    let (_, key) = app_key(&db);
    db.with_conn(hold).unwrap();
    assert_eq!(db.with_conn(release).unwrap(), Held::default());
    assert!(app_gets_in(&db, &key));
    // One already held before the copy was made is not lifted by the next planned move.
    db.with_conn(hold).unwrap();
    db.with_conn(hold).unwrap();
    assert_eq!(db.with_conn(release).unwrap().app_keys, 1);
    assert!(!app_gets_in(&db, &key));
}

#[test]
fn a_restored_file_with_only_an_app_key_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let conn = Connection::open(&path).unwrap();
    crate::migrations::run(&conn).unwrap();
    app_notes::create(
        &conn,
        "Invented drawing app",
        &[],
        "Notebooks/Inbox",
        false,
        "invented-secret-for-tests-only-00000000",
        NOW,
    )
    .unwrap();
    drop(conn);
    assert_eq!(hold_file(&path).unwrap().app_keys, 1);
}

#[test]
fn a_file_with_nothing_connected_is_left_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("other.db");
    Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE t(id INTEGER)")
        .unwrap();
    assert_eq!(hold_file(&path).unwrap(), Held::default());
    let tables: i64 = Connection::open(&path)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tables, 1);
}
