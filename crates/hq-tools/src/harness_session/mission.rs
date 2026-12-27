//! Ties a harness session to the HQ task it works on. The task is the durable
//! mission record: each lifecycle event leaves a comment on it and moves its
//! status forward, but only from a state the event expects. The supervisor never
//! marks a task complete: a session saying it is done is not evidence. The owner
//! completes it, or, once `tasks.verification` is enforced, the verifier does
//! (task verification) from facts the session could not write.
//!
//! Every caller writes here right after winning the registry claim for the
//! event (`claim_state_alert`, `set_status_exited_if_running`), so a daemon
//! restart or an overlapping sweep records each event once. A host that cannot
//! be reached produces no event, so an asleep laptop never moves a task.
//!
//! Comments never quote the agent's screen. Pane text is untrusted (it taints a
//! session read through `harness_session_logs`), while task comments are read
//! back as trusted input, so they point at the logs instead. The one exception
//! is a crashed stack run's `blocked_reason`: the error a CLI died on is the
//! reason, so a short last paragraph is quoted there, labelled as the agent's.

use super::category::Purpose;
use anyhow::{Result, anyhow, bail};
use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
use hq_db::tasks::{self as t, Task};
use rusqlite::Connection;
use serde::Serialize;

pub(crate) const COMMENT_AUTHOR: &str = "harness-session";
/// Longest screen text quoted in a crashed run's `blocked_reason`, well under
/// `t::MAX_BLOCK_TEXT_CHARS` so the reason around it always fits.
const MAX_QUOTED_SCREEN_CHARS: usize = 300;

/// A lifecycle event of a session.
#[derive(Debug, Clone, Copy)]
pub enum Event {
    Launched,
    /// An existing session was attached to the task after it started.
    Linked,
    Resumed,
    /// A person or HQ sent the session a new instruction.
    Steered,
    Blocked,
    /// A launch ended at a startup dialog, so the prompt was never typed and
    /// nothing is working on the task until someone answers it.
    BlockedAtLaunch,
    /// The host's `done`: the agent finished a turn, not necessarily the task.
    Finished,
    /// A stack specialist's one-shot run ended with output on screen: the run is
    /// its whole turn, so this is `Finished` for a session that will not come back.
    RunEnded,
    /// A stack specialist's one-shot run ended with a non-zero exit code (or
    /// nothing on screen on a host that reports no code): the run did not
    /// finish, so the task is blocked like an exit. A run is never resumed.
    RunFailed,
    Exited,
    /// The agent stopped at an authentication or API error screen. Its turn did not run, so this
    /// is not `Finished`: the task is blocked and the error line (the note) says why.
    ErrorScreen,
    /// The agent could not save a refreshed login to the Keychain (usually its sandbox blocking the
    /// write). Like `ErrorScreen`, nothing ran and the task is blocked, but the owner's sign-in is
    /// not known to be bad, so the words must not say it is.
    LoginRefreshFailed,
    /// The agent's connection dropped and HQ gave up waiting for it (`network_drop`). It did not
    /// finish, so the task is blocked, never sent to review.
    NetworkParked,
    Stopped,
    /// The helper itself reported (`report_blocked`) that it cannot go on without something from
    /// the owner, so the task is blocked and says what it needs instead of sitting in progress.
    ReportedBlocked,
    /// The supervisor dismissed a known harmless prompt; commented once per session.
    PromptDismissed,
    /// The helper itself said (`report_done`) that it finished, with what it did and where its
    /// output is. Moves the task like a finished turn, and the note carries the report.
    ReportedDone,
}

/// The linked task after an event was recorded on it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TaskLink {
    pub task_id: String,
    pub display_id: String,
    pub status: String,
    /// Whether this event changed the task's status.
    pub moved: bool,
}

/// Internal id of the task a new session will work on. Runs before anything
/// is launched, so a bad id never leaves an untracked workspace behind.
pub fn resolve_task(conn: &Connection, id_or_display_id: &str) -> Result<String> {
    let task = t::get_task(conn, id_or_display_id)?
        .ok_or_else(|| anyhow!("no task '{id_or_display_id}'"))?;
    if task.archived_at.is_some() {
        bail!(
            "task {} is archived; restore it before launching work on it",
            task.display_id
        );
    }
    if task.status == t::STATUS_COMPLETE {
        bail!(
            "task {} is complete; reopen it before launching work on it",
            task.display_id
        );
    }
    Ok(task.id)
}

/// Record `event` on the session's task. `None` when the session has no task,
/// or its `mission_id` no longer matches one.
pub fn record(
    conn: &Connection,
    session: &HarnessSessionRow,
    event: Event,
) -> Result<Option<TaskLink>> {
    record_with_note(conn, session, event, None)
}

/// `record`, with `note` added to the comment the event leaves on the task.
pub fn record_with_note(
    conn: &Connection,
    session: &HarnessSessionRow,
    event: Event,
    note: Option<&str>,
) -> Result<Option<TaskLink>> {
    // One transaction, so two events for a session that arrive together cannot
    // interleave their lease changes.
    t::in_write_tx(conn, |conn| record_in(conn, session, event, note))
}

/// Most files named in a note, and the longest path kept: an agent's own account is data, and a
/// task comment is not the place for a megabyte of it.
const NOTE_MAX_FILES: usize = 12;
const NOTE_MAX_PATH_CHARS: usize = 160;

/// What a finished turn of an ACP agent adds to its task: what git shows it changed when the host
/// could read that, else the files its tools reported editing, and the tokens it used. A reported
/// list says plainly that it is the agent's own account and not a check.
pub fn turn_note(facts: &crate::agent_host::AcpFacts) -> Option<String> {
    turn_note_owning(facts, &[])
}

/// [`turn_note`] for a helper that owns paths in a folder it shares (`owns`, relative to its
/// folder): a change outside them is named.
pub fn turn_note_owning(facts: &crate::agent_host::AcpFacts, owns: &[String]) -> Option<String> {
    turn_note_holding(facts, owns, &[])
}

