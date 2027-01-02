use super::*;

pub use crate::spawned_marker::{
    SPAWNED_REFUSAL, SPAWNED_SESSION_ARG, spawned_may_target, spawned_session,
};

/// Set by governance on calls from a turn that has read untrusted content. It no longer decides
/// Drive (HQ drives every helper it starts); it stops such a turn from rewriting a session's goal.
pub const UNTRUSTED_TURN_ARG: &str = "untrusted_turn";

/// The web chat a tool call came from, which watches what the call starts or links.
#[derive(Debug, Clone)]
pub struct WatchingChat {
    pub thread: String,
    /// The session driver started this turn, so its sends are budgeted and it
    /// may steer only the session its chat drives.
    pub driver_turn: bool,
    /// The chat thread belongs to an `hq_ask`, so what it spawns is capped.
    pub from_ask: bool,
}

/// The environment variable HQ sets in every pane it launches, naming the session.
pub const SESSION_ENV: &str = "HQ_SESSION_ID";

/// Argument the gateway sets, and only the gateway, to the session a call came
/// from once that session proved itself with its token. Tools that act on behalf
/// of an agent (messaging, claiming) read the caller from here, never from a
/// field the caller supplies.
pub const CALLER_SESSION_ARG: &str = "_hq_caller_session";

