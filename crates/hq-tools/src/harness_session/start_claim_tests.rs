use std::sync::Arc;
use std::time::Duration;

use hq_db::Database;
use hq_db::harness_sessions_registry as registry;

use super::*;

const SOON: Duration = Duration::from_millis(300);

fn me(session: &str, owns: &[&str]) -> Holder {
    Holder {
        session: session.into(),
        host: "local".into(),
        owns: owns.iter().map(|s| s.to_string()).collect(),
    }
}

fn database() -> (tempfile::TempDir, Arc<Database>) {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Database::open(&dir.path().join("vault.db")).unwrap());
    (dir, db)
}

#[tokio::test]
async fn a_live_holder_keeps_its_task_past_the_lease() {
    let (_dir, db) = database();
    let (held, cut_off) = task(&db, "t", &me("one", &[]), SOON).await.unwrap();
    assert_eq!(cut_off, None);
    // Longer than a lease: only the renewals keep it.
    tokio::time::sleep(LEASE + BEAT).await;

    let refused = task(&db, "t", &me("two", &[]), SOON).await.err().unwrap();
    assert!(refused.to_string().contains("already being started"));

    held.settle();
    let (_held, cut_off) = task(&db, "t", &me("two", &[]), SOON).await.unwrap();
    assert_eq!(cut_off, None);
}

#[tokio::test]
async fn a_claim_dropped_mid_launch_is_handed_to_the_next_start() {
    let (_dir, db) = database();
    let (mut held, _) = task(&db, "t", &me("one", &[]), SOON).await.unwrap();
    held.launching();
    drop(held);

    let (next, cut_off) = task(&db, "t", &me("two", &[]), SOON).await.unwrap();
    assert_eq!(cut_off, Some(me("one", &[])));
    // It could not be looked into, so the record stays.
    drop(next);

    let (mut next, cut_off) = task(&db, "t", &me("three", &[]), SOON).await.unwrap();
    assert_eq!(cut_off, Some(me("one", &[])));
    next.now_names(&me("three", &[])).unwrap();
    drop(next);

    let (_next, cut_off) = task(&db, "t", &me("four", &[]), SOON).await.unwrap();
    assert_eq!(cut_off, None);
}

#[tokio::test]
async fn writers_wait_only_for_writers_of_the_same_paths() {
    let (_dir, db) = database();
    let _web = writer(&db, "/t", None, &me("one", &["web"]), SOON)
        .await
        .unwrap();

    let _ = writer(&db, "/t", None, &me("two", &["api"]), SOON)
        .await
        .unwrap();
    let _ = writer(&db, "/other", None, &me("three", &[]), SOON)
        .await
        .unwrap();
    // Its own parent is not waited for.
    let _ = writer(&db, "/t", Some("one"), &me("four", &["web"]), SOON)
        .await
        .unwrap();
    assert!(
        writer(&db, "/t", None, &me("five", &["web/src"]), SOON)
            .await
            .is_err()
    );
    assert!(
        writer(&db, "/t", None, &me("six", &[]), SOON)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_start_with_no_row_yet_counts_against_its_origins_cap() {
    let (_dir, db) = database();
    let ask = registry::ORIGIN_ASK;
    let take = |name: &str| {
        origin(&db, ask, &me(name, &[]), |c| {
            crate::harness_session::origin::room_for_origin(c, ask)
        })
    };
    let mut held = Vec::new();
    let refused = loop {
        match take(&format!("s{}", held.len())) {
            Ok(place) => held.push(place),
            Err(e) => break e,
        }
        assert!(held.len() < 100, "no cap was applied");
    };
    assert!(refused.to_string().contains("max_ask_spawned_sessions"));
    assert!(crate::harness_session::check_origin_cap(&db, ask).is_err());

    held.pop();
    assert!(take("again").is_ok());
}
