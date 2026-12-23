//! A helper that stopped at a sign-in, quota or sandbox failure before doing anything is moved to
//! the next lane here, and only when that fails does the owner hear of it (`alerts.rs`). The
//! decision and the restart are `hq_tools::harness_session::failover`; this is the daemon's side:
//! find the host, ask, write down what came of it.

use super::*;
use hq_db::failover_attempts;
use hq_tools::harness_session::failover::{self, Failure, Outcome};

/// What came of an attempt to move a failed helper.
pub(super) enum Tried {
    /// The work runs on a new session on another lane.
    Moved,
    /// The session had already done work, so its screen is its own output and not a lane failure.
    Worked,
    /// A replacement for this move is starting or exists; the attempt stays open and the next
    /// recovery pass settles it. Nothing is raised to the owner meanwhile.
    Pending,
    /// HQ did not move it, and why (HQ's own words, never screen text).
    Declined(String),
}

pub(super) async fn try_move(
    db: &Database,
    cfg: Option<&HqConfig>,
    row: &registry::HarnessSessionRow,
    failure: &Failure,
    resolve: &HostResolver,
) -> Tried {
    let Some(cfg) = cfg else {
        return Tried::Declined("lane failover is not configured here".into());
    };
    let host = match (resolve.as_ref())(&row.host) {
        Ok(host) => host,
        Err(e) => return Tried::Declined(format!("its host cannot be reached: {e}")),
    };
    let arc = Arc::new(db.clone());
    match failover::attempt(&arc, cfg, row, failure, host).await {
        Outcome::Moved(moved) => {
            tracing::info!(
                session = %row.id,
                to = %moved.session,
                from_lane = %moved.from_harness,
                lane = %moved.harness,
                kind = failure.kind.as_str(),
                "session-supervisor: a helper that failed before any work was moved to another lane"
            );
            alerts::refresh_digest(db);
            Tried::Moved
        }
        Outcome::Worked(why) => {
            // A real limit or refused sign-in after real work: the work is kept, not moved by
            // failover, but it is not left to sit on a lane that cannot go on. A broad phrase
            // (which a helper prints as ordinary output) never moves anything.
            if row.status == registry::STATUS_RUNNING
                && !failure.broad
                && !failure.keychain
                && matches!(failure.kind, failover::Kind::Quota | failover::Kind::Auth)
            {
                match hq_tools::harness_session::handover::live::hand_over_failed_lane(
                    &arc, row, failure,
                )
                .await
                {
                    Ok(report) if report["handover"] == "moved" => {
                        tracing::info!(
                            session = %row.id,
                            kind = failure.kind.as_str(),
                            "session-supervisor: a helper that ran out after real work was handed to another lane"
                        );
                        alerts::refresh_digest(db);
                        return Tried::Moved;
                    }
                    Ok(report) => {
                        tracing::info!(session = %row.id, report = %report, "session-supervisor: a helper that ran out after real work was not handed over");
                    }
                    Err(e) => {
                        tracing::debug!(session = %row.id, error = %e, "session-supervisor: no handover for a helper that ran out");
                    }
                }
            }
            tracing::debug!(session = %row.id, %why, "session-supervisor: not a lane failure");
            Tried::Worked
        }
        Outcome::Pending(why) => {
            tracing::info!(session = %row.id, %why, "session-supervisor: a failover move is waiting on its replacement");
            Tried::Pending
        }
        Outcome::AlreadyMoved(moved) => {
            // `attempt` declines already-moved sessions directly; if this variant ever arrives
            // here, the work is already on the replacement so do not alert the owner.
            tracing::debug!(
                session = %row.id,
                to = %moved.session,
                "session-supervisor: session was already moved"
            );
            Tried::Moved
        }
        Outcome::NoLane { why, routing } => {
            tracing::info!(session = %row.id, %why, "session-supervisor: no lane could take a failed helper");
            record_event(
                db,
                &row.id,
                "failover_declined",
                serde_json::json!({ "why": why, "kind": failure.kind.as_str(), "routing": routing }),
            );
            Tried::Declined(why)
        }
        Outcome::Declined(why) => {
            tracing::info!(session = %row.id, %why, "session-supervisor: a failed helper was not moved");
            record_event(
                db,
                &row.id,
                "failover_declined",
                serde_json::json!({ "why": why, "kind": failure.kind.as_str() }),
            );
            Tried::Declined(why)
        }
    }
}

/// The sentence the owner's item adds when HQ tried and could not move the work.
pub(super) fn declined_line(why: &str) -> String {
    format!(" HQ tried to move the work to another lane first and could not: {why}.")
}

/// How long a move may be under way before a sweep looks at it again. The move runs to its end even
/// when its sweep is cut off, so one this old and not `in_flight` was dropped with the daemon; a
/// launch it had begun can still land on the host, and a retry any sooner could meet it half way.
const RECOVER_AFTER_SECS: i64 = 120;
/// A move that is still not done after this long is reported, not retried.
const GIVE_UP_AFTER_SECS: i64 = 15 * 60;
/// Tries (the first included) before a move is reported instead of retried.
const MAX_TRIES: i64 = 3;
/// Moves one sweep looks at, so recovery cannot use up the sweep it runs in.
const MAX_PER_SWEEP: usize = 2;

