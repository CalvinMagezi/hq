use super::*;
use hq_core::charter::{Fields, Scope};
use serde_json::json;

const SCOPE: &str = "web:t1";
const T0: i64 = 1_800_000_000;

fn charter(secs: Option<i64>) -> Charter {
    Charter::from_fields(Fields {
        goal: "Build the launcher",
        done: vec!["tests pass".into()],
        scope: Scope {
            hosts: vec!["laptop".into()],
            folders: vec!["/work/app".into()],
            repos: vec!["acme/app".into()],
            tasks: vec!["HQ-1".into()],
        },
        time_limit_secs: secs,
        expected: vec!["push hq/home".into()],
        ..Fields::default()
    })
    .unwrap()
}

fn db() -> Database {
    Database::open_memory().unwrap()
}

#[test]
fn a_stored_charter_comes_back_the_same_and_goes_through_the_rules_again() {
    let db = db();
    let row = create(&db, SCOPE, &charter(None), T0).unwrap();
    assert_eq!(row.ends_at, T0 + 8 * 3600);
    let again = row.charter().unwrap();
    assert_eq!(again, charter(None));
    // A row edited outside HQ to name a folder that is too shallow is refused, not trusted.
    db.with_conn(|c| Ok(c.execute("UPDATE charters SET folders = '[\"/\"]'", [])?))
        .unwrap();
    assert!(get(&db, &row.id).unwrap().unwrap().charter().is_err());
}

#[test]
fn a_second_charter_replaces_the_first_and_only_the_newest_is_in_force() {
    let db = db();
    let a = create(&db, SCOPE, &charter(None), T0).unwrap();
    let b = create(&db, SCOPE, &charter(None), T0 + 10).unwrap();
    assert_eq!(
        active_for_scope(&db, SCOPE, T0 + 20).unwrap().unwrap().id,
        b.id
    );
    assert_eq!(ended(&db, &a.id).unwrap().unwrap().1, "replaced");
    assert!(active_for_scope(&db, "web:other", T0).unwrap().is_none());
    assert_eq!(active(&db, T0 + 20).unwrap().len(), 1);
}

#[test]
fn a_charter_ends_on_its_time_without_waiting_for_a_sweep() {
    let db = db();
    let row = create(&db, SCOPE, &charter(Some(600)), T0).unwrap();
    assert!(active_for_scope(&db, SCOPE, T0 + 599).unwrap().is_some());
    assert!(active_for_scope(&db, SCOPE, T0 + 600).unwrap().is_none());
    assert_eq!(ended(&db, &row.id).unwrap().unwrap().1, "time_up");
    assert!(sweep_expired(&db, T0 + 700).unwrap().is_empty());
}

#[test]
fn the_sweep_ends_what_ran_out_and_names_it_once() {
    let db = db();
    let row = create(&db, SCOPE, &charter(Some(600)), T0).unwrap();
    let swept = sweep_expired(&db, T0 + 601).unwrap();
    assert_eq!(swept.len(), 1);
    assert_eq!(swept[0].id, row.id);
    assert!(sweep_expired(&db, T0 + 602).unwrap().is_empty());
}

#[test]
fn stop_and_stop_everything_end_charters_with_their_reason() {
    let db = db();
    let a = create(&db, "web:a", &charter(None), T0).unwrap();
    let b = create(&db, "web:b", &charter(None), T0).unwrap();
    let stopped = end_scope(&db, "web:a", EndWhy::Stopped, T0 + 5)
        .unwrap()
        .unwrap();
    assert_eq!(stopped.id, a.id);
    assert_eq!(ended(&db, &a.id).unwrap().unwrap().1, "stopped");
    assert!(
        end_scope(&db, "web:a", EndWhy::Stopped, T0 + 6)
            .unwrap()
            .is_none()
    );
    assert_eq!(end_all(&db, T0 + 7).unwrap(), 1);
    assert_eq!(ended(&db, &b.id).unwrap().unwrap().1, "stop_everything");
    assert!(active_for_scope(&db, "web:b", T0 + 8).unwrap().is_none());
    // The first reason stands.
    assert!(!end(&db, &b.id, EndWhy::Done, T0 + 9).unwrap());
    assert_eq!(ended(&db, &b.id).unwrap().unwrap().1, "stop_everything");
}

#[test]
fn three_turns_with_the_same_progress_end_the_charter_and_a_change_starts_over() {
    let db = db();
    let row = create(&db, SCOPE, &charter(None), T0).unwrap();
    assert_eq!(
        note_progress(&db, &row.id, "h1", T0 + 1).unwrap(),
        (0, false)
    );
    assert_eq!(
        note_progress(&db, &row.id, "h1", T0 + 2).unwrap(),
        (1, false)
    );
    assert_eq!(
        note_progress(&db, &row.id, "h1", T0 + 3).unwrap(),
        (2, false)
    );
    // A new commit: the count starts again.
    assert_eq!(
        note_progress(&db, &row.id, "h2", T0 + 4).unwrap(),
        (0, false)
    );
    for i in 0..2 {
        assert!(!note_progress(&db, &row.id, "h2", T0 + 5 + i).unwrap().1);
    }
    assert_eq!(
        note_progress(&db, &row.id, "h2", T0 + 9).unwrap(),
        (3, true)
    );
    assert_eq!(ended(&db, &row.id).unwrap().unwrap().1, "no_progress");
    assert!(active_for_scope(&db, SCOPE, T0 + 10).unwrap().is_none());
}

