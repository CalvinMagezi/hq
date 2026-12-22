//! The agent inbox: what is news to an agent, and when it stops being news.

use super::tests::{make, setup};
use super::*;
use crate::pool::Database;

fn names(name: &str) -> Vec<String> {
    vec![format!("pr_{name}"), name.to_string()]
}

fn read(db: &Database, who: &str, watch: &[String], after: Option<&str>) -> Inbox {
    let names = names(who);
    db.with_conn(|c| {
        agent_inbox(
            c,
            &InboxQuery {
                names: &names,
                watch,
                after,
                since_hours: INBOX_DEFAULT_SINCE_HOURS,
                limit: INBOX_DEFAULT_LIMIT,
            },
        )
    })
    .unwrap()
}

fn say(db: &Database, task: &str, author: &str, body: &str) {
    db.with_conn(|c| add_comment(c, task, author, body, None))
        .unwrap();
}

/// Puts everything written so far a minute into the past, so what follows is clearly later.
fn age(db: &Database) {
    db.with_conn(|c| {
        c.execute_batch(
            "UPDATE task_comments SET created_at = datetime(created_at, '-1 minutes'); \
             UPDATE task_events SET occurred_at = datetime(occurred_at, '-1 minutes');",
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_mention_reaches_the_named_agent_and_only_that_one() {
    let (db, initiative) = setup();
    make(&db, "tk-1", &initiative, None).unwrap();
    say(
        &db,
        "tk-1",
        "pr_codex",
        "@gemini can you take the parser half?",
    );

    let got = read(&db, "gemini", &[], None);
    assert_eq!(got.items.len(), 1);
    assert_eq!(got.items[0].kind, "comment");
    assert_eq!(got.items[0].by, "pr_codex");
    assert!(got.items[0].because.contains(&"mentioned"));
    assert!(
        read(&db, "gem", &[], None).items.is_empty(),
        "a shorter name"
    );
    assert!(read(&db, "claude", &[], None).items.is_empty());
}

#[test]
fn answering_a_task_reads_it_and_a_later_reply_is_new_again() {
    let (db, initiative) = setup();
    make(&db, "tk-1", &initiative, None).unwrap();
    say(&db, "tk-1", "pr_codex", "@gemini which branch?");
    age(&db);
    say(&db, "tk-1", "pr_gemini", "main");
    assert!(read(&db, "gemini", &[], None).items.is_empty());

    age(&db);
    say(&db, "tk-1", "pr_codex", "@gemini thanks, done");
    let got = read(&db, "gemini", &[], None);
    assert_eq!(got.items.len(), 1);
    assert_eq!(got.items[0].text, "@gemini thanks, done");

    let later = db
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT datetime('now', '+1 minutes')", [], |r| {
                    r.get::<_, String>(0)
                })?,
            )
        })
        .unwrap();
    assert!(read(&db, "gemini", &[], Some(&later)).items.is_empty());
}

#[test]
fn a_watched_task_that_finishes_or_blocks_is_reported_once_acted_on() {
    let (db, initiative) = setup();
    make(&db, "tk-1", &initiative, None).unwrap();
    let watch = vec!["tk-1".to_string()];
    assert!(read(&db, "gemini", &watch, None).items.is_empty());

    db.with_conn(|c| {
        let patch = TaskPatch {
            status: Some(STATUS_BLOCKED.to_string()),
            blocked_reason: Some(Some("waiting for a key".to_string())),
            ..Default::default()
        };
        let ctx = WriteCtx {
            actor: Some("pr_codex"),
            ..Default::default()
        };
        update_task_as(c, "tk-1", &patch, None, &ctx)
    })
    .unwrap();

    let got = read(&db, "gemini", &watch, None);
    assert_eq!(got.items.len(), 1);
    assert_eq!(got.items[0].kind, STATUS_BLOCKED);
    assert_eq!(got.items[0].by, "pr_codex");
    assert_eq!(got.items[0].text, "waiting for a key");
    assert!(
        read(&db, "codex", &watch, None).items.is_empty(),
        "its own move is not news to it"
    );
}

#[test]
fn a_take_over_is_news_to_the_agent_it_was_taken_from_and_a_plain_claim_is_not() {
    let (db, initiative) = setup();
    make(&db, "tk-1", &initiative, None).unwrap();
    let who = |actor| LeaseIdentity {
        actor,
        ..Default::default()
    };
    db.with_conn(|c| claim(c, "tk-1", &who("pr_codex"), 900, false))
        .unwrap();
    age(&db);
    db.with_conn(|c| {
        c.execute(
            "UPDATE task_work_sessions SET started_at = datetime('now', '-50 minutes'), \
             last_heartbeat_at = datetime('now', '-40 minutes')",
            [],
        )?;
        claim(c, "tk-1", &who("pr_gemini"), 900, false)
    })
    .unwrap();

    let lost = read(&db, "codex", &[], None);
    assert_eq!(lost.items.len(), 1, "{:?}", lost.items);
    assert!(lost.items[0].text.contains("Takes over from pr_codex"));
    assert!(lost.items[0].because.contains(&"held"));
}
