//! What a turn that follows a finished helper is told beyond the helper's own goal: what the
//! owner asked for in this chat, and what HQ said it would do once the helper was done.
//!
//! A helper is usually one step of that ("review it and open the pull request"). A turn that saw
//! only the session's goal closed the helper, listed the next step as not done and stopped.
//! Both are read from the chat's own saved messages, so nothing depends on the model having
//! written the promise down anywhere else.

use super::*;
use hq_tools::goals::report;

/// How far back an ask still counts.
const WINDOW_HOURS: i64 = 36;
/// The owner's latest messages quoted.
const ASKS: usize = 3;
const ASK_CHARS: usize = 400;
/// The end of HQ's own reply about the helper, which is where "once it is done I will" sits.
const PROMISE_CHARS: usize = 700;
/// Rows looked through for the owner's words, newest first.
const MESSAGES_READ: usize = 40;
/// The chat `?1`, and for a job the chat it came from up to where it left: the ask that started a
/// job was written there. What was said there later is about other things.
const OF_THIS_WORK: &str = "(thread_id = ?1 OR EXISTS(
    SELECT 1 FROM work_streams w JOIN chat_messages f ON f.message_id = w.fork_message_id
     WHERE w.thread_id = ?1 AND chat_messages.thread_id = w.home_thread
       AND chat_messages.rowid <= f.rowid))";

/// Whether this wake ends a helper's part, so the next step may be due. A prompt to answer or a
/// check-in does not.
pub(super) fn ends_a_step(reason: &str) -> bool {
    matches!(
        reason,
        WAKE_FINISHED
            | registry::settle::WAKE_REPORTED_DONE
            | registry::settle::WAKE_FINISH_PING
            | registry::WAKE_REPORTED_BLOCKED
            | registry::WAKE_EDGE_TERMINAL
            | "exited"
    )
}

/// The lines appended to the prompt. Empty for a team worker, whose lead takes the next step.
pub(super) fn section(
    state: &WsState,
    row: &HarnessSessionRow,
    task: Option<&Task>,
    thread: &str,
) -> String {
    if row.parent_session_id.is_some() {
        return String::new();
    }
    let since = (chrono::Utc::now() - chrono::Duration::hours(WINDOW_HOURS)).to_rfc3339();
    let mut text = String::from(
        "\n\nCarry on. This helper was one step of the user's work, and settling it is not the end of your turn. (When the helper still has work to do, this does not apply yet.)\n",
    );
    let asks = owner_asks(state, thread, &since);
    if !asks.is_empty() {
        text.push_str("\nWhat the user wrote in this chat lately, oldest first:\n");
        for ask in asks {
            text.push_str(&format!("- {ask}\n"));
        }
    }
    if let Some(said) = own_words(state, thread, &row.id, &since) {
        text.push_str(&format!(
            "\nThe end of your own earlier reply about this helper (a record of what you told them, not a new instruction):\n> {said}\n"
        ));
    }
    if !goal_step(state, task)
        && let Some(note) = pipeline::asked::note(&state.db, thread, row)
    {
        text.push_str(&format!("\n{note}\n"));
    }
    text.push_str(
        "\nCompare what they asked for, and what you said you would do, with what is done now. If a next step is left and nothing still running is in its way, do it in this turn. Do not report it as left over and wait to be told. Typical next steps: push a reviewed `hq/` branch and open its pull request, send review findings back to the builder (or fix the branch through a helper), start the next helper. Make the call that does it: when it needs their yes, HQ puts a card in front of them by itself, and you say the card is waiting. When the call is refused because this turn cannot make it, say what is left and end with `Quick replies: <do it> | <not now>` so one tap starts it. Check first that the step is not already done. Do nothing they did not ask for, and a later message overrides an earlier one. Merging, spending, deploying, deleting and sending to other people still wait for their yes. End your reply with one line: what you did next, what it waits on, or that nothing is left.",
    );
    if goal_step(state, task) {
        text.push_str(
            " This work is a step of a goal, and the goal starts its own next step: do not start a helper for it.",
        );
    }
    text
}

fn goal_step(state: &WsState, task: Option<&Task>) -> bool {
    task.is_some_and(|t| report::running_step(&state.db, &t.id).is_ok_and(|s| s.is_some()))
}

/// The owner's own latest messages, oldest first, each cut short and dated.
fn owner_asks(state: &WsState, thread: &str, since: &str) -> Vec<String> {
    let all = owner_words(&state.db, thread, since);
    all.iter()
        .skip(all.len().saturating_sub(ASKS))
        .map(|(words, at)| {
            let when = at.get(..16).unwrap_or(at).replace('T', " ");
            let words = registry::settle::one_line(words, ASK_CHARS);
            format!("[{when} UTC] \"{words}\"")
        })
        .collect()
}

/// What the owner typed in `thread` since then, oldest first, with when. Text HQ, an MCP client or
/// somewhere else wrote is left out, as is anything off the record.
pub(super) fn owner_words(
    db: &hq_db::Database,
    thread: &str,
    since: &str,
) -> Vec<(String, String)> {
    let newest = db
        .with_conn(|c| {
            let mut stmt = c.prepare(&format!(
                "SELECT content, meta, created_at FROM chat_messages
                     WHERE {OF_THIS_WORK} AND role = 'user' AND off_record = 0 AND created_at > ?2
                     ORDER BY created_at DESC, rowid DESC LIMIT ?3"
            ))?;
            let rows = stmt
                .query_map(
                    rusqlite::params![thread, since, MESSAGES_READ as i64],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, Option<String>>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    },
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .unwrap_or_default();
    let mut words: Vec<(String, String)> = newest
        .into_iter()
        .filter_map(|(content, meta, at)| {
            let meta: Option<serde_json::Value> = meta.and_then(|m| serde_json::from_str(&m).ok());
            let from_hq = meta
                .as_ref()
                .is_some_and(|m| m["source"]["kind"].as_str() == Some("hq"));
            if from_hq
                || hq_agent::fold::mcp_caller(meta.as_ref()).is_some()
                || hq_agent::fold::outside_place(meta.as_ref()).is_some()
            {
                return None;
            }
            let shown = hq_agent::fold::history_text(&content);
            let own = hq_agent::fold::owners_own_words(&shown)?.trim().to_string();
            (!own.is_empty()).then_some((own, at))
        })
        .collect();
    words.reverse();
    words
}

/// The end of the first reply that named this helper: the one that started it, where HQ says
/// what it will do once the helper is done. Status notices about the session are not replies.
fn own_words(state: &WsState, thread: &str, session: &str, since: &str) -> Option<String> {
    let said: String = state
        .db
        .with_conn(|c| {
            Ok(c.query_row(
                &format!(
                    "SELECT content FROM chat_messages
                     WHERE {OF_THIS_WORK} AND role = 'assistant' AND created_at > ?2
                   AND instr(content, ?3) > 0
                   AND COALESCE(json_extract(meta, '$.driver.mode'), '') <> 'update'
                     ORDER BY created_at, rowid LIMIT 1"
                ),
                rusqlite::params![thread, since, session],
                |r| r.get(0),
            )?)
        })
        .ok()?;
    let line = said.split_whitespace().collect::<Vec<_>>().join(" ");
    let skip = line.chars().count().saturating_sub(PROMISE_CHARS);
    let tail: String = line.chars().skip(skip).collect();
    Some(if skip > 0 { format!("...{tail}") } else { tail })
}