/// The session the gateway attested for this call, if any.
pub fn caller_session(args: &Value) -> Option<&str> {
    args.get(CALLER_SESSION_ARG)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// Argument a caller sets to say it runs inside HQ session `id` (the `HQ_SESSION_ID`
/// its pane was launched with). Nothing attests it, so the spawn becomes a delegation
/// from that session only after the caller's own origin cap and folder fence pass for
/// that session's folder, and then the team's limits apply on top.
pub const FROM_SESSION_ARG: &str = "from_session";

/// The session a spawn comes from: the one the gateway marked, else the one the
/// caller named itself as.
pub fn delegating_session(args: &Value) -> Option<String> {
    spawned_session(args)
        .or_else(|| {
            args.get(FROM_SESSION_ARG)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(str::to_string)
}

pub fn refuse_if_spawned(args: &Value) -> Result<()> {
    match spawned_session(args) {
        Some(_) => bail!(SPAWNED_REFUSAL),
        None => Ok(()),
    }
}

pub(super) fn agent_host_config() -> hq_core::config::AgentHostConfig {
    hq_core::config::HqConfig::load_cached()
        .map(|c| c.agent_host)
        .unwrap_or_default()
}

/// Taking over an existing session is for the owner's typed turns: not a driver turn, not an ask reply.
pub fn refuse_attach(chat: Option<&WatchingChat>) -> Result<()> {
    match chat {
        Some(c) if c.driver_turn || c.from_ask => {
            bail!("this turn cannot attach or link sessions; tell the user what you need")
        }
        _ => Ok(()),
    }
}

/// Where a session started from: an MCP client with no chat, an `hq_ask` chat, or the owner's chat.
/// How a call starts a session: a claude.ai connector, or as `start_origin` reads the chat.
pub fn call_origin(chat: Option<&WatchingChat>, args: &Value) -> &'static str {
    if super::connector_label(args).is_some() {
        return registry::ORIGIN_CONNECTOR;
    }
    start_origin(chat)
}

/// A claude.ai connection drives only sessions a connection started; the owner's own sessions
/// stay theirs.
pub fn connector_may_drive(db: &Arc<Database>, args: &Value, session_id: &str) -> Result<()> {
    if super::connector_label(args).is_none() {
        return Ok(());
    }
    // A session in the team of one the connection started counts as its own, so
    // the owner can follow every worker a lead it started brought in.
    let root = db.with_conn(|c| {
        let root = registry::tree_root(c, session_id)?;
        registry::get(c, &root)
    })?;
    if root.is_some_and(|r| r.origin == registry::ORIGIN_CONNECTOR) {
        return Ok(());
    }
    bail!(
        "a claude.ai connection may drive only sessions it started and their teams; {session_id} is not one of them"
    )
}

pub fn start_origin(chat: Option<&WatchingChat>) -> &'static str {
    match chat {
        None => registry::ORIGIN_MCP,
        Some(c) if c.from_ask => registry::ORIGIN_ASK,
        Some(_) => registry::ORIGIN_USER,
    }
}

/// Refuse a start that would pass the cap on sessions of its origin. The owner's own chats are not capped.
pub fn check_origin_cap(db: &Arc<Database>, origin: &str) -> Result<()> {
    db.with_conn(|c| room_for_origin(c, origin))
}

/// Whether one more session of `origin` fits: those running, and those being started that have
/// no row yet.
pub(super) fn room_for_origin(c: &rusqlite::Connection, origin: &str) -> Result<()> {
    let cfg = agent_host_config();
    let running = |origins: &[&str]| -> Result<i64> {
        let mut n = super::start_claim::starting(c, origins)?;
        for origin in origins {
            n += registry::count_running_with_origin(c, origin)?;
        }
        Ok(n)
    };
    if origin == registry::ORIGIN_CONNECTOR {
        let cap = cfg.mcp_started_session_cap();
        if running(&[registry::ORIGIN_MCP, registry::ORIGIN_CONNECTOR])? >= cap {
            bail!(
                "{cap} sessions started over MCP are already running (agent_host.max_mcp_started_sessions); stop one or ask the owner"
            );
        }
        return Ok(());
    }
    let (cap, setting) = match origin {
        registry::ORIGIN_ASK => (
            cfg.ask_spawned_session_cap(),
            "agent_host.max_ask_spawned_sessions",
        ),
        registry::ORIGIN_MCP => (
            cfg.mcp_started_session_cap(),
            "agent_host.max_mcp_started_sessions",
        ),
        _ => return Ok(()),
    };
    if running(&[origin])? >= cap {
        bail!(
            "{cap} sessions started this way are already running ({setting}); stop one or ask the owner"
        );
    }
    Ok(())
}

/// Remember how a session started, from the `session_id` of a launch report.
pub fn tag_origin(db: &Arc<Database>, report: &Value, origin: &str) {
    if let Some(id) = report.get("session_id").and_then(Value::as_str)
        && let Err(e) = db.with_conn(|c| registry::set_origin(c, id, origin))
    {
        tracing::warn!(session = id, error = %e, "could not record how a session started");
    }
}

/// A turn that has read outside text (governance set [`UNTRUSTED_TURN_ARG`]) may type into or
/// answer only a session its own web chat watches: one it started there, or one the owner
/// brought into it. Never a session another chat, a relay or an MCP client runs.
pub fn untrusted_may_target(
    db: &Arc<Database>,
    args: &Value,
    chat: Option<&WatchingChat>,
    target: &str,
) -> Result<()> {
    if args.get(UNTRUSTED_TURN_ARG).and_then(Value::as_bool) != Some(true) {
        return Ok(());
    }
    let owned = match chat {
        Some(chat) => db
            .with_conn(|c| registry::get(c, target))?
            .is_some_and(|r| r.owner_thread.as_deref() == Some(chat.thread.as_str())),
        None => false,
    };
    if owned {
        return Ok(());
    }
    bail!(
        "this turn has read content from outside, so it may type into only a session its own \
         chat started or watches; {target} is not one of them. Tell the owner what you wanted \
         to send so they can do it."
    )
}

/// What a driver turn is about to type: text prompts and key presses are budgeted separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendKind {
    Text,
    Keys,
}

