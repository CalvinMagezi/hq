//! A helper start from a chat that found every slot taken waits in line: the chat is noted, the
//! model says so, and HQ tells that chat when a slot frees (`hq-web`'s session driver).

use hq_db::Database;

use super::admit;

/// Turns a ceiling refusal into a noted wait when the start came from the main chat or a topic
/// chat. Every other error, and every other caller, is passed through unchanged.
pub(super) fn queue(db: &Database, thread: Option<&str>, err: anyhow::Error) -> anyhow::Error {
    let text = format!("{err:#}");
    // A charter's own cap and a full lane have their own queues.
    if !text.contains(admit::WAIT_WORDS) || !text.contains("agent_host.max_live_helpers") {
        return err;
    }
    let Some(thread) = thread else { return err };
    let noted = db.with_conn(|c| {
        if !hq_db::chat::is_owner_thread(c, thread)? {
            return Ok(false);
        }
        hq_db::helper_waits::note(c, thread, chrono::Utc::now().timestamp())?;
        Ok(true)
    });
    match noted {
        Ok(true) => {
            let live = admit::running_now(db).unwrap_or_else(admit::ceiling);
            anyhow::anyhow!(
                "{text} HQ noted that this chat is waiting and tells it when a slot frees. Tell the owner: \"Waiting for a helper slot ({live} in use)\". Do not retry now and do not start it another way; end your turn."
            )
        }
        Ok(false) => err,
        Err(e) => {
            tracing::warn!("could not note a wait for a helper slot: {e:#}");
            err
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> anyhow::Error {
        anyhow::anyhow!(
            "{}: 20 helpers are running and the most HQ runs at once is 20 (agent_host.max_live_helpers).",
            admit::WAIT_WORDS
        )
    }

    #[test]
    fn only_an_owner_chat_is_put_in_line() {
        let db = Database::open_memory().unwrap();
        let main = db
            .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
            .unwrap();
        let waiting = || db.with_conn(|c| hq_db::helper_waits::next(c, 0)).unwrap();

        for thread in [None, Some("some-other-chat")] {
            assert!(
                !queue(&db, thread, full())
                    .to_string()
                    .contains("Waiting for")
            );
        }
        let other = queue(&db, Some(&main), anyhow::anyhow!("no such folder"));
        assert_eq!(other.to_string(), "no such folder");
        assert_eq!(waiting(), None);

        let said = queue(&db, Some(&main), full()).to_string();
        assert!(said.contains("Waiting for a helper slot"), "{said}");
        assert_eq!(waiting(), Some(main));
    }
}
