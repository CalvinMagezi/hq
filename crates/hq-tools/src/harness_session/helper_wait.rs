//! A helper start from a chat that found every slot taken waits in line. HQ keeps the start as it
//! was asked for and runs it by itself when a slot frees (`hq-web`'s session driver).

use std::sync::Arc;

use hq_db::Database;
use hq_db::helper_waits::Wait;
use serde_json::Value;

use super::{WatchingChat, admit, choose, narrow, tainted_launch, unsandboxed};

/// Turns a ceiling refusal into a place in line when the start came from the main chat or a topic
/// chat. Every other error, and every other caller, is passed through unchanged. Called inside the
/// scopes governance ran the start in, so the later run gets the same ones.
pub(super) fn queue(
    db: &Database,
    thread: Option<&str>,
    args: &Value,
    err: anyhow::Error,
) -> anyhow::Error {
    let text = format!("{err:#}");
    // A charter's own cap and a full lane have their own queues.
    if !text.contains(admit::WAIT_WORDS) || !text.contains("agent_host.max_live_helpers") {
        return err;
    }
    let Some(thread) = thread else { return err };
    let noted = db.with_conn(|c| {
        if !hq_db::chat::is_owner_thread(c, thread)? {
            return Ok(None);
        }
        // Two starts HQ may not run later: nothing said off the record is kept, and a helper
        // without its sandbox starts only right after its approval.
        let keep = !unsandboxed::requested(args)
            && !hq_db::topics::dispatch::last_asked_off_record(c, thread)?;
        let kept = keep.then(|| args.to_string());
        let in_line = hq_db::helper_waits::note(
            c,
            thread,
            kept.as_deref(),
            narrow::active(),
            tainted_launch::approved_active(),
            chrono::Utc::now().timestamp(),
        )?;
        Ok(in_line.then_some(keep))
    });
    let keep = match noted {
        Ok(Some(keep)) => keep,
        Ok(None) => return err,
        Err(e) => {
            tracing::warn!("could not note a wait for a helper slot: {e:#}");
            return err;
        }
    };
    let live = admit::running_now(db).unwrap_or_else(admit::ceiling);
    let next = if keep {
        "HQ put this start in line and runs it by itself, exactly as asked, when a slot frees. Do not call again for it and do not start it another way. Other starts you still mean to make can be made now: each takes its own place."
    } else {
        "HQ noted that this chat is waiting and tells it when a slot frees. It cannot start this one by itself (it is off the record or without its sandbox). Do not retry now and do not start it another way."
    };
    anyhow::anyhow!("{text} {next} Tell the owner: \"Waiting for a helper slot ({live} in use)\".")
}

/// What became of a start that was waiting.
#[derive(Debug)]
pub enum Waited {
    /// It runs now, as this session.
    Started(Option<String>),
    /// Every slot is taken again: it keeps its place.
    NoSlot,
    /// No agent or computer can take it now: it keeps its place and the next one is tried.
    Later,
    /// A charter took it into its own queue and wakes the chat for it.
    Charter,
    Failed(String),
}

/// Runs a start that was waiting, as its chat and the way governance first ran it.
pub async fn start_waiting(db: Arc<Database>, wait: &Wait) -> Waited {
    let Some(args) = wait.args.as_deref() else {
        return Waited::Failed("the start was not kept".into());
    };
    let args: Value = match serde_json::from_str(args) {
        Ok(args) => args,
        Err(e) => return Waited::Failed(format!("the kept start could not be read: {e}")),
    };
    let chat = WatchingChat {
        thread: wait.thread_id.clone(),
        driver_turn: false,
        from_ask: false,
    };
    let run = super::tools::run_waiting_start(db, chat, args);
    let result = match (wait.narrowed, wait.approved) {
        (true, _) => narrow::scoped(run).await,
        (false, true) => tainted_launch::approved(run).await,
        (false, false) => run.await,
    };
    outcome(result)
}

