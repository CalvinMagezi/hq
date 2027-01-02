//! A goal followed from the main chat reports into a job of its own (`docs/GOALS.md`). The job
//! gets every update. The main chat gets the line the job's card hangs under, and after that only
//! what needs the owner or ends the goal. A goal set up in a topic keeps reporting to the topic.

use super::{WsState, post_assistant_message};
use hq_core::frames::StreamUpdate;
use hq_core::goal::State;
use hq_db::streams::{self, Stream};
use hq_tools::goals::report::Update;
use serde_json::{Value, json};

/// Posts one goal update where it belongs. False when it could not be posted now, and so is to be
/// said again: a chat with a reply under way hears it next time, not in the middle of it.
pub(crate) fn post_goal_update(state: &WsState, update: &Update, notice: &Value) -> bool {
    match try_post(state, update, notice) {
        Ok(posted) => posted,
        Err(e) => {
            tracing::warn!(goal = %update.goal_id, "goals: could not post an update: {e:#}");
            false
        }
    }
}

fn try_post(state: &WsState, update: &Update, notice: &Value) -> anyhow::Result<bool> {
    let replying = |thread: &str| {
        state
            .active_chat_turns
            .try_read()
            .map_or(true, |turns| turns.contains_key(thread))
    };
    let (goal, main, job) = state.db.with_conn(|c| {
        let goal = hq_db::goals::require(c, &update.goal_id)?;
        let main = hq_db::chat::main_thread(c)?.thread_id;
        let job = match goal.thread_id.as_deref() {
            Some(thread) => streams::of(c, thread)?,
            None => None,
        };
        Ok((goal, main, job))
    })?;
    // A topic's own chat, which `report_thread` kept: not the main chat and not a job.
    if job.is_none() && update.thread_id != main {
        return Ok(!replying(&update.thread_id)
            && post_assistant_message(state, &update.thread_id, &update.text, notice).is_some());
    }

    let Some(job) = job else {
        if replying(&main) {
            return Ok(false);
        }
        let job = open(state, &main, update, &goal.spec.title, notice)?;
        end_if_over(state, &job, goal.state)?;
        return Ok(true);
    };
    if replying(&job.thread_id) || (update.for_owner && replying(&job.home_thread)) {
        return Ok(false);
    }
    if goal.state.is_running() && !job.open() {
        state.db.with_conn(|c| streams::reopen(c, &job))?;
        card(state, &job, streams::RUNNING);
    }
    if post_assistant_message(state, &job.thread_id, &update.text, notice).is_none() {
        return Ok(false);
    }
    if update.for_owner {
        post_assistant_message(state, &job.home_thread, &update.text, notice);
    }
    end_if_over(state, &job, goal.state)?;
    Ok(true)
}

/// Closes the card of a goal that has stopped. What there was to say is said, so nothing more is
/// posted in the main chat.
fn end_if_over(state: &WsState, job: &Stream, goal: State) -> anyhow::Result<()> {
    if goal.is_running() {
        return Ok(());
    }
    let status = match goal {
        State::Met => streams::DONE,
        _ => streams::STOPPED,
    };
    let now = chrono::Utc::now().to_rfc3339();
    if state
        .db
        .with_conn(|c| streams::settle(c, job, status, &now))?
    {
        card(state, job, status);
    }
    Ok(())
}

/// Makes the goal's job. The line its card hangs under is the update itself.
fn open(
    state: &WsState,
    main: &str,
    update: &Update,
    title: &str,
    notice: &Value,
) -> anyhow::Result<Stream> {
    let (job, line) = state.db.with_conn(|c| {
        let tx = hq_db::write_tx::immediate(c)?;
        let (job, line) = super::worker::open_job(&tx, main, title, &update.text, notice)?;
        hq_db::goals::set_thread(&tx, &update.goal_id, &job.thread_id)?;
        tx.commit()?;
        Ok((job, line))
    })?;
    state.broadcast(
        &StreamUpdate {
            thread_id: Some(job.home_thread.clone()),
            stream_thread_id: job.thread_id.clone(),
            message_id: job.fork_message_id.clone(),
            title: job.title.clone(),
            status: streams::RUNNING.into(),
            reply: json!(line),
            ..Default::default()
        }
        .wire(),
    );
    post_assistant_message(state, &job.thread_id, &update.text, notice);
    Ok(job)
}

/// Tells devices how the job's card stands now.
fn card(state: &WsState, job: &Stream, status: &str) {
    state.broadcast(
        &StreamUpdate {
            thread_id: Some(job.home_thread.clone()),
            stream_thread_id: job.thread_id.clone(),
            message_id: job.fork_message_id.clone(),
            title: job.title.clone(),
            status: status.into(),
            ..Default::default()
        }
        .wire(),
    );
}
