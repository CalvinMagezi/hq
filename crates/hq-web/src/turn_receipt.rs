//! What a reply changed: "HQ changed 3 notes", read from the records the writes left.
//!
//! A reply to a typed message carries a short list of the notes HQ wrote while answering it, so
//! the owner can go from the answer to the notes (and Keep or Undo them there). It is read from
//! `note_provenance` through the session that answered the message, never from the reply's text,
//! and it is one count and a few paths, not the notes.

use serde_json::{Value, json};

/// Paths a reply carries. The count covers every note.
const LISTED: usize = 5;

/// Names the owner's message a reply answers, as `meta.turn`, so a client can ask what HQ saved
/// or changed for that turn after the reply is shown (memories are written once it is).
pub(crate) fn add_turn(meta: &mut Option<Value>, user_message: Option<&str>) {
    let Some(message) = user_message else { return };
    let meta = meta.get_or_insert_with(|| Value::Object(Default::default()));
    meta["turn"] = json!(message);
}

/// Adds `changed_notes` to a reply's meta when HQ wrote notes while answering `user_message`.
/// A reply that wrote none gets nothing.
pub(crate) fn add_changed_notes(
    db: &hq_db::Database,
    meta: &mut Option<Value>,
    user_message: Option<&str>,
) {
    let Some(message) = user_message else { return };
    let receipt = db
        .with_conn(|c| hq_db::turn_sessions::receipt(c, message, LISTED))
        .unwrap_or_default();
    // Topic moves and Needs-you clears the turn made count too, as `items`.
    let items = db
        .with_conn(|c| hq_db::turn_actions::counts(c, message))
        .map(|c| c.total())
        .unwrap_or(0);
    if receipt.count == 0 && items == 0 {
        return;
    }
    let meta = meta.get_or_insert_with(|| Value::Object(Default::default()));
    // `turn` is the owner's message that began the turn: what the reply's Undo is asked about
    // (`POST /api/turn/undo`), since the reply itself is a different message.
    meta["changed_notes"] =
        json!({"count": receipt.count, "paths": receipt.paths, "turn": message});
    if items > 0 {
        meta["changed_notes"]["items"] = json!(items);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::provenance::{Attribution, SourceKind};

    fn wrote(db: &hq_db::Database, session: &str, path: &str, hash: &str) {
        db.with_conn(|c| {
            hq_db::provenance::record(
                c,
                path,
                hash,
                &Attribution {
                    actor_id: Some("hq"),
                    source_kind: Some(SourceKind::Agent),
                    session_id: Some(session),
                    task_id: None,
                },
            )?;
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_reply_lists_the_notes_its_turn_wrote_and_a_quiet_reply_gets_nothing() {
        let db = hq_db::Database::open_memory().unwrap();
        let (asked, quiet) = db
            .with_conn(|c| {
                let t = hq_db::chat::main_thread(c)?;
                let a = hq_db::chat::add_message(c, &t.thread_id, "user", "save these")?;
                let q = hq_db::chat::add_message(c, &t.thread_id, "user", "hello")?;
                hq_db::turn_sessions::record(c, "s-1", &a.message_id)?;
                hq_db::turn_sessions::record(c, "s-2", &q.message_id)?;
                Ok((a.message_id, q.message_id))
            })
            .unwrap();
        for i in 0..7 {
            wrote(&db, "s-1", &format!("Notebooks/n{i}.md"), &format!("h{i}"));
        }

        let mut meta = None;
        add_changed_notes(&db, &mut meta, Some(&asked));
        let changed = &meta.as_ref().unwrap()["changed_notes"];
        assert_eq!(changed["count"], 7);
        assert_eq!(changed["turn"], asked.as_str());
        assert_eq!(changed["paths"].as_array().unwrap().len(), LISTED);

        let mut none = None;
        add_changed_notes(&db, &mut none, Some(&quiet));
        add_changed_notes(&db, &mut none, None);
        assert!(none.is_none(), "a reply that wrote no note carries no list");

        // A turn that only tidied topics or cleared the inbox still says so, in `items`.
        let tidy = db
            .with_conn(|c| {
                let t = hq_db::chat::main_thread(c)?;
                let m = hq_db::chat::add_message(c, &t.thread_id, "user", "tidy")?;
                hq_db::turn_sessions::record(c, "s-3", &m.message_id)?;
                hq_db::turn_actions::record(c, "s-3", hq_db::turn_actions::KIND_TOPIC, "4")?;
                hq_db::turn_actions::record(c, "s-3", hq_db::turn_actions::KIND_CLEAR, "i1")?;
                Ok(m.message_id)
            })
            .unwrap();
        let mut only = None;
        add_changed_notes(&db, &mut only, Some(&tidy));
        let c = &only.unwrap()["changed_notes"];
        assert_eq!(
            (c["count"].as_u64(), c["items"].as_u64()),
            (Some(0), Some(2))
        );

        // Every reply names its turn; other meta on the reply is kept.
        let mut named = Some(json!({"from_topics": []}));
        add_turn(&mut named, Some(&asked));
        add_turn(&mut none, None);
        assert_eq!(named.as_ref().unwrap()["turn"], asked.as_str());
        assert!(named.unwrap().get("from_topics").is_some());

        // Other meta on the reply is kept.
        let mut other = Some(json!({"from_topics": []}));
        add_changed_notes(&db, &mut other, Some(&asked));
        assert!(other.as_ref().unwrap().get("from_topics").is_some());
        assert_eq!(other.unwrap()["changed_notes"]["count"], 7);
    }
}