/// Claim one of the driver's instructions before sending, in a single conditional write so
/// parallel tool calls cannot overshoot. `Ok(false)` means nothing was claimed because this is
/// not a driver turn. A driver turn may steer only the session its chat drives, within its allowance.
pub fn reserve_send(
    db: &Arc<Database>,
    session_id: &str,
    chat: Option<&WatchingChat>,
    kind: SendKind,
) -> Result<bool> {
    let Some(chat) = chat.filter(|c| c.driver_turn) else {
        return Ok(false);
    };
    let cfg = agent_host_config();
    let (limit, noun) = match kind {
        SendKind::Text => (cfg.nudge_budget(), "instructions"),
        SendKind::Keys => (cfg.key_allowance(), "key presses"),
    };
    let keys = kind == SendKind::Keys;
    if db.with_conn(|c| registry::reserve_nudge(c, session_id, &chat.thread, keys, limit))? {
        return Ok(true);
    }
    let row = get_row_to_act(db, session_id)?;
    if row.owner_thread.as_deref() != Some(chat.thread.as_str()) || !row.drive {
        bail!(
            "Drive is off for session {session_id}, so HQ sends it nothing. Tell the user what you found instead."
        );
    }
    bail!(
        "the driver has used its {limit} {noun} for session {session_id}. Do not send more; tell the user what the session last did."
    );
}

/// Close out a send: a failed one gives its reservation back, a successful one is recorded.
pub(crate) fn settle_send(
    db: &Arc<Database>,
    session_id: &str,
    chat: Option<&WatchingChat>,
    kind: SendKind,
    reserved: bool,
    sent: bool,
) {
    let keys = kind == SendKind::Keys;
    let done = db.with_conn(|c| match (sent, reserved) {
        (false, true) => registry::refund_nudge(c, session_id, keys),
        (false, false) => Ok(()),
        (true, _) => registry::note_send(c, session_id, chat.is_some_and(|c| c.driver_turn), keys),
    });
    if let Err(e) = done {
        tracing::warn!(session = session_id, error = %e, "could not settle a send for the driver budget");
    }
}

/// Run a send under the driver's allowance.
pub(crate) fn metered<T>(
    db: &Arc<Database>,
    session_id: &str,
    chat: Option<&WatchingChat>,
    kind: SendKind,
    send: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let reserved = reserve_send(db, session_id, chat, kind)?;
    let result = send();
    settle_send(db, session_id, chat, kind, reserved, result.is_ok());
    result
}

impl WatchingChat {
    /// The watch one call makes. HQ drives every session it starts: nothing in the call, the
    /// config or the turn's reading can turn that off. The one exception is a thread an outside
    /// `hq_ask` caller opened, where the helper is not the owner's and must not fill the
    /// driven-session cap.
    pub fn new_watch(&self) -> NewWatch<'_> {
        NewWatch {
            thread: &self.thread,
            drive: !self.from_ask,
        }
    }
}

/// Said under a look at a working helper that this chat drives. Each further look in the same
/// reply sends the whole chat to the model again, and the answer arrives without one.
pub const WILL_WAKE: &str = "HQ wakes this chat when this helper finishes a turn or gets stuck. \
    Do not check on it again in this reply: say what is running and end your reply.";

/// Whether `chat` drives `session_id`, so its next event wakes the chat without being asked for.
pub fn wakes_chat(db: &Database, chat: Option<&WatchingChat>, session_id: &str) -> bool {
    let Some(chat) = chat else {
        return false;
    };
    db.with_conn(|c| registry::get(c, session_id))
        .ok()
        .flatten()
        .is_some_and(|row| {
            row.drive
                && row.status == registry::STATUS_RUNNING
                && row.owner_thread.as_deref() == Some(chat.thread.as_str())
        })
}

#[derive(Debug, Clone, Copy)]
pub struct NewWatch<'a> {
    pub thread: &'a str,
    pub drive: bool,
}

/// Have the chat watch a session. See `registry::watch_from_chat` for when
/// `drive` applies. Returns whether the session exists.
pub fn start_watch(c: &rusqlite::Connection, session_id: &str, w: NewWatch<'_>) -> Result<bool> {
    start_watch_capped(c, session_id, w, agent_host_config().driven_session_cap())
}