/// [`turn_note_owning`] for a session that also started workers who own paths in its folder
/// (`held`): an edit of its own inside those paths is named.
pub fn turn_note_holding(
    facts: &crate::agent_host::AcpFacts,
    owns: &[String],
    held: &[super::turn_changes::Held],
) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(changes) = &facts.changes {
        parts.extend(super::turn_changes::sentence(changes, owns));
        parts.extend(super::turn_changes::held_sentence(changes, held));
    } else if !facts.touched.is_empty() {
        let shown: Vec<String> = facts
            .touched
            .iter()
            .take(NOTE_MAX_FILES)
            .map(|p| clean_path(p))
            .collect();
        let more = facts.touched.len().saturating_sub(NOTE_MAX_FILES);
        let tail = if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        };
        parts.push(format!(
            "Files its edit tools reported (the agent's own account, check `git diff`): {}{tail}.",
            shown.join(", ")
        ));
    }
    if let Some(plan) = facts.plan.as_ref().filter(|p| p.total > 0) {
        // Counts only: the step wording is the agent's, and a task comment is not its place.
        parts.push(format!(
            "Its own plan: {} of {} steps marked done.",
            plan.done, plan.total
        ));
    }
    if let Some(tokens) = facts.turn_tokens {
        parts.push(format!("Tokens this turn: {tokens}."));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// A path on one line, no control characters, shortened from the front.
fn clean_path(path: &str) -> String {
    let flat: String = path.chars().filter(|c| !c.is_control()).collect();
    let count = flat.chars().count();
    if count <= NOTE_MAX_PATH_CHARS {
        return flat;
    }
    let tail: String = flat.chars().skip(count - NOTE_MAX_PATH_CHARS).collect();
    format!("...{tail}")
}

fn record_in(
    conn: &Connection,
    session: &HarnessSessionRow,
    event: Event,
    note: Option<&str>,
) -> Result<Option<TaskLink>> {
    // A task archived under a running session is left alone: its events are not errors.
    let Some(task) = linked_task(conn, session)?.filter(|task| task.archived_at.is_none()) else {
        return Ok(None);
    };
    let siblings_running = match event {
        Event::Exited | Event::RunFailed | Event::BlockedAtLaunch | Event::Stopped => {
            registry::count_running_for_mission(conn, &task.id, &session.id)? > 0
        }
        _ => false,
    };
    let session_running = session.status == registry::STATUS_RUNNING;
    // A monitor or reviewer is about someone else's work on the task: its events
    // are recorded, but it never holds the task's lease or moves its status.
    let does_work = does_the_tasks_work(session);
    let lease = match does_work {
        true => open_lease(conn, &task, session, event, session_running)?,
        false => None,
    };
    let ctx = t::WriteCtx {
        actor: Some(&session.id),
        work_session_id: lease.as_deref(),
        ..Default::default()
    };
    // A turn that ends after the session was stopped says nothing about the work: a stop that
    // arrives first must not be followed by a move to review.
    let stopped_since = matches!(
        event,
        Event::Finished | Event::RunEnded | Event::ReportedDone
    ) && registry::get(conn, &session.id)?
        .is_some_and(|now| now.status == registry::STATUS_STOPPED);
    let next = match target(event, siblings_running, session_running, task.long_horizon)
        .filter(|_| !stopped_since)
    {
        Some((from, to)) if matches!(event, Event::Stopped) => {
            after_stop(conn, &task, session)?.map(|to_instead| (from, to_instead.unwrap_or(to)))
        }
        other => other,
    };
    let moved = match (does_work, next) {
        (true, Some((from, to))) => {
            let reason = match to == t::STATUS_BLOCKED {
                true => Some(blocked_reason(conn, session, event, note)?),
                false => None,
            };
            // A helper that says it is stuck is asking the owner. One that never started is a
            // lane failing, which `tasks.tidy` releases; it is not a decision to queue for anyone.
            let waiting = (to == t::STATUS_BLOCKED && matches!(event, Event::ReportedBlocked))
                .then(|| WAITING_ON_OWNER.to_string());
            advance(conn, &task, from, to, reason, waiting, &ctx)?
        }
        _ => None,
    };
    close_lease(conn, session, event)?;
    if let Some(body) = comment(session, event, moved.as_ref()) {
        let body = match note {
            Some(note) => format!("{body}\n\n{note}"),
            None => body,
        };
        t::add_comment(conn, &task.id, COMMENT_AUTHOR, &body, None)?;
    }
    let status = moved
        .as_ref()
        .map_or(task.status.clone(), |m| m.status.clone());
    Ok(Some(TaskLink {
        task_id: task.id,
        display_id: task.display_id,
        status,
        moved: moved.is_some(),
    }))
}

/// Where a stopped session leaves a task that is still in progress. `None` leaves it alone:
/// someone else holds it, or HQ closed a helper that had finished and will look at the work
/// itself. `Some(Some(_))` overrides the default: a helper stopped during a follow-up on work
/// that was already up for review puts it back there.
fn after_stop(
    conn: &Connection,
    task: &Task,
    session: &HarnessSessionRow,
) -> Result<Option<Option<&'static str>>> {
    if task.status != t::STATUS_IN_PROGRESS
        || t::held_by_other(conn, &task.id, &session.id)?
        || registry::is_hq_close(registry::stop_reason(conn, &session.id)?.as_deref())
    {
        return Ok(None);
    }
    let reviewed = t::list_task_events(conn, &task.id)?
        .iter()
        .rev()
        .find(|e| e.to_status.as_deref() == Some(t::STATUS_IN_PROGRESS))
        .is_some_and(|e| e.from_status.as_deref() == Some(t::STATUS_READY_FOR_REVIEW));
    Ok(Some(reviewed.then_some(t::STATUS_READY_FOR_REVIEW)))
}

/// Attach an existing session to a task, then record the link on the task.
/// Relinking moves the session; the old task keeps its comments.
pub fn link(conn: &Connection, session_id: &str, id_or_display_id: &str) -> Result<TaskLink> {
    let task_id = resolve_task(conn, id_or_display_id)?;
    if !registry::set_mission(conn, session_id, &task_id)? {
        bail!("no harness session '{session_id}'");
    }
    let session = registry::get(conn, session_id)?
        .ok_or_else(|| anyhow!("harness session '{session_id}' vanished while linking"))?;
    record(conn, &session, Event::Linked)?
        .ok_or_else(|| anyhow!("task {task_id} vanished while linking"))
}

/// Whether the session does the task's own work (see `Purpose::does_the_tasks_work`).
/// A purpose this build does not know is treated as work, the historical meaning.
pub(super) fn does_the_tasks_work(session: &HarnessSessionRow) -> bool {
    Purpose::parse(&session.purpose).map_or(true, Purpose::does_the_tasks_work)
}

fn linked_task(conn: &Connection, session: &HarnessSessionRow) -> Result<Option<Task>> {
    match session.mission_id.as_deref() {
        Some(id) => t::get_task(conn, id),
        None => Ok(None),
    }
}

const RESTARTABLE: &[&str] = &[
    t::STATUS_TO_DO,
    t::STATUS_BLOCKED,
    t::STATUS_READY_FOR_REVIEW,
];

/// The statuses an event may move a task from, and where it moves it. No row
/// lists `complete`, so a finished task is never reopened or touched. Linking a
/// session that already ended records the link without restarting the task.
fn target(
    event: Event,
    siblings_running: bool,
    session_running: bool,
    long_horizon: bool,
) -> Option<(&'static [&'static str], &'static str)> {
    // Work that spans many turns is not done, or stuck, because one turn ended or a
    // session exited; the people and agents on it say when it is.
    if long_horizon
        && matches!(
            event,
            Event::Finished
                | Event::ReportedDone
                | Event::RunEnded
                | Event::RunFailed
                | Event::Exited
                | Event::BlockedAtLaunch
                | Event::Stopped
        )
    {
        return None;
    }
    match event {
        Event::Launched | Event::Resumed | Event::Steered => {
            Some((RESTARTABLE, t::STATUS_IN_PROGRESS))
        }
        Event::Linked if session_running => Some((RESTARTABLE, t::STATUS_IN_PROGRESS)),
        Event::Linked => None,
        Event::Finished | Event::RunEnded | Event::ReportedDone => {
            Some((&[t::STATUS_IN_PROGRESS], t::STATUS_READY_FOR_REVIEW))
        }
        Event::Exited | Event::RunFailed if !siblings_running => {
            Some((&[t::STATUS_IN_PROGRESS], t::STATUS_BLOCKED))
        }
        // Nothing ran, whatever else is working on the task: the owner has to fix the login.
        Event::ErrorScreen | Event::LoginRefreshFailed | Event::NetworkParked => {
            Some((&[t::STATUS_IN_PROGRESS], t::STATUS_BLOCKED))
        }
        // The helper said so itself, so a long-horizon task and a running sibling do not hold it.
        Event::ReportedBlocked => Some((&[t::STATUS_IN_PROGRESS], t::STATUS_BLOCKED)),
        Event::BlockedAtLaunch if !siblings_running => {
            Some((&[t::STATUS_IN_PROGRESS], t::STATUS_BLOCKED))
        }
        // Nothing is left working on it, so it must not go on reading as in progress
        // (`after_stop` has the exceptions).
        Event::Stopped if !siblings_running => Some((&[t::STATUS_IN_PROGRESS], t::STATUS_BLOCKED)),
        Event::Exited
        | Event::RunFailed
        | Event::BlockedAtLaunch
        | Event::Blocked
        | Event::Stopped
        | Event::PromptDismissed => None,
    }
}

