//! Keeps the driven-session slots in use: gives back the slot of a session that sat idle, and
//! lets the oldest session the cap held back take a free one. Runs at the start of every
//! drive pass, so a session that finished, exited or was released is replaced within one pass.

use super::*;

/// Both halves with the numbers passed in, so a test needs no config file.
pub(super) fn rebalance_with(state: &WsState, cap: i64, idle: Option<Duration>) {
    if let Some(idle) = idle {
        release_idle(state, idle);
    }
    promote_waiting(state, cap);
}

pub(super) fn rebalance(state: &WsState, cfg: &hq_core::config::AgentHostConfig) {
    rebalance_with(state, cfg.driven_session_cap(), cfg.driver_idle_release());
}

fn release_idle(state: &WsState, idle: Duration) {
    let minutes = (idle.as_secs() / 60).max(1);
    let released = match state.db.with_conn(|c| registry::release_idle(c, minutes)) {
        Ok(ids) => ids,
        Err(e) => {
            tracing::warn!(error = %e, "session-driver: could not release idle slots");
            return;
        }
    };
    for id in released {
        notify(
            state,
            &id,
            "released",
            &format!(
                "**Drive released for session {id}.** It sat idle for {minutes} minutes, so its slot is free for another session. The session keeps running, and HQ drives it again as soon as it has something to do."
            ),
        );
    }
}

fn promote_waiting(state: &WsState, cap: i64) {
    let candidates = match state.db.with_conn(registry::promotable) {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(error = %e, "session-driver: could not list sessions waiting for a slot");
            return;
        }
    };
    for row in candidates {
        let free = state
            .db
            .with_conn(registry::count_driven_running)
            .is_ok_and(|n| n < cap);
        if !free {
            return;
        }
        let open = row
            .owner_thread
            .as_deref()
            .is_some_and(|t| chat_is_open(state, t));
        if !open {
            continue;
        }
        if matches!(
            state.db.with_conn(|c| registry::promote(c, &row.id, cap)),
            Ok(true)
        ) {
            let text = format!(
                "**Drive switched on for session {}.** A slot freed up and this session had been waiting for one.",
                session_name(&row)
            );
            notify(state, &row.id, "promoted", &text);
        }
    }
}

/// One fixed-text notice in the session's chat. It never wakes the driver.
pub(super) fn notify(state: &WsState, session_id: &str, slot: &str, text: &str) {
    let Some(thread) = state
        .db
        .with_conn(|c| registry::get(c, session_id))
        .ok()
        .flatten()
        .and_then(|r| r.owner_thread)
    else {
        return;
    };
    crate::ws::post_assistant_message(
        state,
        &thread,
        text,
        &json!({"driver": {"session_id": session_id, "mode": MODE_UPDATE, "slot": slot}}),
    );
    broadcast_sync(state, &thread);
}

use super::pipeline::{self, Ctx, PIPELINE_ASSIGNEE};

/// The ready tasks of an initiative the queue would hand out next: nothing it waits on is open,
/// nobody holds it, and a `blocked` task is never among them.
pub(super) fn ready_tasks(db: &hq_db::Database, initiative: &str, limit: usize) -> Vec<Task> {
    let query = t::NextTaskQuery {
        assignee: PIPELINE_ASSIGNEE,
        include_unassigned: true,
        initiative_id: Some(initiative),
        tag: None,
        no_code_work: false,
        resume_after_secs: None,
    };
    db.with_conn(|c| t::next_tasks(c, &query, limit))
        .unwrap_or_default()
}

/// A pipeline slot freed: start ready tasks of the same initiative, under the same job card,
/// until the driven sessions reach the cap. Returns the digest lines. A task that cannot start
/// is named and skipped. When no agent can take the work right now (all spent, resting or full),
/// the initiative is remembered as waiting for a lane and `retry_waiting` tries again later, so
/// the queue does not stall until some other slot happens to free.
pub(super) async fn refill_from_queue(
    ctx: &Ctx<'_>,
    card: &hq_db::job_cards::CardRow,
    initiative: &str,
) -> Vec<String> {
    let out = refill(ctx, card, initiative, false).await;
    if out.waiting {
        // A wait for power has no known time: the next looks find it.
        let opening = match out.power {
            Some(_) => None,
            None => next_opening(ctx, card),
        };
        let first = hq_db::refill_waits::note_by(
            ctx.db,
            &card.id,
            initiative,
            ctx.thread,
            ctx.now,
            opening.as_ref().map(|(at, _)| *at),
        )
        .unwrap_or(false);
        if first {
            let mut lines = out.lines;
            let line = match &out.power {
                Some(why) => power_line(why),
                None => wait_line(ctx.now, opening.as_ref()),
            };
            note_charter_wait(ctx, opening.as_ref(), &line);
            lines.push(line);
            return lines;
        }
    }
    out.lines
}