/// `start_watch` with the limit on running driven sessions passed in. A watch that would pass it
/// waits for a slot, and HQ gives it one as soon as another frees up (`session_driver::slots`).
pub fn start_watch_capped(
    c: &rusqlite::Connection,
    session_id: &str,
    w: NewWatch<'_>,
    cap: i64,
) -> Result<bool> {
    let was_driven = registry::get(c, session_id)?.is_some_and(|r| r.drive);
    let found = registry::watch_from_chat(c, session_id, w.thread, w.drive)?;
    if found {
        // Started while a topic was in front of the owner: its updates report into that topic.
        if let Err(e) = hq_db::topics::work::bind_session(c, session_id, w.thread) {
            tracing::debug!("topic for a watched session was not noted: {e:#}");
        }
        // A session with no usable goal gets one written for it, so it is driven all the same.
        registry::enforce_gate(c, session_id)?;
        // A session the user already turned on keeps running; the cap limits new default-on starts.
        if !was_driven && registry::count_driven_running(c)? > cap {
            registry::stop_drive(
                c,
                session_id,
                registry::ACTOR_GUARD,
                &format!(
                    "{}{cap} running sessions (agent_host.max_driven_sessions), so this one starts observation-only.",
                    registry::CAP_HOLD_PREFIX
                ),
            )?;
        }
        announce_automatic_drive(c, session_id, &w, was_driven)?;
    }
    Ok(found)
}

/// A worker a driven lead brought in joins its root's chat and takes the root's Drive switch, so
/// HQ answers the worker's dialogs, blocks and stalls while its lead answers its finished turns.
/// Only the chat and the switch are inherited: never a launch option, a sandbox approval or a
/// grant. Nothing is posted in the chat (the audit event says it), so a team of five is not five
/// notices. A root nobody watches leaves the worker as it is.
pub fn inherit_team_watch(c: &rusqlite::Connection, worker: &str) -> Result<()> {
    let Some(row) = registry::get(c, worker)? else {
        return Ok(());
    };
    let root = registry::tree_root(c, worker)?;
    if root == worker {
        return Ok(());
    }
    let Some(thread) = registry::get(c, &root)?.and_then(|r| r.owner_thread.map(|t| (t, r.drive)))
    else {
        return Ok(());
    };
    let (thread, root_driven) = thread;
    if row.owner_thread.is_some() {
        return Ok(());
    }
    let drive = root_driven;
    registry::watch_from_chat(c, worker, &thread, drive)?;
    if drive {
        registry::enforce_gate(c, worker)?;
        if registry::get(c, worker)?.is_some_and(|r| r.drive) {
            registry::record_event(
                c,
                worker,
                registry::EVENT_DRIVE_ON,
                registry::ACTOR_HQ,
                Some("inherited from the team's root"),
            )?;
        }
    }
    Ok(())
}

/// Fixed text, so nothing a session or a page said can reach the owner's chat through it.
pub const AUTO_DRIVE_NOTICE: &str = "HQ started driving a session for this chat. It follows the goal and asks you before anything outside the task, destructive, credentials, production deploys or spending.";

/// A default-on watch that left a session driven is an automatic Drive-on: the audit trail
/// and the chat both say so, so the owner can see it and switch it off.
fn announce_automatic_drive(
    c: &rusqlite::Connection,
    session_id: &str,
    w: &NewWatch<'_>,
    was_driven: bool,
) -> Result<()> {
    let driven_now = registry::get(c, session_id)?.is_some_and(|r| r.drive);
    if !w.drive || was_driven || !driven_now {
        return Ok(());
    }
    registry::record_event(
        c,
        session_id,
        registry::EVENT_DRIVE_ON,
        registry::ACTOR_HQ,
        Some("HQ drives every helper it starts"),
    )?;
    announce_drive_on(c, session_id, w.thread)
}

