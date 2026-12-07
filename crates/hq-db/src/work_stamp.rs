//! The write-time seam that stamps `meta.work` on chat messages about a piece of work
//! (`docs/TOPICS_CONTRACT.md`, section 1).
//!
//! Posts about work used to carry different meta depending on who wrote them: a session driver's
//! `driver.session_id`, a finished task's `notice.subject`, a drive-on line's `session_id`, and a
//! coder job's result with nothing at all. Grouping them (one live row per piece of work, and later
//! topics) needs one shape. [`stamp_meta`] is called by [`crate::chat::add_message_marked`], the one
//! place every chat message passes through, so a writer that already says which session or task a
//! line is about gets the stamp without changing; a writer that knows more passes `meta.work` itself
//! and it is kept as given. [`infer`] is the same reading applied to rows written before the stamp,
//! which migration 172 runs once.
//!
//! The chain is session -> task (`harness_sessions.mission_id`) -> initiative. Lookups are best
//! effort: a missing row leaves that id off, and a message is never refused for want of a stamp.

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use crate::topics::wire::{WORK_META_KEY, WorkKind, WorkStamp};

/// `meta.driver.mode` of a session driver's own turn (`hq_web::session_driver`).
const MODE_DRIVE: &str = "drive";

/// The notice kind of a drive-on line.
pub const DRIVE_ON_KIND: &str = "drive_on";

/// A task's id when `session_id` is a session working on one.
fn task_of_session(conn: &Connection, session_id: &str) -> Option<String> {
    conn.query_row(
        "SELECT mission_id FROM harness_sessions WHERE id = ?1",
        params![session_id],
        |r| r.get::<_, Option<String>>(0),
    )
    .optional()
    .ok()
    .flatten()
    .flatten()
}

