//! Helpers a main chat reply put to work move to a job of their own (`docs/WORK_STREAMS.md`).
//! What they report then stays in that job's chat, and the main chat hears when the job needs the
//! owner or ends. HQ's code moves them once the reply is over, so it does not rest on the model
//! choosing to, and every way of starting a helper is covered.

use super::record::SharedRecord;
use hq_core::frames::{SessionsSync, StreamUpdate};
use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
use hq_db::streams::{self, Stream};
use hq_db::{Database, tasks};
use hq_tools::harness_session::Purpose;
use rusqlite::Connection;
use serde_json::{Map, Value, json};
use tokio::sync::broadcast::Sender;

const MAX_TITLE_CHARS: usize = 60;
const NO_TITLE: &str = "Helpers at work";
/// The database stamps a session to the whole second, so one started as the reply began can read
/// as a moment older than it.
const SLACK: chrono::Duration = chrono::Duration::seconds(1);

/// What the main chat is told, and what the job's chat opens with.
struct Handed {
    stream: Stream,
    /// The new line in the main chat, for a job that did not exist before.
    line: Option<hq_db::chat::StoredMessage>,
}

/// Moves the helpers this main chat reply started into a job. Does nothing for any other chat, for
/// a reply off the record, when the reply started no helper that does work of its own, and while
/// the main chat holds a job card or a charter: what those allow is tied to that chat
/// (`docs/techdebt/jobs-under-a-card-stay-in-main.md`).
pub(super) fn hand_off(db: &Database, tx: &Sender<String>, thread_id: &str, record: &SharedRecord) {
    let began = {
        let r = record.lock().unwrap_or_else(|e| e.into_inner());
        if r.is_off_record() {
            return;
        }
        r.began_ms()
    };
    let Some(began) = i64::try_from(began)
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis)
    else {
        return;
    };
    let moved = holds_authority(db, thread_id).and_then(|held| match held {
        true => Ok(None),
        false => db.with_conn(|c| move_helpers(c, thread_id, began - SLACK)),
    });
    match moved {
        Ok(Some(handed)) => announce(tx, handed),
        Ok(None) => {}
        Err(e) => tracing::warn!(thread_id, "helpers were not moved to a job: {e:#}"),
    }
}

/// Whether something the owner approved for this chat alone covers its helpers.
fn holds_authority(db: &Database, thread_id: &str) -> anyhow::Result<bool> {
    let scope = format!("web:{thread_id}");
    let now = chrono::Utc::now().timestamp();
    Ok(
        hq_db::job_cards::active_for_scope(db, &scope, now)?.is_some()
            || hq_db::charters::active_for_scope(db, &scope, now)?.is_some(),
    )
}

fn announce(tx: &Sender<String>, handed: Handed) {
    let Handed { stream, line } = handed;
    let _ = tx.send(
        StreamUpdate {
            thread_id: Some(stream.home_thread.clone()),
            stream_thread_id: stream.thread_id.clone(),
            message_id: stream.fork_message_id.clone(),
            title: stream.title.clone(),
            status: streams::RUNNING.into(),
            reply: line.map_or(Value::Null, |line| json!(line)),
            ..Default::default()
        }
        .wire(),
    );
    for thread in [stream.home_thread, stream.thread_id] {
        let _ = tx.send(
            SessionsSync {
                thread_id: Some(thread),
            }
            .wire(),
        );
    }
}