/// The work lease the session holds on its task after `event`: opened when the
/// session starts or resumes work or is given a new instruction, kept when it
/// already has one on this task, and otherwise whatever it holds now. The
/// session registry decides when a spawned session's lease ends, not a timeout.
fn open_lease(
    conn: &Connection,
    task: &Task,
    session: &HarnessSessionRow,
    event: Event,
    session_running: bool,
) -> Result<Option<String>> {
    let held = t::lease_for_session(conn, &session.id)?;
    let starts_work = match event {
        Event::Launched | Event::Resumed | Event::Steered => true,
        Event::Linked => session_running,
        _ => false,
    };
    if !starts_work {
        return Ok(held.map(|lease| lease.id));
    }
    if let Some(lease) = held.filter(|lease| lease.task_id == task.id) {
        return Ok(Some(lease.id));
    }
    let id = t::open_for_session(
        conn,
        &task.id,
        &session.id,
        &session.id,
        &session.harness,
        &session.host,
        &session.cwd,
    )?;
    Ok(Some(id))
}

/// Ends the session's lease when its turn finishes or the session goes away, so
/// time on the task counts work and not the wait for the next instruction.
fn close_lease(conn: &Connection, session: &HarnessSessionRow, event: Event) -> Result<()> {
    let reason = match event {
        Event::Finished
        | Event::RunEnded
        | Event::ReportedDone
        | Event::ErrorScreen
        | Event::LoginRefreshFailed
        | Event::NetworkParked
        | Event::ReportedBlocked => t::END_RELEASED,
        Event::Exited | Event::RunFailed | Event::Stopped | Event::BlockedAtLaunch => {
            t::END_SESSION_ENDED
        }
        _ => return Ok(()),
    };
    t::close_for_session(conn, &session.id, reason)?;
    Ok(())
}

/// Move `task` to `to` if it is in one of `from`. Claim-safe on its status, so
/// a concurrent edit by a person wins rather than being overwritten.
/// What a task blocked on a dialog waits on.
pub const WAITING_ON_OWNER: &str = "owner";

fn advance(
    conn: &Connection,
    task: &Task,
    from: &[&str],
    to: &str,
    blocked_reason: Option<String>,
    waiting_on: Option<String>,
    ctx: &t::WriteCtx,
) -> Result<Option<Task>> {
    if !from.contains(&task.status.as_str()) {
        return Ok(None);
    }
    let patch = t::TaskPatch {
        status: Some(to.to_string()),
        blocked_reason: blocked_reason.map(Some),
        waiting_on: waiting_on.map(Some),
        ..Default::default()
    };
    t::update_task_as(conn, &task.id, &patch, Some(&task.status), ctx).map(Some)
}

/// Why `event` blocks the task, in the style of the stack's run-time limit, so a
/// blocked task always says why without a trip to the logs.
fn blocked_reason(
    conn: &Connection,
    session: &HarnessSessionRow,
    event: Event,
    note: Option<&str>,
) -> Result<String> {
    let who = format!("session `{}` ({})", session.id, session.harness);
    let reason = match event {
        Event::RunFailed => {
            let base = format!("stack run by {who} {}", t::LANE_RUN_FAILED);
            let snapshot = registry::last_snapshot(conn, &session.id)?;
            let quoted = snapshot
                .as_deref()
                .and_then(last_screen_message)
                .map(|message| format!("{base}; the agent's last screen line: \"{message}\""));
            // An over-long reason would fail the whole write, the status move included.
            quoted
                .filter(|r| r.chars().count() <= t::MAX_BLOCK_TEXT_CHARS)
                .unwrap_or(base)
        }
        Event::BlockedAtLaunch => {
            format!(
                "{who} {} before its prompt was typed",
                t::LANE_BLOCKED_AT_LAUNCH
            )
        }
        Event::ErrorScreen => {
            let base = format!("{who} {}, so nothing ran", t::LANE_ERROR_SCREEN);
            let quoted = note
                .map(|line| format!("{base}; the agent's error line: \"{line}\""))
                .filter(|r| r.chars().count() <= t::MAX_BLOCK_TEXT_CHARS);
            quoted.unwrap_or(base)
        }
        Event::LoginRefreshFailed => {
            let base = format!(
                "{who} {} to the Keychain, so nothing ran. The owner's sign-in is not known to be invalid: the sandbox most likely blocked the write",
                t::LANE_LOGIN_REFRESH
            );
            note.map(|line| format!("{base}; the agent's error line: \"{line}\""))
                .filter(|r| r.chars().count() <= t::MAX_BLOCK_TEXT_CHARS)
                .unwrap_or(base)
        }
        Event::ReportedBlocked => {
            let base = format!("{who} {}", t::REPORTED_BLOCKED);
            note.map(|n| format!("{base}. {n}"))
                .filter(|r| r.chars().count() <= t::MAX_BLOCK_TEXT_CHARS)
                .unwrap_or(base)
        }
        Event::Stopped => format!("{who} {}", t::STOPPED_UNFINISHED),
        _ => format!("{who} {} on the task", t::LANE_EXITED),
    };
    Ok(reason)
}

/// The last paragraph of a final screen, where a CLI prints the error it died on,
/// joined across the rows the pane wrapped it into. `None` when it is too long to quote.
// ponytail: a paragraph ends at a blank row, so an error printed right under other
// output is too long and left out; split on the pane width if that turns out common.
fn last_screen_message(snapshot: &str) -> Option<String> {
    let lines: Vec<&str> = snapshot.lines().map(str::trim).collect();
    let end = lines.iter().rposition(|line| !line.is_empty())? + 1;
    let start = lines[..end]
        .iter()
        .rposition(|line| line.is_empty())
        .map_or(0, |i| i + 1);
    let message = lines[start..end].join(" ");
    (message.chars().count() <= MAX_QUOTED_SCREEN_CHARS).then_some(message)
}