#[test]
fn a_wait_is_told_once_and_stored_without_polling() {
    let db = db();
    let row = create(&db, SCOPE, &charter(None), T0).unwrap();
    assert!(note_wait(&db, &row.id, T0 + 3600, "waits for Claude's reset").unwrap());
    assert!(!note_wait(&db, &row.id, T0 + 3600, "waits for Claude's reset").unwrap());
    let got = get(&db, &row.id).unwrap().unwrap();
    assert_eq!(got.next_wake_at, Some(T0 + 3600));
    assert_eq!(got.wait_line.as_deref(), Some("waits for Claude's reset"));
    // A different reset time is news again.
    assert!(note_wait(&db, &row.id, T0 + 7200, "x").unwrap());
    clear_wait(&db, &row.id).unwrap();
    assert_eq!(get(&db, &row.id).unwrap().unwrap().next_wake_at, None);
    end(&db, &row.id, EndWhy::Done, T0 + 9).unwrap();
    assert!(!note_wait(&db, &row.id, T0 + 99, "late").unwrap());
}

#[test]
fn a_grant_covers_its_tool_and_pattern_and_never_a_floor_tool() {
    let db = db();
    let row = create(&db, SCOPE, &charter(None), T0).unwrap();
    let pr = json!({"repo": "acme/app"});
    assert!(add_grant(&db, &row.id, "git_pr", &pr, T0).unwrap());
    // The same grant twice is one grant.
    assert!(!add_grant(&db, &row.id, "git_pr", &pr, T0).unwrap());
    assert_eq!(grant_count(&db, &row.id).unwrap(), 1);
    let call = json!({"repo": "acme/app", "title": "x"});
    assert!(grant_covers(&db, &row.id, "git_pr", &call, T0).unwrap());
    let other = json!({"repo": "acme/other"});
    assert!(!grant_covers(&db, &row.id, "git_pr", &other, T0).unwrap());
    assert!(!grant_covers(&db, &row.id, "github_write", &pr, T0).unwrap());
    // A prefix pattern.
    add_grant(&db, &row.id, "host_run", &json!({"cwd": "/work/app/*"}), T0).unwrap();
    let src = json!({"cwd": "/work/app/src"});
    assert!(grant_covers(&db, &row.id, "host_run", &src, T0).unwrap());
    let apple = json!({"cwd": "/work/apple"});
    assert!(!grant_covers(&db, &row.id, "host_run", &apple, T0).unwrap());
    // The floor is never granted, by the store or by a row written around it.
    for tool in [
        "pr_merge",
        "config_edit",
        "model_switch",
        "google_workspace",
        "phone_adb",
    ] {
        assert!(
            add_grant(&db, &row.id, tool, &json!({"x": "y"}), T0).is_err(),
            "{tool}"
        );
    }
    db.with_conn(|c| {
        Ok(c.execute(
            "INSERT INTO charter_grants (charter_id, tool, pattern, created_at)
             VALUES (?1, 'pr_merge', '{\"x\":\"y\"}', 0)",
            params![row.id],
        )?)
    })
    .unwrap();
    assert!(!grant_covers(&db, &row.id, "pr_merge", &json!({"x": "y"}), T0).unwrap());
}

#[test]
fn a_grant_must_name_something_and_a_bare_star_covers_nothing() {
    let db = db();
    let row = create(&db, SCOPE, &charter(None), T0).unwrap();
    assert!(add_grant(&db, &row.id, "git_pr", &json!({}), T0).is_err());
    assert!(add_grant(&db, &row.id, "git_pr", &json!("all"), T0).is_err());
    assert!(!pattern_matches(
        &json!({"repo": "*"}),
        &json!({"repo": "anything"})
    ));
    assert!(!pattern_matches(&json!({"repo": 7}), &json!({"repo": "7"})));
    assert!(!pattern_matches(&json!({"repo": "a"}), &json!({})));
}

#[test]
fn the_log_is_append_only_and_pruned_only_when_old() {
    let db = db();
    let now = chrono::Utc::now().timestamp();
    append(
        &db,
        "c1",
        ("worktree_work", "bash", "laptop", "covered", ""),
        now,
    )
    .unwrap();
    append(
        &db,
        "c1",
        ("floor:merge", "pr_merge", "acme/app", "owner", "tap Merge"),
        now + 1,
    )
    .unwrap();
    let rows = log(&db, "c1", 10).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].verdict, "owner");
    assert!(
        db.with_conn(|c| Ok(c.execute("UPDATE charter_audit SET verdict = 'covered'", [])?))
            .is_err()
    );
    assert!(
        db.with_conn(|c| Ok(c.execute("DELETE FROM charter_audit", [])?))
            .is_err()
    );
    assert_eq!(prune(&db).unwrap(), 0);
    let old = now - 91 * 86_400;
    append(&db, "c2", ("grants", "t", "", "covered", ""), old).unwrap();
    assert_eq!(prune(&db).unwrap(), 1);
}
