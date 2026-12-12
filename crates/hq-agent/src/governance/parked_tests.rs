use std::sync::Arc;

use hq_db::Database;
use hq_db::value_items;
use serde_json::json;

use super::super::owner_approval::{AskedBecause, OwnerApproval};

fn private_approval_key_dir() {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
    // SAFETY: set once to the same value before any approval is signed.
    unsafe { std::env::set_var("HQ_CONFIG_PATH", dir.path().join("config.yaml")) };
}

fn approval(scope: &str) -> (Arc<Database>, Arc<OwnerApproval>) {
    private_approval_key_dir();
    let db = Arc::new(Database::open_memory().unwrap());
    let approval = OwnerApproval::new(db.clone(), scope);
    (db, approval)
}

fn newest_request(db: &Database) -> String {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT id FROM value_items ORDER BY rowid DESC LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        )?)
    })
    .unwrap()
}

#[tokio::test]
async fn an_unanswered_call_is_parked_and_the_model_is_told_to_carry_on() {
    let (db, approval) = approval("web:t1");
    let args = json!({"command": "ls /tmp", "_hq_caller_session": "s-1"});
    let text = approval.check("bash", &args).await.unwrap();
    assert!(text.contains("Waiting for the owner"), "{text}");
    assert!(text.contains("Carry on"), "{text}");
    assert!(!text.contains("make exactly the same call again"), "{text}");
    let parked = hq_db::parked_calls::list_parked(&db).unwrap();
    assert_eq!(parked.len(), 1);
    assert_eq!(parked[0].tool, "bash");
    assert_eq!(parked[0].args_json, r#"{"command":"ls /tmp"}"#);
}

#[tokio::test]
async fn a_chat_that_cannot_be_resumed_keeps_the_ask_again_words() {
    let (db, approval) = approval("relay:telegram:42");
    let text = approval
        .check("bash", &json!({"command": "ls"}))
        .await
        .unwrap();
    assert!(text.contains("make exactly the same call again"), "{text}");
    assert!(hq_db::parked_calls::list_parked(&db).unwrap().is_empty());
}

#[tokio::test]
async fn an_approval_after_parking_runs_the_call_once_with_the_same_arguments() {
    let (db, approval) = approval("web:t1");
    let args = json!({"command": "echo hi"});
    approval.check("bash", &args).await.unwrap();
    assert!(value_items::approve_by_id(&db, &newest_request(&db)).unwrap());
    let other = json!({"command": "echo bye"});
    assert!(
        approval.check("bash", &other).await.is_some(),
        "other arguments"
    );
    assert!(
        approval.check("bash", &args).await.is_none(),
        "approved call runs"
    );
    assert!(
        approval.check("bash", &args).await.is_some(),
        "and only once"
    );
}

#[tokio::test]
async fn a_call_parked_in_a_clean_chat_does_not_run_once_the_chat_is_tainted() {
    let (db, approval) = approval("web:t1");
    let args = json!({"command": "echo hi"});
    approval.check("bash", &args).await.unwrap();
    assert!(value_items::approve_by_id(&db, &newest_request(&db)).unwrap());
    let tainted = AskedBecause {
        tainted: true,
        ..AskedBecause::default()
    };
    let text = approval
        .check_asked("bash", &args, tainted.clone())
        .await
        .unwrap();
    assert!(text.contains("read outside text after"), "{text}");
}

#[tokio::test]
async fn a_call_parked_in_a_tainted_chat_runs_when_approved_and_still_tainted() {
    let (db, approval) = approval("web:t1");
    let args = json!({"command": "echo hi"});
    let tainted = AskedBecause {
        tainted: true,
        ..AskedBecause::default()
    };
    approval
        .check_asked("bash", &args, tainted.clone())
        .await
        .unwrap();
    assert!(value_items::approve_by_id(&db, &newest_request(&db)).unwrap());
    assert!(approval.check_asked("bash", &args, tainted).await.is_none());
}

fn count_waiting(db: &Database) -> i64 {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM value_items WHERE state IN ('pending','routed','delivered')",
            [],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

#[tokio::test]
async fn more_than_five_parked_calls_in_the_one_chat_are_never_retired_or_refused() {
    let (db, approval) = approval("web:main");
    let calls: Vec<_> = (0..8)
        .map(|i| json!({"command": format!("cargo test -p crate{i}")}))
        .collect();
    for (i, args) in calls.iter().enumerate() {
        // Every card is old enough to be retired for a newer one, if the cap could reach it.
        db.with_conn(|c| {
            c.execute(
                "UPDATE value_items SET created_at = ?1",
                [(chrono::Utc::now() - chrono::Duration::minutes(30)).to_rfc3339()],
            )?;
            Ok(())
        })
        .unwrap();
        let text = approval.check("bash", args).await.unwrap();
        assert!(
            text.contains("parked") && !text.contains("already waiting"),
            "call {i} was refused: {text}"
        );
    }
    assert_eq!(count_waiting(&db), 8, "no card was retired for another");
    assert_eq!(
        hq_db::parked_calls::count_parked(&db, "web:main").unwrap(),
        8
    );

    // Asking again for a parked call waits on its own card and parks no second row.
    approval.check("bash", &calls[0]).await.unwrap();
    assert_eq!(count_waiting(&db), 8);
    assert_eq!(
        hq_db::parked_calls::count_parked(&db, "web:main").unwrap(),
        8
    );

    // Every one still resumes: approve them all, each runs once.
    let ids: Vec<String> = db
        .with_conn(|c| {
            let mut s = c.prepare("SELECT id FROM value_items")?;
            Ok(s.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
        })
        .unwrap();
    for id in &ids {
        assert!(value_items::approve_by_id(&db, id).unwrap());
    }
    for args in &calls {
        assert!(approval.check("bash", args).await.is_none());
        assert!(approval.check("bash", args).await.is_some(), "only once");
    }
}

fn age_the_row(db: &Database, status: &str, secs: i64) {
    let id = db
        .with_conn(|c| {
            Ok(c.query_row("SELECT id FROM parked_calls LIMIT 1", [], |r| {
                r.get::<_, String>(0)
            })?)
        })
        .unwrap();
    hq_db::parked_calls::settle(db, &id, status).unwrap();
    db.with_conn(|c| {
        c.execute(
            "UPDATE parked_calls SET settled_at = ?1",
            [chrono::Utc::now().timestamp() - secs],
        )?;
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn the_taint_recheck_lasts_as_long_as_the_approval_can_be_spent() {
    // A turn was started for the answer hours ago; the approval is good for 24 hours.
    for status in ["resumed", "retired"] {
        let (db, approval) = approval("web:t1");
        let args = json!({"command": "echo hi"});
        approval.check("bash", &args).await.unwrap();
        assert!(value_items::approve_by_id(&db, &newest_request(&db)).unwrap());
        age_the_row(&db, status, 3 * 3600);
        let tainted = AskedBecause {
            tainted: true,
            ..AskedBecause::default()
        };
        let text = approval
            .check_asked("bash", &args, tainted.clone())
            .await
            .unwrap();
        assert!(text.contains("read outside text after"), "{status}: {text}");
    }
}

#[tokio::test]
async fn the_bound_on_parked_calls_is_kept_before_the_card_is_made() {
    let (db, approval) = approval("web:main");
    for i in 0..15 {
        let text = approval
            .check("bash", &json!({"command": format!("cargo test -p c{i}")}))
            .await
            .unwrap();
        assert!(text.contains("parked"), "call {i}: {text}");
    }
    let before = count_waiting(&db);
    let text = approval
        .check("bash", &json!({"command": "one more"}))
        .await
        .unwrap();
    assert!(text.contains("already parked"), "{text}");
    assert_eq!(
        count_waiting(&db),
        before,
        "no card was made past the bound"
    );
    assert_eq!(before, 15);
    // Asking again for a call that is already parked is not a new request.
    let again = approval
        .check("bash", &json!({"command": "cargo test -p c0"}))
        .await
        .unwrap();
    assert!(!again.contains("already parked"), "{again}");
}

fn break_the_parked_table(db: &Database) {
    db.with_conn(|c| {
        c.execute("DROP TABLE parked_calls", [])?;
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn a_store_that_cannot_be_read_gets_no_card_and_nothing_runs() {
    let (db, approval) = approval("web:main");
    break_the_parked_table(&db);
    let text = approval
        .check("bash", &json!({"command": "ls"}))
        .await
        .unwrap();
    assert!(text.contains("could not check"), "{text}");
    assert_eq!(count_waiting(&db), 0, "no card was made");
}

#[tokio::test]
async fn an_approved_call_whose_parked_row_cannot_be_read_does_not_run() {
    let (db, approval) = approval("web:main");
    let args = json!({"command": "echo hi"});
    approval.check("bash", &args).await.unwrap();
    assert!(value_items::approve_by_id(&db, &newest_request(&db)).unwrap());
    break_the_parked_table(&db);
    let text = approval.check("bash", &args).await;
    assert!(
        text.is_some_and(|t| t.contains("could not check")),
        "a call the store cannot vouch for must not run"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn five_asks_at_fourteen_make_one_card_not_five() {
    let (db, approval) = approval("web:main");
    for i in 0..14 {
        hq_db::parked_calls::park(
            &db,
            "web:main",
            &format!("earlier{i}"),
            "bash",
            "{}",
            false,
            i64::MAX / 2,
        )
        .unwrap();
    }
    let tasks: Vec<_> = (0..5)
        .map(|i| {
            let approval = approval.clone();
            tokio::spawn(async move {
                approval
                    .check("bash", &json!({"command": format!("cargo test -p c{i}")}))
                    .await
                    .unwrap()
            })
        })
        .collect();
    let mut refused = 0;
    for task in tasks {
        if task.await.unwrap().contains("already parked") {
            refused += 1;
        }
    }
    assert_eq!(refused, 4, "one slot was left");
    assert_eq!(count_waiting(&db), 1, "one card, not five");
    assert_eq!(
        hq_db::parked_calls::count_parked(&db, "web:main").unwrap(),
        hq_db::parked_calls::MAX_PARKED_PER_CHAT
    );
}

#[tokio::test]
async fn a_refused_card_gives_its_slot_back() {
    let (db, approval) = approval("web:main");
    // Arguments too large to review on a card are refused after the slot was taken.
    let big = json!({"command": "x".repeat(200_000)});
    let text = approval.check("bash", &big).await.unwrap();
    assert!(text.contains("too large"), "{text}");
    assert_eq!(
        hq_db::parked_calls::count_parked(&db, "web:main").unwrap(),
        0
    );
}
