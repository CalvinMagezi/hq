use hq_core::types::{ValueItem, ValueKind, ValueState};

use crate::{Database, copy_hold};

/// One of each standing permission, and one the owner had already taken back.
const GIVE: &str = "
    INSERT INTO owner_command_grants (scope, host, cwd, kind, created_at, expires_at)
        VALUES ('web:main', 'laptop', '/work/demo', 'git commit', 1, 9999999999);
    INSERT INTO owner_command_grants (scope, host, cwd, kind, created_at, expires_at, revoked_at)
        VALUES ('web:main', 'laptop', '/work/old', 'git commit', 1, 9999999999, 2);
    INSERT INTO owner_folder_grants (scope, root, created_at, expires_at)
        VALUES ('web:main', '/work/demo', 1, 9999999999);
    INSERT INTO session_folder_grants (host, path, requested_by, approved_at)
        VALUES ('laptop', '/work/demo', 'handoff key', 1);
    INSERT INTO approval_rules (project, tool, shape, destination, created_at, expires_at)
        VALUES ('demo', 'git_push', 'branch', 'example/demo', 1, 9999999999);
    INSERT INTO fetch_trusted_domains (domain, added_at) VALUES ('example.com', '2027-01-01');
    INSERT INTO fetch_site_grants (host, scope, whole_site, updated_at)
        VALUES ('example.org', 'web:main', 1, '2027-01-01');
    INSERT INTO skip_permissions (id, started_at) VALUES ('sk-1', 1);
";

const IN_FORCE: &str = "SELECT
    (SELECT COUNT(*) FROM owner_command_grants WHERE revoked_at IS NULL)
  + (SELECT COUNT(*) FROM owner_folder_grants WHERE revoked_at IS NULL)
  + (SELECT COUNT(*) FROM session_folder_grants WHERE revoked_at IS NULL)
  + (SELECT COUNT(*) FROM approval_rules WHERE removed_at IS NULL)
  + (SELECT COUNT(*) FROM fetch_trusted_domains)
  + (SELECT COUNT(*) FROM fetch_site_grants)
  + (SELECT COUNT(*) FROM skip_permissions WHERE ended_at IS NULL)";

fn db() -> Database {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| Ok(c.execute_batch(GIVE)?)).unwrap();
    db
}

fn count(db: &Database, sql: &str) -> i64 {
    db.with_conn(|c| Ok(c.query_row(sql, [], |r| r.get(0))?))
        .unwrap()
}

fn notices(db: &Database) -> i64 {
    count(
        db,
        "SELECT COUNT(*) FROM value_items
          WHERE source_task = 'permissions-reset' AND state = 'pending'",
    )
}

#[test]
fn a_hold_ends_them_and_a_planned_move_puts_back_only_what_was_in_force() {
    let db = db();
    let held = db.with_conn(copy_hold::hold).unwrap();
    assert_eq!(held.permissions, 7);
    assert!(
        held.sentence().starts_with("The rules"),
        "nothing is on hold to speak of"
    );
    assert_eq!(count(&db, IN_FORCE), 0);
    assert_eq!(notices(&db), 1);

    db.with_conn(copy_hold::release).unwrap();
    assert_eq!(count(&db, IN_FORCE), 7, "one had been taken back before");
    assert_eq!(notices(&db), 0);
}

#[test]
fn a_second_copy_makes_the_first_reset_final() {
    let db = db();
    db.with_conn(copy_hold::hold).unwrap();
    db.with_conn(copy_hold::hold).unwrap();
    db.with_conn(copy_hold::release).unwrap();
    assert_eq!(count(&db, IN_FORCE), 0);
}

/// An approval the owner gave that nothing has used yet.
fn approved() -> ValueItem {
    let mut item = ValueItem::new(
        "session-command",
        ValueKind::ActionNeeded,
        "Run an invented command",
        String::new(),
    );
    item.state = ValueState::Engaged;
    item.engagement = Some("approved".to_string());
    item
}

#[test]
fn an_unused_approval_and_a_sandbox_off_approval_end_too() {
    let db = db();
    db.with_conn(|c| {
        crate::value_items::insert_on(c, &approved())?;
        c.execute_batch(
            "INSERT INTO harness_sessions (id, harness, agent_name, cwd, logfile,
                status, goal)
                VALUES ('hs-1', 'claude-code', 'invented', '/work/demo', '/work/demo.log',
                'running', 'invented goal');
             INSERT INTO harness_session_events (session_id, kind, actor, detail)
                VALUES ('hs-1', 'unsandboxed_approved', 'owner', '{}');",
        )?;
        Ok(())
    })
    .unwrap();
    const OFF: &str = "SELECT COUNT(*) FROM harness_session_events e
         WHERE e.kind = 'unsandboxed_approved' AND e.id =
           (SELECT MAX(id) FROM harness_session_events WHERE session_id = e.session_id)";
    const UNUSED: &str =
        "SELECT COUNT(*) FROM value_items WHERE state = 'engaged' AND engagement = 'approved'";
    assert_eq!((count(&db, OFF), count(&db, UNUSED)), (1, 1));
    db.with_conn(copy_hold::hold).unwrap();
    assert_eq!((count(&db, OFF), count(&db, UNUSED)), (0, 0));
    db.with_conn(copy_hold::release).unwrap();
    assert_eq!((count(&db, OFF), count(&db, UNUSED)), (1, 1));
}

#[test]
fn a_database_with_nothing_allowed_gets_no_notice() {
    let db = Database::open_memory().unwrap();
    let held = db.with_conn(copy_hold::hold).unwrap();
    assert_eq!(held.permissions, 0);
    assert!(!held.any());
    assert_eq!(notices(&db), 0);
    db.with_conn(copy_hold::release).unwrap();
}