/// When a lane is known to open again for this card's work, from the stored allowance readings and
/// the rests (`choose::next_opening`), and which agent it is.
fn next_opening(ctx: &Ctx<'_>, card: &hq_db::job_cards::CardRow) -> Option<(i64, String)> {
    let cfg = hq_core::config::HqConfig::load_cached().ok()?;
    hq_tools::harness_session::choose::next_opening(
        ctx.db,
        &cfg,
        &card.host,
        hq_tools::harness_session::Purpose::Code,
    )
}

/// The one line the owner gets when work starts waiting for a lane (`never-stuck ladder`: queue
/// with a timed wake, say so once, ask nothing).
fn wait_line(now: i64, opening: Option<&(i64, String)>) -> String {
    let base = "No agent can take the next task right now. HQ keeps it queued and tries again by itself as soon as a lane is free (a quota window resets, a rest ends, the computer eases, or you add an agent).";
    match opening {
        Some((at, lane)) => {
            let mins = ((at - now).max(60) + 59) / 60;
            let when = if mins >= 120 {
                format!("about {} hours", (mins + 30) / 60)
            } else {
                format!("about {mins} minutes")
            };
            format!("{base} The earliest opening is {lane}, in {when}.")
        }
        None => base.to_string(),
    }
}

/// The one line the owner gets when work starts waiting for power.
fn power_line(why: &str) -> String {
    format!(
        "The next task waits for power ({why}). HQ keeps it queued and starts it by itself once the charger is back. Ask for it now and it starts anyway."
    )
}

/// A charter in force for this chat keeps the wake time and the line, so its brief can say what
/// the work waited for.
fn note_charter_wait(ctx: &Ctx<'_>, opening: Option<&(i64, String)>, line: &str) {
    let scope = format!("web:{}", ctx.thread);
    let Ok(Some(row)) = hq_db::charters::active_for_scope(ctx.db, &scope, ctx.now) else {
        return;
    };
    let wake = opening.map_or(ctx.now + hq_db::refill_waits::gap_secs(0), |(at, _)| *at);
    let _ = hq_db::charters::note_wait(ctx.db, &row.id, wake, line);
}

fn clear_charter_wait(ctx: &Ctx<'_>) {
    let scope = format!("web:{}", ctx.thread);
    if let Ok(Some(row)) = hq_db::charters::active_for_scope(ctx.db, &scope, ctx.now) {
        let _ = hq_db::charters::clear_wait(ctx.db, &row.id);
    }
}

struct Refilled {
    lines: Vec<String>,
    /// Nothing more starts for now, but a later try can: no lane could take the work, the
    /// computer is busy, or it waits for power.
    waiting: bool,
    /// Why the queue waits for power.
    power: Option<String>,
    /// Tasks started.
    started: usize,
    /// There was nothing ready to start or no slot free: nothing is waiting.
    drained: bool,
}