fn initiative_of_task(conn: &Connection, task_id: &str) -> Option<String> {
    conn.query_row(
        "SELECT initiative_id FROM tasks WHERE id = ?1",
        params![task_id],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// A stamp for a session and/or a task, with the ids it implies filled in.
pub fn resolve(
    conn: &Connection,
    session_id: Option<&str>,
    task_id: Option<&str>,
    kind: WorkKind,
) -> WorkStamp {
    let task_id = task_id
        .map(str::to_string)
        .or_else(|| session_id.and_then(|s| task_of_session(conn, s)));
    let initiative_id = task_id.as_deref().and_then(|t| initiative_of_task(conn, t));
    WorkStamp {
        session_id: session_id.map(str::to_string),
        task_id,
        initiative_id,
        routine_id: None,
        kind: Some(kind),
    }
}

fn text<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut cur = v;
    for key in path {
        cur = cur.get(key)?;
    }
    cur.as_str().filter(|s| !s.is_empty())
}

/// What a message's own meta says about the work it belongs to, read the way every writer shapes
/// it today. `None` when it names no work.
pub fn infer(conn: &Connection, meta: &Value) -> Option<WorkStamp> {
    if let Some(session) = text(meta, &["driver", "session_id"]) {
        let kind = match text(meta, &["driver", "mode"]) {
            Some(MODE_DRIVE) => WorkKind::DriverReply,
            _ => WorkKind::DriverUpdate,
        };
        return Some(resolve(conn, Some(session), None, kind));
    }
    // A routine's run: its answer belongs where the rule was set up (`topics::work::bind_routine`).
    if text(meta, &["driver", "mode"]) == Some("routine")
        && let Some(routine) = text(meta, &["driver", "routine_id"])
    {
        return Some(WorkStamp {
            routine_id: Some(routine.to_string()),
            ..WorkStamp::default()
        });
    }
    // The drive-on line, as a notice and as it was posted before it became one.
    if text(meta, &["notice", "kind"]) == Some(DRIVE_ON_KIND) {
        let session = text(meta, &["notice", "subject"])?;
        return Some(resolve(conn, Some(session), None, WorkKind::DriveOn));
    }
    if text(meta, &["kind"]) == Some(DRIVE_ON_KIND) {
        let session = text(meta, &["session_id"])?;
        return Some(resolve(conn, Some(session), None, WorkKind::DriveOn));
    }
    if text(meta, &["notice", "kind"]) == Some("task_done") {
        let task = text(meta, &["notice", "subject"])?;
        return Some(resolve(conn, None, Some(task), WorkKind::TaskDone));
    }
    None
}

/// `meta` with `work` added when the message is about work and the writer did not already say so.
/// Returns `None` when nothing is to be added, so the caller stores what it was given.
pub fn stamp_meta(conn: &Connection, meta: Option<&Value>) -> Option<Value> {
    let meta = meta?;
    if meta.get(WORK_META_KEY).is_some() {
        return None;
    }
    let stamp = infer(conn, meta).filter(|s| !s.is_empty())?;
    let mut out: Map<String, Value> = meta.as_object()?.clone();
    out.insert(WORK_META_KEY.into(), json!(stamp));
    Some(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        conn
    }

    fn session(conn: &Connection, id: &str, mission: Option<&str>) {
        conn.execute(
            "INSERT INTO harness_sessions (id, harness, label, host, agent_name, workspace_id, pane_id, cwd, logfile, mission_id, purpose)
             VALUES (?1, 'claude', 'l', 'h', 'a', 'w', 'p', '/', '/l', ?2, 'code')",
            params![id, mission],
        )
        .unwrap();
    }

    #[test]
    fn a_driver_post_is_stamped_with_its_session_task_and_initiative() {
        let conn = db();
        crate::tasks::create_initiative(
            &conn, "in-1", "personal", None, "Agent HQ", "agent-hq", "AGENT-HQ",
        )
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
        session(&conn, "ses1", Some(&task.id));
        let thread = chat::create_thread(&conn, "t", "user", "main").unwrap();
        let m = chat::add_message_with_meta(
            &conn,
            &thread.thread_id,
            "assistant",
            "Sent to ses1",
            Some(&json!({"driver": {"session_id": "ses1", "mode": "update"}})),
        )
        .unwrap();
        let meta = stored_meta(&conn, &m.message_id);
        assert_eq!(meta["driver"]["session_id"], "ses1", "old meta stays");
        assert_eq!(meta["work"]["session_id"], "ses1");
        assert_eq!(meta["work"]["task_id"], task.id);
        assert_eq!(meta["work"]["initiative_id"], "in-1");
        assert_eq!(meta["work"]["kind"], "driver_update");
    }

    #[test]
    fn a_driver_turn_reply_reads_as_a_reply() {
        let conn = db();
        let stamp = infer(
            &conn,
            &json!({"driver": {"session_id": "ses9", "mode": "drive"}}),
        )
        .unwrap();
        assert_eq!(stamp.kind, Some(WorkKind::DriverReply));
        assert_eq!(stamp.session_id.as_deref(), Some("ses9"));
        assert_eq!(stamp.task_id, None, "an unknown session has no task");
    }

    #[test]
    fn a_task_done_notice_is_stamped_with_its_task() {
        let conn = db();
        let stamp = infer(
            &conn,
            &json!({"notice": {"kind": "task_done", "subject": "tsk1", "display_id": "T-1"}}),
        )
        .unwrap();
        assert_eq!(stamp.task_id.as_deref(), Some("tsk1"));
        assert_eq!(stamp.kind, Some(WorkKind::TaskDone));
    }

    #[test]
    fn the_old_and_new_drive_on_shapes_both_read() {
        let conn = db();
        let old = infer(&conn, &json!({"kind": "drive_on", "session_id": "s1"})).unwrap();
        let new = infer(
            &conn,
            &json!({"notice": {"kind": "drive_on", "subject": "s1"}}),
        )
        .unwrap();
        assert_eq!(old.session_id, new.session_id);
        assert_eq!(new.kind, Some(WorkKind::DriveOn));
    }

    #[test]
    fn a_writer_that_stamps_itself_is_left_alone() {
        let conn = db();
        let meta = json!({"work": {"task_id": "mine"}, "driver": {"session_id": "other"}});
        assert!(stamp_meta(&conn, Some(&meta)).is_none());
    }

    #[test]
    fn plain_messages_are_not_stamped() {
        let conn = db();
        assert!(stamp_meta(&conn, None).is_none());
        assert!(stamp_meta(&conn, Some(&json!({"client_id": "c1"}))).is_none());
        assert!(stamp_meta(&conn, Some(&json!({"offer": {"kind": "x"}}))).is_none());
    }

    #[test]
    fn the_backfill_stamps_rows_written_before_the_stamp_and_only_those() {
        let conn = db();
        crate::tasks::create_initiative(
            &conn, "in-1", "personal", None, "Agent HQ", "agent-hq", "AGENT-HQ",
        )
        .unwrap();
        crate::tasks::create_task(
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
        session(&conn, "ses1", Some("tk-1"));
        let thread = chat::create_thread(&conn, "t", "user", "main")
            .unwrap()
            .thread_id;
        // Written the old way: straight into the table, with no stamp.
        let raw = |content: &str, meta: &str| {
            let id = uuid::Uuid::new_v4().to_string();
            conn.execute(
                "INSERT INTO chat_messages (message_id, thread_id, role, content, created_at, meta)
                 VALUES (?1, ?2, 'assistant', ?3, '2026-12-01T00:00:00Z', ?4)",
                params![id, thread, content, meta],
            )
            .unwrap();
            id
        };
        let update = raw(
            "update",
            r#"{"driver":{"session_id":"ses1","mode":"update"}}"#,
        );
        let reply = raw(
            "reply",
            r#"{"driver":{"session_id":"gone","mode":"drive"},"reasoning":"r"}"#,
        );
        let drive_on = raw("on", r#"{"kind":"drive_on","session_id":"ses1"}"#);
        let done = raw(
            "done",
            r#"{"notice":{"kind":"task_done","subject":"tk-1","display_id":"T-1"}}"#,
        );
        let plain = raw("plain", r#"{"client_id":"c1"}"#);
        let own = raw(
            "own",
            r#"{"driver":{"session_id":"ses1"},"work":{"task_id":"keep"}}"#,
        );
        let junk = raw("junk", "not json at all driver");

        conn.execute_batch(include_str!("../sql/172_work_stamp.sql"))
            .unwrap();

        let u = stored_meta(&conn, &update);
        assert_eq!(u["work"]["session_id"], "ses1");
        assert_eq!(u["work"]["task_id"], "tk-1");
        assert_eq!(u["work"]["initiative_id"], "in-1");
        assert_eq!(u["work"]["kind"], "driver_update");
        assert_eq!(u["driver"]["mode"], "update", "old fields stay");

        let r = stored_meta(&conn, &reply);
        assert_eq!(r["work"]["kind"], "driver_reply");
        assert!(
            r["work"].get("task_id").is_none(),
            "an unknown session has no task: {r}"
        );
        assert_eq!(r["reasoning"], "r");

        let d = stored_meta(&conn, &drive_on);
        assert_eq!(d["notice"]["kind"], "drive_on");
        assert_eq!(d["notice"]["subject"], "ses1");
        assert_eq!(d["work"]["kind"], "drive_on");
        assert_eq!(d["work"]["task_id"], "tk-1");

        let t = stored_meta(&conn, &done);
        assert_eq!(t["work"]["task_id"], "tk-1");
        assert_eq!(t["work"]["initiative_id"], "in-1");
        assert_eq!(t["work"]["kind"], "task_done");

        assert!(stored_meta(&conn, &plain).get("work").is_none());
        assert_eq!(stored_meta(&conn, &own)["work"]["task_id"], "keep");
        let junk_meta: String = conn
            .query_row(
                "SELECT meta FROM chat_messages WHERE message_id = ?1",
                params![junk],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(junk_meta, "not json at all driver");
    }

    #[test]
    fn a_drive_on_notice_leaves_the_models_history() {
        let conn = db();
        let thread = chat::create_thread(&conn, "t", "user", "main")
            .unwrap()
            .thread_id;
        let m = chat::add_notice(
            &conn,
            &thread,
            "HQ started driving",
            &json!({"kind": "drive_on", "subject": "ses1"}),
        )
        .unwrap();
        let meta = stored_meta(&conn, &m.message_id);
        assert_eq!(meta["work"]["kind"], "drive_on");
        assert!(chat::notice_exists(&conn, &thread, "drive_on", "ses1").unwrap());
        let page = chat::get_messages_page(&conn, &thread, 10, None).unwrap();
        assert!(page[0].is_notice());
    }

    fn stored_meta(conn: &Connection, id: &str) -> Value {
        let raw: String = conn
            .query_row(
                "SELECT meta FROM chat_messages WHERE message_id = ?1",
                params![id],
                |r| r.get(0),
            )
            .unwrap();
        serde_json::from_str(&raw).unwrap()
    }
}
