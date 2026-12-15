//! A note from the owner's chat to a running helper, queued for its next step boundary.
//!
//! Typing into a helper while it works lands wherever its screen happens to be: in the middle of a
//! tool call, in a dialog, or nowhere. A note the owner types in chat ("use UGX, not USD", "skip
//! section 4") should instead wait on the task thread and be typed once the helper is back at its
//! prompt, the way a message from another agent does (`a2a::deliver_next`, which the session
//! supervisor runs on every sweep). It reads as the owner's own words, relayed unchanged, never as
//! another agent's, so it is only queued for a turn the owner typed ([`Answerer::Owner`]).
//!
//! The note is a message on the task thread, so the owner can read it there, it expires like any
//! message that was never delivered, and a helper that finishes first leaves one line saying so.

use super::answer::Answerer;
use super::*;

/// Longest note queued. A longer instruction is a brief, not a steer.
pub const MAX_NOTE_CHARS: usize = 2000;
/// Notes the owner may queue for one helper in a window, so a stuck loop cannot flood a task.
const LIMIT: i64 = 20;
const WINDOW_MINUTES: i64 = 10;

/// Queues `text` as the owner's note to `session_id`.
///
/// Refused unless the owner typed the turn, for a session the owner runs by hand, and for a
/// session with no task to hold the note (it is then typed with `when: "now"`).
pub fn queue(
    db: &Arc<Database>,
    session_id: &str,
    text: &str,
    who: Answerer,
) -> Result<serde_json::Value> {
    if who != Answerer::Owner {
        anyhow::bail!(
            "a note queued for the next step is the owner's own words: only a turn the owner typed may queue one. Use `when: \"now\"` to type text into the session as a prompt"
        );
    }
    let body = text.trim();
    if body.is_empty() {
        anyhow::bail!("`text` is empty");
    }
    if body.chars().count() > MAX_NOTE_CHARS {
        anyhow::bail!(
            "the note is over {MAX_NOTE_CHARS} characters; a steer is a short correction. Put a longer brief on the task and send a short note that points to it"
        );
    }
    let row = control::get_row_to_act(db, session_id)?;
    crate::desk_cap::refuse_if_paused(db, session_id)?;
    let Some(task_id) = row.mission_id.clone() else {
        anyhow::bail!(
            "session {session_id} has no task to hold a queued note. Type it now with `when: \"now\"`, or attach the session to a task"
        );
    };
    let (sid, tid, text) = (session_id.to_string(), task_id.clone(), body.to_string());
    let queued = db.with_conn(move |c| {
        // The task must exist; a retired mission id matches none.
        if hq_db::tasks::get_task(c, &tid)?.is_none() {
            anyhow::bail!("session {sid} points at a task that no longer exists");
        }
        hq_db::tasks::add_message_limited(
            c,
            &tid,
            hq_db::tasks::OWNER_SENDER,
            &sid,
            &text,
            None,
            LIMIT,
            WINDOW_MINUTES,
        )
    })?;
    let Some(message) = queued else {
        anyhow::bail!(
            "at most {LIMIT} notes in {WINDOW_MINUTES} minutes for one session; wait for it to take the ones already queued"
        );
    };
    let working = row.last_agent_status.as_deref() == Some("working");
    Ok(serde_json::json!({
        "session_id": session_id,
        "task_id": task_id,
        "queued": true,
        "message_id": message.id,
        "delivered": false,
        "note": if working {
            "queued on the task thread: the helper is working, so it is typed in when it is next back at its prompt (about a minute after that at most), as the owner's words"
        } else {
            "queued on the task thread: it is typed in on the next sweep (within about a minute), as the owner's words"
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::tasks as t;

    fn db_with_session(mission: Option<&str>) -> Arc<Database> {
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('in-1', 'personal', 'Work', 'work', 'W')",
                [],
            )?;
            t::create_task(
                c,
                "tk-1",
                "in-1",
                &t::NewTask {
                    title: "Build the report",
                    created_by: "test",
                    ..Default::default()
                },
            )?;
            Ok(())
        })
        .unwrap();
        let mission = mission.map(str::to_string);
        db.with_conn(move |c| {
            c.execute(
                "INSERT INTO harness_sessions (id, harness, label, host, agent_name, cwd, logfile, status, mission_id, origin) \
                 VALUES ('hs-1', 'claude-code', 'helper', 'local', 'agent-1', '/w', '/tmp/log', 'running', ?1, 'hq')",
                rusqlite::params![mission],
            )?;
            Ok(())
        })
        .unwrap();
        db
    }

    #[test]
    fn the_owners_note_waits_on_the_task_thread_as_the_owners_words() {
        let db = db_with_session(Some("tk-1"));
        let out = queue(&db, "hs-1", "  use UGX, not USD ", Answerer::Owner).unwrap();
        assert_eq!(out["queued"], true);
        assert_eq!(out["delivered"], false);

        // The next sweep claims it and types it framed as the owner's note.
        let mut typed = Vec::new();
        let id = crate::a2a::deliver_next(&db, "hs-1", |text| {
            typed.push(text.to_string());
            Ok(())
        })
        .unwrap();
        assert_eq!(id, Some(out["message_id"].as_i64().unwrap()));
        let text = &typed[0];
        assert!(text.contains("use UGX, not USD"), "{text}");
        assert!(text.contains("the owner typed this in chat"), "{text}");
        assert!(!text.contains("from another agent"), "{text}");
        // Delivered once.
        assert_eq!(
            crate::a2a::deliver_next(&db, "hs-1", |_| Ok(())).unwrap(),
            None
        );
    }

    #[test]
    fn only_a_turn_the_owner_typed_may_queue_a_note() {
        let db = db_with_session(Some("tk-1"));
        for who in [
            Answerer::Automated("a Drive turn"),
            Answerer::Automated("a turn that read untrusted content"),
            Answerer::Policy,
        ] {
            let e = queue(&db, "hs-1", "do this", who).unwrap_err().to_string();
            assert!(e.contains("only a turn the owner typed"), "{e}");
        }
    }

    #[test]
    fn a_session_with_no_task_an_empty_or_a_long_note_and_a_flood_are_refused() {
        let db = db_with_session(None);
        let e = queue(&db, "hs-1", "hello", Answerer::Owner)
            .unwrap_err()
            .to_string();
        assert!(e.contains("no task"), "{e}");

        let db = db_with_session(Some("tk-1"));
        assert!(queue(&db, "hs-1", "   ", Answerer::Owner).is_err());
        let long = "x".repeat(MAX_NOTE_CHARS + 1);
        assert!(queue(&db, "hs-1", &long, Answerer::Owner).is_err());
        assert!(queue(&db, "nope", "hi", Answerer::Owner).is_err());
        for i in 0..LIMIT {
            queue(&db, "hs-1", &format!("note {i}"), Answerer::Owner).unwrap();
        }
        let e = queue(&db, "hs-1", "one more", Answerer::Owner)
            .unwrap_err()
            .to_string();
        assert!(e.contains("at most"), "{e}");
    }
}
