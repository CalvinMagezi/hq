use super::*;
use crate::Database;

const TTL: i64 = 900;

fn family() -> Database {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        create_initiative(c, "in-1", "personal", None, "Garden", "garden", "GARDEN")?;
        for (id, parent) in [
            ("shed", None),
            ("roof", Some("shed")),
            ("door", Some("shed")),
        ] {
            create_task(
                c,
                id,
                "in-1",
                &NewTask {
                    title: id,
                    created_by: "test",
                    parent_task_id: parent,
                    ..Default::default()
                },
            )?;
        }
        Ok(())
    })
    .unwrap();
    db
}

fn claim_as(c: &Connection, id: &str, actor: &str) -> Result<Claimed> {
    let who = LeaseIdentity {
        actor,
        ..Default::default()
    };
    claim(c, id, &who, TTL, false)
}

fn set(c: &Connection, id: &str, status: &str) {
    let patch = TaskPatch {
        status: Some(status.into()),
        ..Default::default()
    };
    update_task(c, id, &patch, None).unwrap();
}

fn status(c: &Connection, id: &str) -> String {
    get_task(c, id).unwrap().unwrap().status
}

#[test]
fn a_parent_starts_with_its_first_claim_and_goes_to_review_after_its_last_hand_over() {
    family()
        .with_conn(|c| {
            let roof = claim_as(c, "roof", "ann")?;
            assert_eq!(status(c, "shed"), STATUS_IN_PROGRESS);

            release(c, &roof.token, Some(STATUS_READY_FOR_REVIEW), "done", TTL)?;
            assert_eq!(status(c, "shed"), STATUS_IN_PROGRESS, "one is left");

            let door = claim_as(c, "door", "ben")?;
            release(c, &door.token, Some(STATUS_READY_FOR_REVIEW), "done", TTL)?;
            let shed = get_task(c, "shed")?.unwrap();
            assert_eq!(shed.status, STATUS_READY_FOR_REVIEW);
            assert!(is_skipped(c, "shed")?, "left to the owner, not bounced");

            // It adds nothing to what waits for the owner: the two sub-tasks do, it does not.
            assert_eq!(review_queue(c)?.waiting, 2);
            c.execute(
                "INSERT INTO task_assignees (task_id, assignee) VALUES ('shed', 'owner')",
                [],
            )?;
            assert!(waiting_on_owner(c, 10)?.is_empty());
            let cfg = hq_core::config::VerificationConfig::default();
            let swept = tasks_in_scope(c, &SweepScope::All, &cfg)?;
            assert!(
                swept.iter().all(|(t, _, _)| t.id != "shed"),
                "{}",
                swept.len()
            );
            let named = SweepScope::Tasks {
                ids: vec!["shed".into()],
            };
            assert_eq!(tasks_in_scope(c, &named, &cfg)?.len(), 1);
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_reopened_sub_task_takes_back_a_parent_hq_put_in_review() {
    family()
        .with_conn(|c| {
            set(c, "roof", STATUS_READY_FOR_REVIEW);
            set(c, "door", STATUS_READY_FOR_REVIEW);
            assert_eq!(status(c, "shed"), STATUS_READY_FOR_REVIEW);

            set(c, "door", STATUS_TO_DO);
            assert_eq!(status(c, "shed"), STATUS_IN_PROGRESS);
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_parent_the_owner_moved_is_not_taken_back() {
    family()
        .with_conn(|c| {
            set(c, "shed", STATUS_READY_FOR_REVIEW);
            set(c, "roof", STATUS_IN_PROGRESS);
            assert_eq!(status(c, "shed"), STATUS_READY_FOR_REVIEW);

            // Sent back after HQ's own move, it stays back when a finished sub-task completes.
            set(c, "roof", STATUS_READY_FOR_REVIEW);
            set(c, "door", STATUS_READY_FOR_REVIEW);
            set(c, "shed", STATUS_TO_DO);
            set(c, "door", STATUS_COMPLETE);
            assert_eq!(status(c, "shed"), STATUS_TO_DO);
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_blocked_or_claimed_parent_is_left_alone_and_the_sub_task_still_moves() {
    family()
        .with_conn(|c| {
            set(c, "shed", STATUS_BLOCKED);
            set(c, "roof", STATUS_COMPLETE);
            set(c, "door", STATUS_COMPLETE);
            assert_eq!(status(c, "shed"), STATUS_BLOCKED);
            assert_eq!(status(c, "door"), STATUS_COMPLETE);
            Ok(())
        })
        .unwrap();
    family()
        .with_conn(|c| {
            set(c, "roof", STATUS_COMPLETE);
            set(c, "door", STATUS_COMPLETE);
            set(c, "shed", STATUS_TO_DO);
            claim_as(c, "shed", "ann")?;
            set(c, "door", STATUS_TO_DO);
            set(c, "door", STATUS_COMPLETE);
            assert_eq!(status(c, "shed"), STATUS_IN_PROGRESS);
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_parent_with_open_sub_tasks_is_neither_claimed_nor_offered() {
    family()
        .with_conn(|c| {
            let refused = claim_as(c, "shed", "ann").unwrap_err().to_string();
            assert!(refused.contains("GARDEN-002, GARDEN-003"), "{refused}");

            let query = NextTaskQuery {
                assignee: "ann",
                include_unassigned: true,
                initiative_id: None,
                tag: None,
                no_code_work: false,
                resume_after_secs: Some(TTL),
            };
            let offered: Vec<String> = next_tasks(c, &query, 10)?
                .into_iter()
                .map(|t| t.id)
                .collect();
            assert_eq!(offered.len(), 2, "{offered:?}");
            assert!(!offered.contains(&"shed".to_string()));
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_parent_closes_once_every_sub_task_is_accepted() {
    family()
        .with_conn(|c| {
            set(c, "roof", STATUS_READY_FOR_REVIEW);
            set(c, "door", STATUS_READY_FOR_REVIEW);
            set(c, "roof", STATUS_COMPLETE);
            assert_eq!(
                status(c, "shed"),
                STATUS_READY_FOR_REVIEW,
                "one is unaccepted"
            );
            set(c, "door", STATUS_COMPLETE);
            assert_eq!(status(c, "shed"), STATUS_COMPLETE);
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_parent_that_is_the_owners_or_was_sent_back_is_not_closed() {
    for setup in [
        "INSERT INTO task_assignees (task_id, assignee) VALUES ('shed', 'owner')",
        "UPDATE tasks SET long_horizon = 1 WHERE id = 'shed'",
        "INSERT INTO task_tags (task_id, tag) VALUES ('shed', 'security')",
        "INSERT INTO task_links (task_id, kind, ref, direction, created_by) \
         VALUES ('shed', 'pr', 'owner/repo#1', 'produced', 'test')",
    ] {
        family()
            .with_conn(|c| {
                c.execute(setup, [])?;
                set(c, "roof", STATUS_COMPLETE);
                set(c, "door", STATUS_COMPLETE);
                assert_eq!(status(c, "shed"), STATUS_READY_FOR_REVIEW, "{setup}");
                Ok(())
            })
            .unwrap();
    }
    family()
        .with_conn(|c| {
            set(c, "roof", STATUS_READY_FOR_REVIEW);
            set(c, "door", STATUS_READY_FOR_REVIEW);
            set(c, "shed", STATUS_TO_DO);
            set(c, "roof", STATUS_COMPLETE);
            set(c, "door", STATUS_COMPLETE);
            assert_eq!(
                status(c, "shed"),
                STATUS_TO_DO,
                "sent back, nothing new since"
            );
            set(c, "door", STATUS_IN_PROGRESS);
            set(c, "door", STATUS_COMPLETE);
            assert_eq!(
                status(c, "shed"),
                STATUS_COMPLETE,
                "what was missing is done"
            );
            Ok(())
        })
        .unwrap();
}