fn outcome(result: anyhow::Result<Value>) -> Waited {
    let e = match result {
        Ok(report) => {
            return Waited::Started(report["session_id"].as_str().map(str::to_string));
        }
        Err(e) => e,
    };
    let text = format!("{e:#}");
    if text.contains("HQ queued this start") {
        Waited::Charter
    } else if text.contains(admit::WAIT_WORDS) && text.contains("agent_host.max_live_helpers") {
        Waited::NoSlot
    } else if choose::is_lane_wait(&text) {
        Waited::Later
    } else {
        Waited::Failed(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn full() -> anyhow::Error {
        anyhow::anyhow!(
            "{}: 20 helpers are running and the most HQ runs at once is 20 (agent_host.max_live_helpers).",
            admit::WAIT_WORDS
        )
    }

    fn setup() -> (Database, String) {
        let db = Database::open_memory().unwrap();
        let main = db
            .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
            .unwrap();
        (db, main)
    }

    fn line(db: &Database) -> Vec<Wait> {
        db.with_conn(hq_db::helper_waits::list).unwrap()
    }

    #[test]
    fn only_an_owner_chat_is_put_in_line() {
        let (db, main) = setup();
        let args = json!({"harness": "claude-code", "prompt": "fix the build"});
        for thread in [None, Some("some-other-chat")] {
            let said = queue(&db, thread, &args, full()).to_string();
            assert!(!said.contains("Waiting for"), "{said}");
        }
        let other = queue(&db, Some(&main), &args, anyhow::anyhow!("no such folder"));
        assert_eq!(other.to_string(), "no such folder");
        assert!(line(&db).is_empty());

        let said = queue(&db, Some(&main), &args, full()).to_string();
        assert!(said.contains("Waiting for a helper slot"), "{said}");
        assert!(said.contains("runs it by itself"), "{said}");
        let kept = line(&db);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].args.as_deref(), Some(args.to_string().as_str()));
        assert!(!kept[0].narrowed && !kept[0].approved);
    }

    #[tokio::test]
    async fn a_narrowed_or_approved_start_keeps_that_mark() {
        let (db, main) = setup();
        narrow::scoped(async { queue(&db, Some(&main), &json!({"n": 1}), full()) }).await;
        tainted_launch::approved(async { queue(&db, Some(&main), &json!({"n": 2}), full()) }).await;
        let kept = line(&db);
        assert_eq!((kept[0].narrowed, kept[0].approved), (true, false));
        assert_eq!((kept[1].narrowed, kept[1].approved), (false, true));
    }

    #[test]
    fn a_start_without_its_sandbox_or_off_the_record_is_not_kept() {
        let (db, main) = setup();
        let off = json!({"sandbox": "off", "prompt": "use my login"});
        let said = queue(&db, Some(&main), &off, full()).to_string();
        assert!(said.contains("cannot start this one by itself"), "{said}");
        assert_eq!(line(&db)[0].args, None);

        db.with_conn(|c| {
            hq_db::helper_waits::clear_all(c)?;
            let off_record = hq_db::chat::Marks {
                off_record: true,
                ..Default::default()
            };
            hq_db::chat::add_message_marked(c, &main, "user", "secret", None, None, &off_record)?;
            Ok(())
        })
        .unwrap();
        queue(&db, Some(&main), &json!({"prompt": "secret"}), full());
        assert_eq!(line(&db)[0].args, None);
    }

    #[test]
    fn a_later_refusal_says_whether_it_keeps_its_place() {
        let started = outcome(Ok(json!({"session_id": "s1"})));
        assert!(matches!(started, Waited::Started(Some(id)) if id == "s1"));
        assert!(matches!(outcome(Err(full())), Waited::NoSlot));
        let lane = anyhow::anyhow!("no agent can take this now");
        assert!(matches!(outcome(Err(lane)), Waited::Later));
        let charter = anyhow::anyhow!("no agent can take this. HQ queued this start");
        assert!(matches!(outcome(Err(charter)), Waited::Charter));
        let gone = anyhow::anyhow!("the folder is gone");
        assert!(matches!(outcome(Err(gone)), Waited::Failed(_)));
    }
}
