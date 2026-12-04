//! Which topic names a model may be shown (`docs/security/PROMPT_INJECTION.md`).
//!
//! Taint follows what the model sees: one index line written from outside text would taint every
//! turn. So a name reaches a model only if it came from the owner's own words, or from an initiative
//! none of whose tasks was written by a session that read outside content (`origin_tainted`). Any
//! other name stays on the owner's screen. Nothing in R2 gives a model a topic; R4 builds its index
//! from [`model_name`] and nothing else.

use anyhow::Result;
use rusqlite::{Connection, params};

use super::store::{NameSource, TopicRow};

/// The name a model may see for this topic, or `None` when it may not be shown at all.
pub fn model_name(conn: &Connection, topic: &TopicRow) -> Result<Option<String>> {
    match topic.name_source {
        NameSource::Owner => Ok(Some(topic.name.clone())),
        NameSource::Hq => Ok(None),
        NameSource::Initiative => {
            let tainted: bool = conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM tasks WHERE initiative_id = ?1 AND origin_tainted = 1)",
                params![topic.initiative_id.as_deref().unwrap_or("")],
                |r| r.get(0),
            )?;
            Ok((!tainted).then(|| topic.name.clone()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{store, testkit};
    use super::*;

    #[test]
    fn an_owner_name_is_shown_and_an_hq_name_is_not() {
        let conn = testkit::migrated();
        let thread = crate::chat::main_thread(&conn).unwrap().thread_id;
        let owner = store::create(&conn, &thread, "Fees", NameSource::Owner, None).unwrap();
        let hq = store::create(&conn, &thread, "Guess", NameSource::Hq, None).unwrap();
        assert_eq!(model_name(&conn, &owner).unwrap().as_deref(), Some("Fees"));
        assert_eq!(model_name(&conn, &hq).unwrap(), None);
    }

    #[test]
    fn an_initiative_name_is_hidden_once_one_of_its_tasks_is_tainted() {
        let conn = testkit::migrated();
        crate::tasks::create_initiative(&conn, "in-1", "personal", None, "Site", "site", "SITE")
            .unwrap();
        let task = crate::tasks::create_task(
            &conn,
            "tk-1",
            "in-1",
            &crate::tasks::NewTask {
                title: "T",
                created_by: "test",
                ..Default::default()
            },
        )
        .unwrap();
        let thread = crate::chat::main_thread(&conn).unwrap().thread_id;
        let topic =
            store::create(&conn, &thread, "Site", NameSource::Initiative, Some("in-1")).unwrap();
        assert_eq!(model_name(&conn, &topic).unwrap().as_deref(), Some("Site"));
        crate::tasks::mark_origin_tainted(&conn, &task.id).unwrap();
        assert_eq!(model_name(&conn, &topic).unwrap(), None);
    }
}
