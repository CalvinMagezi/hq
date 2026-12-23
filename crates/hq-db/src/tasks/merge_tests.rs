use super::*;
use crate::Database;

#[test]
fn a_merge_keeps_every_id_and_can_be_taken_back() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        create_initiative(
            c, "in-a", "personal", None, "Agent HQ", "agent-hq", "AGENT-HQ",
        )?;
        create_initiative(c, "in-b", "professional", None, "HQ", "hq", "FR")?;
        let new = NewTask {
            title: "t",
            created_by: "test",
            external_id: Some("ext-1"),
            ..Default::default()
        };
        create_task(c, "t1", "in-b", &new)?;
        let display = get_task(c, "t1")?.unwrap().display_id;

        let plan = merge_initiatives(c, "in-b", "in-a", true)?;
        assert_eq!((plan.tasks, plan.open), (1, 1));
        assert_eq!(
            get_task(c, "t1")?.unwrap().initiative_id,
            "in-b",
            "a dry run moves nothing"
        );

        merge_initiatives(c, "in-b", "in-a", false)?;
        let moved = get_task(c, &display)?.unwrap();
        assert_eq!(moved.initiative_id, "in-a");
        assert_eq!(initiative_by_id_or_prefix(c, "fr")?.unwrap().id, "in-a");
        assert_eq!(initiative_by_id_or_prefix(c, "in-b")?.unwrap().id, "in-a");
        assert!(get_initiative(c, "in-b")?.unwrap().shelved_at.is_some());
        assert!(
            merge_initiatives(c, "in-b", "in-a", false).is_err(),
            "already gone"
        );
        // The idempotency key moved space with the task.
        let (same, created) = create_task_dedup(c, "t2", "in-a", &new)?;
        assert_eq!((same.id.as_str(), created), ("t1", false));

        unmerge_initiative(c, "in-b", false)?;
        assert_eq!(get_task(c, "t1")?.unwrap().initiative_id, "in-b");
        assert!(get_initiative(c, "in-b")?.unwrap().merged_into.is_none());
        Ok(())
    })
    .unwrap();
}
