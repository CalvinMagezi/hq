use super::*;
use crate::Database;
use crate::harness_sessions_registry::{self as reg, NewSession, Placement};
use hq_core::pulse::{Episode, State};

const THREAD: &str = "main";

fn session(c: &Connection, id: &str) {
    reg::insert(
        c,
        &NewSession {
            id,
            harness: "agy",
            label: "work",
            cwd: "/tmp",
            mission_id: None,
            placement: Placement {
                host: "local",
                agent_name: id,
                workspace_id: "w",
                pane_id: "w:p",
            },
            purpose: None,
        },
    )
    .unwrap();
    reg::set_owner(c, id, Some(THREAD)).unwrap();
}

fn task(c: &Connection, id: &str, status: &str) {
    c.execute(
        "INSERT OR IGNORE INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('in-1', 'personal', 'Work', 'work', 'FR')",
        [],
    )
    .unwrap();
    crate::tasks::create_task(
        c,
        id,
        "in-1",
        &crate::tasks::NewTask {
            title: "t",
            created_by: "test",
            ..Default::default()
        },
    )
    .unwrap();
    c.execute(
        "UPDATE tasks SET status = ?1 WHERE id = ?2",
        params![status, id],
    )
    .unwrap();
}

#[test]
fn an_episode_round_trips_and_an_unchanged_one_writes_nothing() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        assert!(load(c, THREAD)?.is_none());
        let mut ep = Episode::fresh(100, "h");
        ep.state = State::NeedsOwner;
        ep.ask_ref = Some("m1".into());
        ep.urgent = true;
        ep.tries = 2;
        assert!(save(c, THREAD, &ep, 5)?);
        assert_eq!(load(c, THREAD)?, Some(ep.clone()));
        assert!(
            !save(c, THREAD, &ep, 6)?,
            "nothing changed, nothing written"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_ledger_keeps_rows_in_order_and_drops_old_ones() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        log(c, THREAD, 1_000, KIND_WRAP, "h1")?;
        log(c, THREAD, 2_000, KIND_ASKED, "m1")?;
        let rows = ledger_since(c, THREAD, 1_500)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, KIND_ASKED);
        // A row written a month later drops the first.
        log(c, THREAD, 1_000 + LEDGER_KEEP_SECS + 10, KIND_RETURN, "")?;
        assert_eq!(ledger_since(c, THREAD, 0)?.len(), 2);
        Ok(())
    })
    .unwrap();
}

#[test]
fn live_work_open_work_and_the_hash_come_from_the_tables() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let now = chrono::Utc::now().timestamp();
        let empty = gather(c, THREAD, now, 0)?;
        assert!(!empty.live.any() && !empty.open.any());

        session(c, "hs-a");
        let running = gather(c, THREAD, now, 0)?;
        assert_eq!(running.live.helpers, 1);
        assert_ne!(running.hash, empty.hash);

        // It ends: nothing live, and it is news to an owner who has not been seen since.
        reg::set_status(c, "hs-a", reg::STATUS_EXITED)?;
        let ended = gather(c, THREAD, now, 0)?;
        assert!(!ended.live.any());
        assert_eq!(ended.open.finished_unseen, 1);
        assert_ne!(ended.hash, running.hash);
        // An owner seen after it ended has seen it.
        assert_eq!(gather(c, THREAD, now, now + 3_600)?.open.finished_unseen, 0);

        task(c, "tk-1", "ready_for_review");
        task(c, "tk-2", "in_progress");
        task(c, "tk-3", "complete");
        let tasks = gather(c, THREAD, now, now + 3_600)?;
        assert_eq!(tasks.open.review, 1);
        assert_eq!(tasks.open.idle_in_progress, 1);
        assert!(tasks.open.any());

        // A status change changes the hash; the same state hashes the same.
        let again = gather(c, THREAD, now, now + 3_600)?;
        assert_eq!(again.hash, tasks.hash);
        c.execute("UPDATE tasks SET status = 'complete' WHERE id = 'tk-1'", [])?;
        assert_ne!(gather(c, THREAD, now, now + 3_600)?.hash, tasks.hash);

        // Old work is the park batch's, not the pulse's.
        c.execute(
            "UPDATE tasks SET updated_at = datetime('now', '-30 days')",
            [],
        )?;
        let old = gather(c, THREAD, now, now + 3_600)?;
        assert_eq!((old.open.review, old.open.idle_in_progress), (0, 0));

        // Another thread's helpers are not this thread's live work.
        session(c, "hs-b");
        reg::set_owner(c, "hs-b", Some("other"))?;
        assert_eq!(gather(c, THREAD, now, 0)?.live.helpers, 0);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_running_sub_agent_a_lease_and_a_queued_start_are_live() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let now = chrono::Utc::now().timestamp();
        c.execute(
            "INSERT INTO subagent_runs (run_id, thread_id, child_id, goal, started_at, last_activity_at)
             VALUES ('r1', ?1, 'c1', 'g', ?2, ?2)",
            params![THREAD, now],
        )?;
        assert_eq!(gather(c, THREAD, now, 0)?.live.subagents, 1);
        c.execute("UPDATE subagent_runs SET settled_at = ?1", params![now])?;
        assert_eq!(gather(c, THREAD, now, 0)?.live.subagents, 0);
        c.execute(
            "INSERT INTO refill_waits (card_id, initiative, thread, since, next_at) VALUES ('c', 'i', ?1, 1, 2)",
            params![THREAD],
        )?;
        assert_eq!(gather(c, THREAD, now, 0)?.live.queued, 1);
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_summary_names_the_state_and_the_last_things_done() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        assert!(summary(c, THREAD, 1_000)?.contains("not started"));
        let mut ep = Episode::fresh(100, "h");
        ep.state = State::NeedsOwner;
        ep.tries = 2;
        save(c, THREAD, &ep, 1_000)?;
        for i in 0..7 {
            log(c, THREAD, 1_000 + i, KIND_OUTREACH, &format!("try {i}"))?;
        }
        let text = summary(c, THREAD, 2_000)?;
        assert!(text.contains("State: needs_owner"), "{text}");
        assert!(text.contains("Notices tried this episode: 2"), "{text}");
        assert_eq!(text.matches("outreach:").count(), 5, "{text}");
        assert!(
            text.contains("try 6") && !text.contains("try 1\n"),
            "{text}"
        );
        Ok(())
    })
    .unwrap();
}