fn move_helpers(
    c: &Connection,
    main: &str,
    since: chrono::DateTime<chrono::Utc>,
) -> anyhow::Result<Option<Handed>> {
    if !hq_db::chat::is_main_thread(c, main)? {
        return Ok(None);
    }
    // `created_at` is SQLite's `datetime('now')`.
    let cutoff = since.format("%Y-%m-%d %H:%M:%S").to_string();
    let tx = hq_db::write_tx::immediate(c)?;
    let mut started: Vec<HarnessSessionRow> = registry::list_for_thread(&tx, main)?
        .into_iter()
        .filter(|s| s.status == registry::STATUS_RUNNING && s.created_at >= cutoff)
        .collect();
    // A worker brought in by an older lead, and a reviewer or monitor of another task, belong to
    // work that stays where it is.
    let works = |s: &HarnessSessionRow| {
        Purpose::parse(&s.purpose).map_or(true, Purpose::does_the_tasks_work)
    };
    let new: Vec<String> = started.iter().map(|s| s.id.clone()).collect();
    started.retain(|s| s.parent_session_id.as_ref().is_none_or(|p| new.contains(p)));
    let worked_on: Vec<Option<String>> = started
        .iter()
        .filter(|s| works(s))
        .map(|s| s.mission_id.clone())
        .collect();
    if worked_on.is_empty() {
        return Ok(None);
    }
    started.retain(|s| works(s) || s.mission_id.is_none() || worked_on.contains(&s.mission_id));
    started.reverse();

    let task_ids: Vec<&str> = started
        .iter()
        .filter_map(|s| s.mission_id.as_deref())
        .collect();
    let (stream, line) = match streams::job_for_tasks(&tx, main, &task_ids)? {
        Some(stream) => {
            streams::reopen(&tx, &stream)?;
            (stream, None)
        }
        None => {
            let title = title(&tx, main, &task_ids)?;
            let said = format!("Moved to its own job, so this chat stays free: {title}");
            let (stream, line) = open_job(&tx, main, &title, &said, &Value::Null)?;
            (stream, Some(line))
        }
    };
    for session in &started {
        registry::set_owner(&tx, &session.id, Some(&stream.thread_id))?;
    }
    hq_db::helper_waits::move_since(&tx, main, &stream.thread_id, since.timestamp())?;
    hq_db::chat::add_message_with_meta(
        &tx,
        &stream.thread_id,
        "assistant",
        &roster(&tx, &started)?,
        Some(&json!({ "source": { "kind": "hq", "from": "main" } })),
    )?;
    tx.commit()?;
    Ok(Some(Handed { stream, line }))
}

/// A new job chat and the line in the main chat that its card hangs under, which says `said` and
/// carries `extra` meta beside the card's mark.
pub(super) fn open_job(
    c: &Connection,
    main: &str,
    title: &str,
    said: &str,
    extra: &Value,
) -> anyhow::Result<(Stream, hq_db::chat::StoredMessage)> {
    let title = &clip(title);
    let thread_id = streams::create_chat(c, title)?;
    let mut meta = extra.as_object().cloned().unwrap_or_else(Map::new);
    meta.insert(
        streams::META_KEY.into(),
        streams::started_mark(&thread_id, title),
    );
    let line =
        hq_db::chat::add_message_with_meta(c, main, "assistant", said, Some(&Value::Object(meta)))?;
    streams::add(
        c,
        &thread_id,
        main,
        &line.message_id,
        title,
        &chrono::Utc::now().to_rfc3339(),
    )?;
    let stream =
        streams::of(c, &thread_id)?.ok_or_else(|| anyhow::anyhow!("the job was not recorded"))?;
    let line = hq_db::chat::get_stored(c, main, &line.message_id)?
        .ok_or_else(|| anyhow::anyhow!("the job's line was not saved"))?;
    Ok((stream, line))
}

/// The job's name: the goal the work is a step of, else its task, else what the owner last wrote.
fn title(c: &Connection, main: &str, task_ids: &[&str]) -> anyhow::Result<String> {
    for id in task_ids {
        if let Some(step) = hq_db::goals::task(c, id)?
            && let Some(goal) = hq_db::goals::get(c, &step.goal_id)?
        {
            return Ok(clip(&goal.spec.title));
        }
    }
    for id in task_ids {
        if let Some(task) = tasks::get_task(c, id)? {
            return Ok(clip(&task.title));
        }
    }
    let asked = hq_db::chat::get_messages(c, main, 20)?
        .into_iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| super::thread::thread_title(&hq_agent::threads::strip_hq_context(&m.content)))
        .filter(|t| !t.is_empty());
    Ok(asked.map_or_else(|| NO_TITLE.into(), |t| clip(&t)))
}

fn clip(title: &str) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.chars().count() <= MAX_TITLE_CHARS {
        return title;
    }
    let cut: String = title.chars().take(MAX_TITLE_CHARS).collect();
    format!("{}...", cut.trim_end())
}

/// Who is on the job, for the top of its chat.
fn roster(c: &Connection, started: &[HarnessSessionRow]) -> anyhow::Result<String> {
    let mut text = String::from("Helpers put on this job:");
    for session in started {
        let what = match session.mission_id.as_deref() {
            Some(id) => tasks::get_task(c, id)?.map(|t| clip(&t.title)),
            None => None,
        };
        let what = what.or_else(|| session.goal.as_deref().map(clip));
        text.push_str(&format!("\n- {} on {}", session.harness, session.host));
        if let Some(what) = what {
            text.push_str(&format!(": {what}"));
        }
    }
    Ok(text)
}