/// Finds moves that were cut off (`failover_attempts` rows still `started`: a daemon that stopped) and
/// finishes each: the replacement that landed is adopted, otherwise the move is tried again, and
/// when it cannot be finished the owner is told. A retry names the same replacement session, so it
/// never starts a second one for the same failed helper.
pub(super) async fn recover_interrupted(
    db: &Database,
    cfg: Option<&HqConfig>,
    resolve: &HostResolver,
) {
    let started = match db.with_conn(failover_attempts::list_started) {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(error = %e, "session-supervisor: could not read the failover attempts");
            return;
        }
    };
    let now = chrono::Utc::now().timestamp();
    let mut looked_at = 0;
    for attempt in started {
        // A move that is still running in this process is not interrupted.
        if failover::in_flight(&attempt.session_id) || now - attempt.started_at < RECOVER_AFTER_SECS
        {
            continue;
        }
        if looked_at >= MAX_PER_SWEEP {
            break;
        }
        looked_at += 1;
        recover_one(db, cfg, resolve, &attempt, now).await;
    }
}

async fn recover_one(
    db: &Database,
    cfg: Option<&HqConfig>,
    resolve: &HostResolver,
    attempt: &failover_attempts::Attempt,
    now: i64,
) {
    let id = attempt.session_id.clone();
    let row = db.with_conn(|c| registry::get(c, &id)).ok().flatten();
    let failure = Failure::from_json(&attempt.failure);
    let (Some(row), Some(failure)) = (row, failure) else {
        end(db, attempt, now, "the failed session or its record is gone");
        return;
    };
    let give_up = cfg.is_none()
        || attempt.tries >= MAX_TRIES
        || now - attempt.started_at > GIVE_UP_AFTER_SECS;
    if give_up {
        // Out of tries: no new replacement is started, but one that landed is still adopted.
        let nonce = attempt.nonce.clone();
        let landed = db
            .with_conn(move |c| failover_attempts::landed_replacement(c, &nonce))
            .ok()
            .flatten();
        if landed.is_none() {
            let why = "the move was cut off and did not finish after repeated tries";
            end(db, attempt, now, why);
            report_unfinished(db, &row, &failure, why, true);
            return;
        }
    }
    let why = match try_move(db, cfg, &row, &failure, resolve).await {
        Tried::Moved => {
            tracing::info!(session = %row.id, tries = attempt.tries, "session-supervisor: an interrupted failover move was finished");
            return;
        }
        Tried::Declined(why) => why,
        Tried::Pending => {
            "a replacement started but the move could not be written down".to_string()
        }
        Tried::Worked => "it had already done work, so its screen is its own output".to_string(),
    };
    let settled = db
        .with_conn(|c| failover_attempts::get(c, &attempt.session_id))
        .ok()
        .flatten();
    // `try_move` settles what it decided. Still `started` means it never reached the move (the
    // host did not answer, say), which is tried again until the move is out of time.
    if settled.is_some_and(|a| a.status == failover_attempts::STARTED) {
        if !give_up {
            return;
        }
        end(db, attempt, now, &why);
    }
    // A decline is HQ's own answer, not a cut-off move: it is worded as one.
    report_unfinished(db, &row, &failure, &why, false);
}

fn end(db: &Database, attempt: &failover_attempts::Attempt, now: i64, why: &str) {
    let (id, why) = (attempt.session_id.clone(), why.to_string());
    let _ = db.with_conn(move |c| {
        failover_attempts::settle(c, &id, failover_attempts::GAVE_UP, None, Some(&why), now)
    });
}

/// The owner's item for a move that did not finish: what happened to the work and what to do, in
/// HQ's own words. `cut_off` is true only when the move was interrupted; a clean decline is not
/// described that way.
fn report_unfinished(
    db: &Database,
    row: &registry::HarnessSessionRow,
    failure: &Failure,
    why: &str,
    cut_off: bool,
) {
    let how = if cut_off {
        "HQ began moving its work to another lane, the move was cut off, and it could not be finished"
    } else {
        "HQ tried to move its work to another lane and could not"
    };
    record_event(
        db,
        &row.id,
        "failover_interrupted",
        serde_json::json!({ "why": why, "kind": failure.kind.as_str() }),
    );
    let label = session_label(row);
    let item = ValueItem::new(
        "session-supervisor",
        ValueKind::ActionNeeded,
        format!("Moving helper '{label}' to another lane did not finish"),
        format!(
            "Session {} on {} stopped because {}. {how}: {why}. Check whether a helper is already running for it; if not, start the work again on another lane with `harness_session_resume` or a new `harness_session_spawn`.",
            row.id,
            row.host,
            failure.words(),
        ),
    )
    .with_dedup_key(format!("session-failover-interrupted-{}", row.id));
    let _ = hq_db::value_items::emit(db, &item);
    alerts::refresh_digest(db);
    tracing::warn!(session = %row.id, %why, "session-supervisor: an interrupted failover move could not be finished");
}