/// The chat notice for a Drive-on HQ chose; the audit event is written by the caller.
///
/// It is a notice (`hq_db::chat::NOTICE_KEY`), so it is shown to the owner and kept out of the
/// model's history, and it is posted once per session: a session switched off and on again does not
/// repeat the same words. `hq_db::work_stamp` stamps it with the session's task and initiative.
pub(super) fn announce_drive_on(
    c: &rusqlite::Connection,
    session_id: &str,
    thread: &str,
) -> Result<()> {
    // Best effort: a missing thread must not undo a session that is already running.
    let posted =
        hq_db::chat::notice_exists(c, thread, hq_db::work_stamp::DRIVE_ON_KIND, session_id)
            .and_then(|seen| {
                if seen {
                    return Ok(());
                }
                let notice =
                    json!({ "kind": hq_db::work_stamp::DRIVE_ON_KIND, "subject": session_id });
                hq_db::chat::add_notice(c, thread, AUTO_DRIVE_NOTICE, &notice).map(|_| ())
            });
    if let Err(e) = posted {
        tracing::warn!("drive notice for {session_id} was not posted: {e:#}");
    }
    Ok(())
}

/// The goal and definition of done a session is launched or linked with.
#[derive(Debug, Clone, Copy, Default)]
pub struct GoalText<'a> {
    pub goal: Option<&'a str>,
    pub done_criteria: Option<&'a str>,
}

/// The definition of done a task-linked session gets when nobody wrote one: observable
/// without judging the work's quality, so the gate passes and HQ can steer. The driver still
/// never completes a task; the owner (or HQ's own task checks) does.
pub const DEFAULT_DONE: &str = "The work the task describes is finished, any checks that apply to it pass (a repository's tests, for code), and the helper's last message says what changed and what it did not verify.";

/// The longest launch prompt text kept as the goal of a session that has no task.
const PROMPT_GOAL_CHARS: usize = 400;

/// What a task-linked session counts as done: the task's `Acceptance criteria:` block when it
/// has one, otherwise `DEFAULT_DONE`.
pub(super) fn task_done(c: &rusqlite::Connection, task_id: &str) -> Option<String> {
    let task = hq_db::tasks::get_task(c, task_id).ok().flatten()?;
    Some(super::handoff::acceptance_of(&task.description).unwrap_or_else(|| DEFAULT_DONE.into()))
}

/// The owner's or the model's own first message as the goal of a session with no task and no
/// stated goal, cut to a sentence or two. The gate still rejects one that says too little.
pub(super) fn prompt_goal(prompt: Option<&str>) -> Option<String> {
    let flat = prompt?.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.is_empty() {
        return None;
    }
    Some(flat.chars().take(PROMPT_GOAL_CHARS).collect())
}

/// The goal and definition of done a new session gets: what was typed, else the task's (title and
/// description, acceptance criteria or `DEFAULT_DONE`), else for a session with no task the
/// first message as the goal. A session with a task and no stated goal never takes its prompt.
pub(super) fn goal_for(
    c: &rusqlite::Connection,
    task_id: Option<&str>,
    prompt: Option<&str>,
    given: GoalText<'_>,
) -> (Option<String>, Option<String>) {
    let own = |t: Option<&str>| {
        t.map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    let goal = own(given.goal).or_else(|| match task_id {
        Some(id) => task_goal(c, id),
        None => prompt_goal(prompt),
    });
    let done = own(given.done_criteria).or_else(|| task_id.and_then(|id| task_done(c, id)));
    (goal, done)
}

/// A task's title and description as a session goal, so a tracked session has
/// one without being told; the definition of done still has to be stated.
pub(super) fn task_goal(c: &rusqlite::Connection, task_id: &str) -> Option<String> {
    let task = hq_db::tasks::get_task(c, task_id).ok().flatten()?;
    let description = task.description.trim();
    Some(if description.is_empty() {
        task.title
    } else {
        format!("{}: {description}", task.title)
    })
}