/// The thread names the session, never its machine or folder: every reader of the thread, the
/// tasks-scoped key included, sees it. `harness_session_status` has the rest for the owner.
fn comment(session: &HarnessSessionRow, event: Event, moved: Option<&Task>) -> Option<String> {
    let role = match Purpose::parse(&session.purpose) {
        Ok(Purpose::Monitor) => ", a monitor",
        Ok(Purpose::Review) => ", a reviewer",
        _ => "",
    };
    let role = match session.origin == registry::ORIGIN_STACK {
        true => format!("{role}, a stack run"),
        false => role.to_string(),
    };
    let who = format!("Session `{}` ({}{role})", session.id, session.harness);
    let body = match event {
        Event::Launched => format!("{who} launched."),
        Event::Linked => format!("{who} was linked to this task."),
        Event::Resumed => format!("{who} resumed."),
        Event::Steered if moved.is_some() => {
            format!("{who} was given a new instruction, so the task is back in progress.")
        }
        Event::Steered => return None,
        Event::Blocked => format!(
            "{who} is waiting at a dialog. HQ does not answer dialogs on its own: read it with `harness_session_pending` and answer with `harness_session_answer`."
        ),
        Event::BlockedAtLaunch if moved.is_none() => return None,
        Event::BlockedAtLaunch => format!(
            "{who} stopped at a startup dialog (such as the folder-trust prompt) before it reached its prompt, so the task's prompt was not typed and nothing is working on it. The session stays registered: read the dialog with `harness_session_pending`, answer it with `harness_session_answer`, then send the instruction."
        ),
        Event::Finished if moved.is_some() => format!(
            "{who} finished a turn, so the task is ready for review. The agent saying it is done is not verification: check the work (`harness_session_logs`) before marking the task complete."
        ),
        Event::Finished => format!("{who} finished a turn."),
        Event::RunEnded if moved.is_some() => format!(
            "{who} finished its run, so the task is ready for review. Its output is the session's last screen (`harness_session_logs`); read it before marking the task complete, the agent finishing is not verification."
        ),
        Event::RunEnded => {
            format!("{who} finished its run; its output is in `harness_session_logs`.")
        }
        Event::RunFailed if moved.is_some() => format!(
            "{who}'s run ended without finishing (the process exited with an error), so the task is blocked. Its last screen is in `harness_session_logs`. A run is never resumed: fix the cause, then assign the task to the specialist again or `hq stack run`."
        ),
        Event::RunFailed => format!(
            "{who}'s run ended without finishing; its last screen is in `harness_session_logs`."
        ),
        Event::Exited if moved.is_some() => format!(
            "{who} exited. No other session is working on this task, so it is blocked until someone resumes the session (`harness_session_resume`) or reviews its last output (`harness_session_logs`)."
        ),
        Event::Exited => format!("{who} exited."),
        Event::ErrorScreen if moved.is_some() => format!(
            "{who} stopped at an authentication or API error screen, so nothing ran and the task is blocked (not ready for review). Fix the login or key, then resume the session (`harness_session_resume`); its screen is in `harness_session_logs`."
        ),
        Event::ErrorScreen => format!(
            "{who} stopped at an authentication or API error screen; its screen is in `harness_session_logs`."
        ),
        Event::LoginRefreshFailed if moved.is_some() => format!(
            "{who} could not save a refreshed login to the Keychain, so nothing ran and the task is blocked (not ready for review). The sign-in itself may be fine: the sandbox most likely blocked the write. Allow Keychain access for that helper or sign in on that machine, then resume the session (`harness_session_resume`); its screen is in `harness_session_logs`."
        ),
        Event::LoginRefreshFailed => format!(
            "{who} could not save a refreshed login to the Keychain; its screen is in `harness_session_logs`."
        ),
        Event::NetworkParked if moved.is_some() => format!(
            "{who} lost its network connection and HQ could not get it going again, so the task is blocked (not ready for review). The work is not finished. When the connection is steady, resume the session (`harness_session_resume`); its screen is in `harness_session_logs`."
        ),
        Event::NetworkParked => format!(
            "{who} lost its network connection and HQ parked it; its screen is in `harness_session_logs`."
        ),
        Event::ReportedBlocked if moved.is_some() => format!(
            "{who} reported it cannot go on, so the task is blocked and waiting on the owner. What it needs is in the blocked reason; the session is still running and picks up when its access or answer arrives."
        ),
        Event::ReportedBlocked => {
            format!(
                "{who} reported it cannot go on. Its reason is in the task; answer it or ask the owner."
            )
        }
        Event::ReportedDone if moved.is_some() => format!(
            "{who} reported it is done, so the task is ready for review. What it says it did and where its output is are below, in its own words; the agent saying it is done is not verification, check the work before marking the task complete."
        ),
        Event::ReportedDone => format!("{who} reported it is done."),
        Event::Stopped if moved.is_some_and(|t| t.status == t::STATUS_BLOCKED) => format!(
            "{who} was stopped. Nothing else is working on this task, so it is blocked until someone resumes the session (`harness_session_resume`) or claims the task."
        ),
        Event::Stopped if moved.is_some() => {
            format!("{who} was stopped during a follow-up, so the task is back up for review.")
        }
        Event::Stopped => format!("{who} was stopped."),
        Event::PromptDismissed => format!(
            "{who} showed a known harmless prompt (the feedback survey) and HQ dismissed it with a fixed key. This is noted once per session; later dismissals are in the session's event log."
        ),
    };
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::Database;
    use hq_db::harness_sessions_registry::{NewSession, Placement};

    fn setup() -> (Database, String) {
        let db = Database::open_memory().unwrap();
        let task_id = db
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('in-1', 'personal', 'Work', 'work', 'FR')",
                    [],
                )?;
                let task = t::create_task(
                    c,
                    "tk-1",
                    "in-1",
                    &t::NewTask {
                        title: "durable missions",
                        created_by: "test",
                        ..Default::default()
                    },
                )?;
                Ok(task.id)
            })
            .unwrap();
        (db, task_id)
    }

    fn session(db: &Database, id: &str, mission: Option<&str>) -> HarnessSessionRow {
        db.with_conn(|c| {
            registry::insert(
                c,
                &NewSession {
                    id,
                    harness: "claude-code",
                    label: "",
                    cwd: "/repo",
                    mission_id: mission,
                    placement: Placement {
                        host: "laptop",
                        agent_name: id,
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: None,
                },
            )?;
            Ok(registry::get(c, id)?.unwrap())
        })
        .unwrap()
    }

    fn apply(db: &Database, s: &HarnessSessionRow, event: Event) -> Option<TaskLink> {
        db.with_conn(|c| record(c, s, event)).unwrap()
    }

    fn status(db: &Database, task: &str) -> String {
        db.with_conn(|c| Ok(t::get_task(c, task)?.unwrap().status))
            .unwrap()
    }

    fn comments(db: &Database, task: &str) -> Vec<String> {
        db.with_conn(|c| t::list_comments(c, task))
            .unwrap()
            .into_iter()
            .map(|c| c.body)
            .collect()
    }

    fn set_task_status(db: &Database, task: &str, to: &str) {
        let patch = t::TaskPatch {
            status: Some(to.to_string()),
            ..Default::default()
        };
        db.with_conn(|c| t::update_task(c, task, &patch, None))
            .unwrap();
    }

    fn leases(db: &Database, task: &str) -> Vec<t::WorkSession> {
        db.with_conn(|c| t::list_work_sessions(c, task, 10))
            .unwrap()
    }

    fn facts(touched: &[&str], tokens: Option<u64>) -> crate::agent_host::AcpFacts {
        crate::agent_host::AcpFacts {
            touched: touched.iter().map(|p| p.to_string()).collect(),
            turn_tokens: tokens,
            ..Default::default()
        }
    }

    #[test]
    fn a_finished_acp_turn_names_its_files_and_tokens_and_says_whose_account_it_is() {
        let note = turn_note(&facts(&["/w/a.rs", "/w/b.rs"], Some(7))).unwrap();
        assert!(note.contains("/w/a.rs, /w/b.rs") && note.contains("Tokens this turn: 7."));
        assert!(note.contains("the agent's own account"));
        assert_eq!(turn_note(&facts(&[], None)), None);
    }

    #[test]
    fn the_note_is_bounded_and_one_line_per_path() {
        let many: Vec<String> = (0..20).map(|n| format!("/w/f{n}.rs")).collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        let note = turn_note(&facts(&refs, None)).unwrap();
        assert!(note.contains("and 8 more") && !note.contains("f19.rs"));
        let long = format!("/w/{}\nrm -rf", "x".repeat(400));
        let note = turn_note(&facts(&[long.as_str()], None)).unwrap();
        assert!(!note.contains('\n') && note.contains("..."));
        assert!(note.chars().count() < 400);
    }

    #[test]
    fn the_note_lands_in_the_comment_the_event_leaves() {
        let (db, task) = setup();
        let s = session(&db, "hs-note", Some(&task));
        apply(&db, &s, Event::Launched);
        let note = turn_note(&facts(&["/w/a.rs"], Some(9)));
        db.with_conn(|c| record_with_note(c, &s, Event::Finished, note.as_deref()))
            .unwrap();
        let last = comments(&db, &task).pop().unwrap();
        assert!(
            last.contains("finished a turn") && last.contains("/w/a.rs"),
            "{last}"
        );
    }

    #[test]
    fn a_launch_opens_a_lease_and_attributes_the_move_to_the_session() {
        let (db, task) = setup();
        let s = session(&db, "hs-1", Some(&task));
        apply(&db, &s, Event::Launched);
        let held = leases(&db, &task);
        assert_eq!(held.len(), 1);
        assert_eq!(
            (held[0].actor.as_str(), held[0].harness.as_str()),
            ("hs-1", "claude-code")
        );
        assert!(held[0].ended_at.is_none());
        let event = db
            .with_conn(|c| t::list_task_events(c, &task))
            .unwrap()
            .remove(0);
        assert_eq!(event.actor.as_deref(), Some("hs-1"));
        assert_eq!(event.work_session_id.as_deref(), Some(held[0].id.as_str()));
    }

    #[test]
    fn a_finished_turn_ends_the_lease_and_a_new_instruction_opens_another() {
        let (db, task) = setup();
        let s = session(&db, "hs-1", Some(&task));
        apply(&db, &s, Event::Launched);
        apply(&db, &s, Event::Finished);
        assert_eq!(
            leases(&db, &task)[0].end_reason.as_deref(),
            Some(t::END_RELEASED)
        );
        apply(&db, &s, Event::Steered);
        let held = leases(&db, &task);
        assert_eq!(held.len(), 2);
        assert!(
            held[0].ended_at.is_none(),
            "the newest lease is the open one"
        );
    }

    #[test]
    fn steering_a_session_that_already_holds_the_task_keeps_its_lease() {
        let (db, task) = setup();
        let s = session(&db, "hs-1", Some(&task));
        apply(&db, &s, Event::Launched);
        apply(&db, &s, Event::Steered);
        assert_eq!(leases(&db, &task).len(), 1);
    }

    #[test]
    fn an_exit_or_stop_ends_the_lease_even_when_a_sibling_still_runs() {
        let (db, task) = setup();
        let a = session(&db, "hs-1", Some(&task));
        let b = session(&db, "hs-2", Some(&task));
        apply(&db, &a, Event::Launched);
        apply(&db, &b, Event::Launched);
        apply(&db, &a, Event::Exited);
        let held = leases(&db, &task);
        let open: Vec<&str> = held
            .iter()
            .filter(|l| l.ended_at.is_none())
            .map(|l| l.actor.as_str())
            .collect();
        assert_eq!(open, ["hs-2"]);
        apply(&db, &b, Event::Stopped);
        assert!(leases(&db, &task).iter().all(|l| l.ended_at.is_some()));
    }

    #[test]
    fn an_error_screen_blocks_the_task_with_the_error_line_and_never_reviews_it() {
        let (db, task) = setup();
        let s = session(&db, "hs-err", Some(&task));
        apply(&db, &s, Event::Launched);
        let link = db
            .with_conn(|c| {
                record_with_note(
                    c,
                    &s,
                    Event::ErrorScreen,
                    Some("API Error: 401 authentication_error"),
                )
            })
            .unwrap()
            .unwrap();
        assert!(link.moved);
        assert_eq!(status(&db, &task), t::STATUS_BLOCKED);
        let reason = db
            .with_conn(|c| Ok(t::get_task(c, &task)?.unwrap().blocked_reason))
            .unwrap()
            .unwrap();
        assert!(reason.contains("authentication_error"), "{reason}");
        assert!(
            comments(&db, &task)
                .pop()
                .unwrap()
                .contains("not ready for review")
        );
    }

    #[test]
    fn a_keychain_refresh_failure_blocks_the_task_without_calling_the_login_invalid() {
        let (db, task) = setup();
        let s = session(&db, "hs-key", Some(&task));
        apply(&db, &s, Event::Launched);
        let link = db
            .with_conn(|c| {
                record_with_note(
                    c,
                    &s,
                    Event::LoginRefreshFailed,
                    Some("Could not refresh your login: can't save to the Keychain"),
                )
            })
            .unwrap()
            .unwrap();
        assert!(link.moved);
        assert_eq!(status(&db, &task), t::STATUS_BLOCKED);
        let reason = db
            .with_conn(|c| Ok(t::get_task(c, &task)?.unwrap().blocked_reason))
            .unwrap()
            .unwrap();
        assert!(reason.contains("Keychain"), "{reason}");
        assert!(!reason.contains("authentication or API error"), "{reason}");
        let comment = comments(&db, &task).pop().unwrap();
        assert!(comment.contains("may be fine"), "{comment}");
    }

    #[test]
    fn stopping_the_only_session_blocks_the_task_instead_of_leaving_it_in_progress() {
        let (db, task) = setup();
        let s = session(&db, "hs-stop", Some(&task));
        apply(&db, &s, Event::Launched);
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);
        // Nothing says the work is done, so never a move to review.
        let link = apply(&db, &s, Event::Stopped).unwrap();
        assert!(link.moved);
        assert_eq!(status(&db, &task), t::STATUS_BLOCKED);
        let reason = db
            .with_conn(|c| Ok(t::get_task(c, &task)?.unwrap().blocked_reason))
            .unwrap()
            .unwrap();
        assert!(reason.contains(t::STOPPED_UNFINISHED), "{reason}");
    }

    #[test]
    fn stopping_a_session_during_a_follow_up_puts_the_task_back_up_for_review() {
        let (db, task) = setup();
        let s = session(&db, "hs-again", Some(&task));
        apply(&db, &s, Event::Launched);
        apply(&db, &s, Event::Finished);
        apply(&db, &s, Event::Steered);
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);
        apply(&db, &s, Event::Stopped);
        assert_eq!(status(&db, &task), t::STATUS_READY_FOR_REVIEW);
    }

    #[test]
    fn a_stop_leaves_the_task_alone_while_someone_else_works_it_or_hq_closed_the_helper() {
        let (db, task) = setup();
        let a = session(&db, "hs-a", Some(&task));
        let b = session(&db, "hs-b", Some(&task));
        apply(&db, &a, Event::Launched);
        apply(&db, &b, Event::Launched);
        apply(&db, &a, Event::Stopped);
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);
        db.with_conn(|c| {
            registry::set_status(c, &b.id, registry::STATUS_STOPPED)?;
            registry::record_event(c, &b.id, "stopped", "hq", Some(registry::STOP_DRIVER_CLOSE))
        })
        .unwrap();
        apply(&db, &b, Event::Stopped);
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);
    }

    #[test]
    fn a_turn_that_ends_after_the_stop_does_not_put_the_task_up_for_review() {
        let (db, task) = setup();
        let s = session(&db, "hs-late", Some(&task));
        apply(&db, &s, Event::Launched);
        db.with_conn(|c| registry::set_status(c, &s.id, registry::STATUS_STOPPED))
            .unwrap();
        // The supervisor still holds the row it read before the stop.
        let link = apply(&db, &s, Event::Finished).unwrap();
        assert!(!link.moved);
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);
    }

    #[test]
    fn a_session_without_a_task_holds_no_lease() {
        let (db, task) = setup();
        let s = session(&db, "hs-1", None);
        assert!(apply(&db, &s, Event::Launched).is_none());
        assert!(leases(&db, &task).is_empty());
    }

    fn session_for(db: &Database, id: &str, mission: &str, purpose: &str) -> HarnessSessionRow {
        db.with_conn(|c| {
            registry::insert(
                c,
                &NewSession {
                    id,
                    harness: "hermes",
                    label: "",
                    cwd: "/repo",
                    mission_id: Some(mission),
                    placement: Placement {
                        host: "laptop",
                        agent_name: id,
                        workspace_id: "w2",
                        pane_id: "w2:p1",
                    },
                    purpose: Some(purpose),
                },
            )?;
            Ok(registry::get(c, id)?.unwrap())
        })
        .unwrap()
    }

    #[test]
    fn a_monitor_or_reviewer_comments_on_the_task_but_never_moves_or_leases_it() {
        for purpose in [registry::PURPOSE_MONITOR, registry::PURPOSE_REVIEW] {
            let (db, task) = setup();
            let watcher = session_for(&db, "hs-watch", &task, purpose);
            let launched = apply(&db, &watcher, Event::Launched).unwrap();
            assert!(
                !launched.moved,
                "{purpose}: launching a watcher is not starting the work"
            );
            assert_eq!(status(&db, &task), t::STATUS_TO_DO);
            assert!(
                leases(&db, &task).is_empty(),
                "{purpose}: a watcher holds no work lease"
            );

            // The coding session does the work and moves the task as before.
            let coder = session(&db, "hs-code", Some(&task));
            apply(&db, &coder, Event::Launched);
            assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);

            let finished = apply(&db, &watcher, Event::Finished).unwrap();
            assert!(
                !finished.moved,
                "{purpose}: a watcher's turn ending is not the work being done"
            );
            assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);
            let exited = apply(&db, &watcher, Event::Exited).unwrap();
            assert!(!exited.moved);
            assert_eq!(
                status(&db, &task),
                t::STATUS_IN_PROGRESS,
                "{purpose}: a watcher leaving does not block the work"
            );

            let notes = comments(&db, &task);
            let role = if purpose == registry::PURPOSE_MONITOR {
                "a monitor"
            } else {
                "a reviewer"
            };
            assert!(
                notes
                    .iter()
                    .any(|c| c.contains(&format!("(hermes, {role}) launched."))),
                "{notes:?}"
            );
            assert!(
                notes
                    .iter()
                    .any(|c| c.contains(&format!("(hermes, {role}) finished a turn."))),
                "{notes:?}"
            );
            assert!(
                !notes.iter().any(|c| c.contains("ready for review")),
                "{notes:?}"
            );
        }
    }

    #[test]
    fn a_research_session_does_its_tasks_work() {
        let (db, task) = setup();
        let researcher = session_for(&db, "hs-research", &task, "research");
        assert!(apply(&db, &researcher, Event::Launched).unwrap().moved);
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);
        assert!(apply(&db, &researcher, Event::Finished).unwrap().moved);
        assert_eq!(status(&db, &task), t::STATUS_READY_FOR_REVIEW);
    }

    #[test]
    fn a_stack_run_ending_asks_for_review_and_releases_the_lease() {
        let (db, task) = setup();
        let run = session_for(&db, "hs-run", &task, "research");
        db.with_conn(|c| registry::set_origin(c, "hs-run", registry::ORIGIN_STACK))
            .unwrap();
        let run = db
            .with_conn(|c| Ok(registry::get(c, "hs-run")?.unwrap()))
            .unwrap_or(run);
        assert!(apply(&db, &run, Event::Launched).unwrap().moved);
        assert!(apply(&db, &run, Event::RunEnded).unwrap().moved);
        assert_eq!(status(&db, &task), t::STATUS_READY_FOR_REVIEW);
        assert!(
            db.with_conn(|c| t::lease_for_session(c, "hs-run"))
                .unwrap()
                .is_none(),
            "the run's lease ended"
        );
        let notes = comments(&db, &task);
        let last = notes.last().unwrap();
        assert!(
            last.contains("a stack run")
                && last.contains("finished its run")
                && last.contains("ready for review"),
            "{notes:?}"
        );
        // A monitor's run ends without moving the task, like its finished turn.
        let (db, task) = setup();
        let watcher = session_for(&db, "hs-watch", &task, "monitor");
        assert!(!apply(&db, &watcher, Event::RunEnded).unwrap().moved);
        assert_eq!(status(&db, &task), t::STATUS_TO_DO);
    }

    fn stack_run(db: &Database, id: &str, task: &str) -> HarnessSessionRow {
        session_for(db, id, task, "research");
        db.with_conn(|c| registry::set_origin(c, id, registry::ORIGIN_STACK))
            .unwrap();
        db.with_conn(|c| Ok(registry::get(c, id)?.unwrap()))
            .unwrap()
    }

    fn blocked_reason_of(db: &Database, task: &str) -> Option<String> {
        db.with_conn(|c| Ok(t::get_task(c, task)?.unwrap().blocked_reason))
            .unwrap()
    }

    #[test]
    fn a_crashed_stack_run_blocks_its_task_with_a_reason() {
        // The gateway refusal as a 120-column pane wraps it, under earlier output.
        let screen = "Starting agent...\n\nA Gateway is running for this state directory (pid 1234, port 5678). Run without --local to use it, or stop\nthe Gateway first.\n\n";
        let (db, task) = setup();
        let run = stack_run(&db, "hs-run", &task);
        apply(&db, &run, Event::Launched);
        db.with_conn(|c| registry::set_last_snapshot(c, "hs-run", screen))
            .unwrap();
        assert!(apply(&db, &run, Event::RunFailed).unwrap().moved);
        assert_eq!(status(&db, &task), t::STATUS_BLOCKED);
        let reason = blocked_reason_of(&db, &task).unwrap();
        assert!(
            reason.contains("hs-run") && reason.contains("ended without finishing"),
            "{reason}"
        );
        assert!(reason.contains("\"A Gateway is running for this state directory (pid 1234, port 5678). Run without --local to use it, or stop the Gateway first.\""), "{reason}");

        // A long last paragraph is left out; the reason still names the run.
        let (db, task) = setup();
        let run = stack_run(&db, "hs-run", &task);
        apply(&db, &run, Event::Launched);
        db.with_conn(|c| {
            registry::set_last_snapshot(c, "hs-run", &"x".repeat(MAX_QUOTED_SCREEN_CHARS + 1))
        })
        .unwrap();
        assert!(apply(&db, &run, Event::RunFailed).unwrap().moved);
        let reason = blocked_reason_of(&db, &task).unwrap();
        assert!(
            reason.ends_with("ended without finishing") && !reason.contains("xxx"),
            "{reason}"
        );

        // No screen at all, and a plain session exiting, still say why.
        let (db, task) = setup();
        let run = stack_run(&db, "hs-run", &task);
        apply(&db, &run, Event::Launched);
        assert!(apply(&db, &run, Event::RunFailed).unwrap().moved);
        assert!(
            blocked_reason_of(&db, &task)
                .unwrap()
                .ends_with("ended without finishing")
        );
        let (db, task) = setup();
        let s = session(&db, "hs-1", Some(&task));
        apply(&db, &s, Event::Launched);
        assert!(apply(&db, &s, Event::Exited).unwrap().moved);
        assert!(blocked_reason_of(&db, &task).unwrap().contains("exited"));
    }

    fn mark_long_horizon(db: &Database, task: &str) {
        db.with_conn(|c| {
            t::update_task(
                c,
                task,
                &t::TaskPatch {
                    long_horizon: Some(true),
                    ..Default::default()
                },
                None,
            )
            .map(|_| ())
        })
        .unwrap();
    }

    #[test]
    fn a_finished_turn_or_an_exit_does_not_move_a_long_horizon_task() {
        let (db, task) = setup();
        mark_long_horizon(&db, &task);
        let s = session(&db, "hs-1", Some(&task));
        apply(&db, &s, Event::Launched);
        assert_eq!(
            status(&db, &task),
            t::STATUS_IN_PROGRESS,
            "starting work still starts the task"
        );
        let finished = apply(&db, &s, Event::Finished).unwrap();
        assert!(!finished.moved);
        assert_eq!(
            status(&db, &task),
            t::STATUS_IN_PROGRESS,
            "one turn ending is not the end of the work"
        );
        let exited = apply(&db, &s, Event::Exited).unwrap();
        assert!(!exited.moved);
        assert_eq!(
            status(&db, &task),
            t::STATUS_IN_PROGRESS,
            "and an exit is not a block"
        );
        let notes = comments(&db, &task);
        assert!(
            notes.iter().any(|c| c.contains("finished a turn.")),
            "still commented: {notes:?}"
        );
        assert!(
            !notes
                .iter()
                .any(|c| c.contains("ready for review") || c.contains("is blocked until")),
            "{notes:?}"
        );
        assert!(
            leases(&db, &task).iter().all(|l| l.ended_at.is_some()),
            "the lease still closes with the session"
        );
    }

    #[test]
    fn an_archived_task_is_not_launched_on_and_its_running_sessions_stop_reporting_to_it() {
        let (db, task) = setup();
        let s = session(&db, "hs-1", Some(&task));
        apply(&db, &s, Event::Launched);
        db.with_conn(|c| t::archive_task(c, &task, false, "t").map(|_| ()))
            .unwrap();
        let err = db
            .with_conn(|c| resolve_task(c, &task))
            .unwrap_err()
            .to_string();
        assert!(err.contains("archived"), "{err}");
        // Events from the still-running session are no longer an error: there is just nothing to record.
        assert!(apply(&db, &s, Event::Finished).is_none());
        assert!(apply(&db, &s, Event::Exited).is_none());
    }

    #[test]
    fn a_task_that_is_not_long_horizon_keeps_the_old_behaviour() {
        let (db, task) = setup();
        let s = session(&db, "hs-1", Some(&task));
        apply(&db, &s, Event::Launched);
        assert!(apply(&db, &s, Event::Finished).unwrap().moved);
        assert_eq!(status(&db, &task), t::STATUS_READY_FOR_REVIEW);
    }

    #[test]
    fn resolve_task_accepts_a_display_id_and_refuses_missing_or_complete_tasks() {
        let (db, task) = setup();
        let resolved = db.with_conn(|c| resolve_task(c, "FR-001")).unwrap();
        assert_eq!(resolved, task);
        assert!(db.with_conn(|c| resolve_task(c, "FR-999")).is_err());
        set_task_status(&db, &task, t::STATUS_COMPLETE);
        let err = db.with_conn(|c| resolve_task(c, &task)).unwrap_err();
        assert!(err.to_string().contains("complete"), "{err}");
    }

    #[test]
    fn a_launch_starts_the_task_and_leaves_a_comment() {
        let (db, task) = setup();
        let s = session(&db, "hs-1", Some(&task));
        let link = apply(&db, &s, Event::Launched).unwrap();
        assert_eq!(link.display_id, "FR-001");
        assert!(link.moved);
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);
        assert!(comments(&db, &task)[0].contains("hs-1"));
    }

    #[test]
    fn a_finished_turn_asks_for_review_and_never_completes_the_task() {
        let (db, task) = setup();
        let s = session(&db, "hs-1", Some(&task));
        apply(&db, &s, Event::Launched);
        let link = apply(&db, &s, Event::Finished).unwrap();
        assert_eq!(link.status, t::STATUS_READY_FOR_REVIEW);
        let last = comments(&db, &task).pop().unwrap();
        assert!(last.contains("not verification"), "{last}");
    }

    #[test]
    fn a_new_instruction_after_a_finished_turn_puts_the_task_back_in_progress() {
        let (db, task) = setup();
        let s = session(&db, "hs-1", Some(&task));
        apply(&db, &s, Event::Launched);
        apply(&db, &s, Event::Finished);
        let link = apply(&db, &s, Event::Steered).unwrap();
        assert_eq!(link.status, t::STATUS_IN_PROGRESS);

        let before = comments(&db, &task).len();
        let again = apply(&db, &s, Event::Steered).unwrap();
        assert!(!again.moved);
        assert_eq!(
            comments(&db, &task).len(),
            before,
            "a steer that moves nothing is not logged"
        );
    }

    #[test]
    fn a_helper_that_reports_it_is_blocked_blocks_its_task_and_waits_on_the_owner() {
        let (db, task) = setup();
        let s = session(&db, "hs-rb", Some(&task));
        apply(&db, &s, Event::Launched);
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);

        let note = "It needs access to files. The helper's own words: \"cannot read ~/work/app\"";
        let link = db
            .with_conn(|c| record_with_note(c, &s, Event::ReportedBlocked, Some(note)))
            .unwrap()
            .unwrap();

        assert!(link.moved);
        assert_eq!(status(&db, &task), t::STATUS_BLOCKED);
        let reason = blocked_reason_of(&db, &task).unwrap();
        assert!(
            reason.contains("hs-rb") && reason.contains("cannot read ~/work/app"),
            "{reason}"
        );
        let waiting = db
            .with_conn(|c| Ok(t::get_task(c, &task)?.unwrap().waiting_on))
            .unwrap();
        assert_eq!(waiting.as_deref(), Some(WAITING_ON_OWNER));
        let last = comments(&db, &task).pop().unwrap();
        assert!(
            last.contains("blocked") && last.contains("cannot read"),
            "{last}"
        );
        assert!(
            leases(&db, &task).iter().all(|l| l.ended_at.is_some()),
            "the lease ends with the report"
        );

        // Access arrives and the session is resumed: the task is back in progress.
        apply(&db, &s, Event::Resumed);
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);
    }

    #[test]
    fn a_report_of_being_blocked_moves_a_long_horizon_task_but_a_finished_turn_does_not() {
        let (db, task) = setup();
        mark_long_horizon(&db, &task);
        let s = session(&db, "hs-lh", Some(&task));
        apply(&db, &s, Event::Launched);
        assert!(!apply(&db, &s, Event::Finished).unwrap().moved);
        assert!(apply(&db, &s, Event::ReportedBlocked).unwrap().moved);
        assert_eq!(status(&db, &task), t::STATUS_BLOCKED);
    }

    #[test]
    fn a_report_of_being_blocked_does_not_move_a_task_that_is_not_in_progress() {
        let (db, task) = setup();
        let s = session(&db, "hs-rv", Some(&task));
        apply(&db, &s, Event::Launched);
        apply(&db, &s, Event::Finished);
        assert_eq!(status(&db, &task), t::STATUS_READY_FOR_REVIEW);
        assert!(!apply(&db, &s, Event::ReportedBlocked).unwrap().moved);
        assert_eq!(status(&db, &task), t::STATUS_READY_FOR_REVIEW);
    }

    #[test]
    fn a_blocked_session_escalates_by_comment_without_moving_the_task() {
        let (db, task) = setup();
        let s = session(&db, "hs-1", Some(&task));
        apply(&db, &s, Event::Launched);
        let link = apply(&db, &s, Event::Blocked).unwrap();
        assert!(!link.moved);
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);
        let last = comments(&db, &task).pop().unwrap();
        assert!(
            last.contains("dialog") && last.contains("harness_session_pending"),
            "{last}"
        );
    }

    #[test]
    fn an_exit_blocks_the_task_only_when_no_other_session_is_on_it() {
        let (db, task) = setup();
        let a = session(&db, "hs-a", Some(&task));
        let b = session(&db, "hs-b", Some(&task));
        apply(&db, &a, Event::Launched);

        db.with_conn(|c| registry::set_status(c, "hs-a", registry::STATUS_EXITED))
            .unwrap();
        let link = apply(&db, &a, Event::Exited).unwrap();
        assert!(
            !link.moved,
            "hs-b is still running, possibly on an unreachable host"
        );
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);

        db.with_conn(|c| registry::set_status(c, "hs-b", registry::STATUS_EXITED))
            .unwrap();
        let link = apply(&db, &b, Event::Exited).unwrap();
        assert!(link.moved);
        assert_eq!(status(&db, &task), t::STATUS_BLOCKED);
        let last = comments(&db, &task).pop().unwrap();
        assert!(
            last.contains("harness_session_resume") && last.contains("harness_session_logs"),
            "{last}"
        );
    }

    #[test]
    fn a_launch_stopped_at_a_dialog_blocks_the_task_unless_another_session_is_on_it() {
        let (db, task) = setup();
        let a = session(&db, "hs-a", Some(&task));
        apply(&db, &a, Event::Launched);
        let link = apply(&db, &a, Event::BlockedAtLaunch).unwrap();
        assert!(link.moved);
        assert_eq!(status(&db, &task), t::STATUS_BLOCKED);
        let blocked = db
            .with_conn(|c| Ok(t::get_task(c, &task)?.unwrap()))
            .unwrap();
        assert_eq!(
            blocked.waiting_on, None,
            "a lane that never started asks nobody"
        );
        let last = comments(&db, &task).pop().unwrap();
        assert!(
            last.contains("startup dialog") && last.contains("nothing is working"),
            "{last}"
        );
    }

    #[test]
    fn a_dialog_at_launch_leaves_the_task_and_its_comments_alone_when_it_did_not_move() {
        let (db, task) = setup();
        let a = session(&db, "hs-a", Some(&task));
        let b = session(&db, "hs-b", Some(&task));
        apply(&db, &a, Event::Launched);
        let before = comments(&db, &task).len();
        let link = apply(&db, &b, Event::BlockedAtLaunch).unwrap();
        assert!(!link.moved, "hs-a is still running on the task");
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);
        assert_eq!(
            comments(&db, &task).len(),
            before,
            "no comment claims nothing is working"
        );

        let (db, task) = setup();
        let lone = session(&db, "hs-c", Some(&task));
        let link = apply(&db, &lone, Event::BlockedAtLaunch).unwrap();
        assert!(
            !link.moved,
            "a to_do task is not blocked by a dialog it never started from"
        );
        assert!(comments(&db, &task).is_empty());
    }

    #[test]
    fn an_exit_after_review_was_requested_leaves_the_review_in_place() {
        let (db, task) = setup();
        let s = session(&db, "hs-1", Some(&task));
        apply(&db, &s, Event::Launched);
        apply(&db, &s, Event::Finished);
        apply(&db, &s, Event::Exited);
        assert_eq!(status(&db, &task), t::STATUS_READY_FOR_REVIEW);
    }

    #[test]
    fn a_complete_task_is_never_moved() {
        let (db, task) = setup();
        let s = session(&db, "hs-1", Some(&task));
        set_task_status(&db, &task, t::STATUS_COMPLETE);
        for event in [
            Event::Resumed,
            Event::Steered,
            Event::Finished,
            Event::Exited,
        ] {
            assert!(!apply(&db, &s, event).unwrap().moved);
        }
        assert_eq!(status(&db, &task), t::STATUS_COMPLETE);
    }

    #[test]
    fn linking_a_running_session_starts_the_task_but_an_ended_one_does_not() {
        let (db, task) = setup();
        session(&db, "hs-live", None);
        let linked = db.with_conn(|c| link(c, "hs-live", "FR-001")).unwrap();
        assert!(linked.moved);
        assert_eq!(status(&db, &task), t::STATUS_IN_PROGRESS);
        assert!(comments(&db, &task)[0].contains("linked"));
        let row = db
            .with_conn(|c| registry::get(c, "hs-live"))
            .unwrap()
            .unwrap();
        assert_eq!(row.mission_id.as_deref(), Some(task.as_str()));

        set_task_status(&db, &task, t::STATUS_BLOCKED);
        session(&db, "hs-old", None);
        db.with_conn(|c| registry::set_status(c, "hs-old", registry::STATUS_EXITED))
            .unwrap();
        let linked = db.with_conn(|c| link(c, "hs-old", &task)).unwrap();
        assert!(!linked.moved);
        assert_eq!(status(&db, &task), t::STATUS_BLOCKED);

        assert!(db.with_conn(|c| link(c, "hs-missing", &task)).is_err());
        assert!(db.with_conn(|c| link(c, "hs-live", "FR-999")).is_err());
    }

    #[test]
    fn a_session_without_a_task_or_with_a_stale_mission_id_records_nothing() {
        let (db, task) = setup();
        let none = session(&db, "hs-none", None);
        let stale = session(&db, "hs-stale", Some("m-retired-engine"));
        assert_eq!(apply(&db, &none, Event::Launched), None);
        assert_eq!(apply(&db, &stale, Event::Exited), None);
        assert!(comments(&db, &task).is_empty());
    }
}