async fn refill(
    ctx: &Ctx<'_>,
    card: &hq_db::job_cards::CardRow,
    initiative: &str,
    quiet_failures: bool,
) -> Refilled {
    let running = ctx
        .db
        .with_conn(registry::count_driven_running)
        .unwrap_or(ctx.cap);
    let free = (ctx.cap - running).max(0) as usize;
    let mut out = Refilled {
        lines: Vec::new(),
        waiting: false,
        power: None,
        started: 0,
        drained: false,
    };
    if free == 0 {
        out.drained = true;
        return out;
    }
    if !pipeline::can_start_on_own_branch(ctx, card) {
        out.drained = true;
        out.lines.push(format!(
            "{free} slot(s) are free, but starting the next ready task needs a standing repository grant for {} so it gets a branch of its own, so none was started.",
            card.repo
        ));
        return out;
    }
    let ready = ready_tasks(ctx.db, initiative, free + REFILL_LOOKAHEAD);
    out.drained = ready.is_empty();
    // A low battery would only die sooner with more builds on it: queued work waits for the
    // charger. Running helpers carry on, and a start the owner asks for is never held.
    if !ready.is_empty()
        && let Some(why) = hq_tools::machines::power_hold(ctx.db, &card.host, ctx.now)
    {
        out.waiting = true;
        out.power = Some(why);
        return out;
    }
    // A swamped computer would only slow every build further: queued work waits, as it does for
    // a free lane. Reviews and fixes are never held here, and naming an agent outright never is.
    if !ready.is_empty()
        && let Some(why) = ctx.ops.machine_busy(&card.host).await
    {
        out.waiting = true;
        if !quiet_failures {
            out.lines.push(format!(
                "Held back the next task: {} is busy ({why}).",
                card.host
            ));
        }
        return out;
    }
    for task in ready {
        if out.started == free {
            break;
        }
        match pipeline::start_task(ctx, card, &task).await {
            Ok(id) => {
                out.started += 1;
                out.lines.push(format!(
                    "Started {} \"{}\" in `{id}`.",
                    task.display_id, task.title
                ));
            }
            Err(e) => {
                let why = e.to_string();
                if hq_tools::harness_session::choose::is_lane_wait(&why) {
                    // Every other task would meet the same wall: stop here and wait.
                    out.waiting = true;
                    if !quiet_failures {
                        out.lines
                            .push(format!("Could not start {}: {why}.", task.display_id));
                    }
                    break;
                }
                out.lines
                    .push(format!("Could not start {}: {why}.", task.display_id));
            }
        }
    }
    out
}

/// Tries again every refill that waits for a lane, when its time is due. Quiet while the lanes
/// stay unusable; says what started once it does, and when a wait is given up. Runs in every
/// drive pass.
pub(super) async fn retry_waiting(state: &Arc<WsState>, cfg: &hq_core::config::AgentHostConfig) {
    let now = chrono::Utc::now().timestamp();
    let waits = match hq_db::refill_waits::due(&state.db, now) {
        Ok(w) => w,
        Err(e) => {
            tracing::warn!(error = %e, "session-driver: could not read waiting refills");
            return;
        }
    };
    for wait in waits {
        let lines = pipeline::retry_refill(state, cfg, &wait, now).await;
        if !lines.is_empty() {
            pipeline::queue_digest(&wait.thread, lines);
            broadcast_sync(state, &wait.thread);
        }
    }
}

/// One due wait. The lines it returns are for the chat's digest.
pub(super) async fn retry_one(ctx: &Ctx<'_>, wait: &hq_db::refill_waits::Wait) -> Vec<String> {
    let clear = || {
        let _ = hq_db::refill_waits::clear(ctx.db, &wait.card_id, &wait.initiative);
    };
    let card = match hq_db::job_cards::get(ctx.db, &wait.card_id) {
        Ok(Some(card))
            if card.ends_at > ctx.now
                && hq_db::job_cards::ended(ctx.db, &card.id)
                    .ok()
                    .flatten()
                    .is_none() =>
        {
            card
        }
        _ => {
            clear();
            return Vec::new();
        }
    };
    if ctx.now - wait.since > hq_db::refill_waits::GIVE_UP_SECS {
        clear();
        return vec![
            "No agent could take the queued work for a day, so HQ stopped waiting. Start it again when a lane is free."
                .to_string(),
        ];
    }
    let out = refill(ctx, &card, &wait.initiative, true).await;
    if out.waiting {
        let opening = next_opening(ctx, &card);
        let _ = hq_db::refill_waits::tried_again_by(
            ctx.db,
            wait,
            ctx.now,
            opening.as_ref().map(|(at, _)| *at),
        );
    } else {
        // Started, nothing left to start, or failed for another reason (said once in the
        // lines): none of these is a wait for a lane any more.
        clear();
        clear_charter_wait(ctx);
    }
    out.lines
}

/// Candidates read beyond the free slots, so a task that fails to start does not hide the next.
const REFILL_LOOKAHEAD: usize = 3;
