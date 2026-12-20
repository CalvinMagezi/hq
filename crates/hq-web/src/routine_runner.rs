//! Fires the owner's routines (`hq_tools::routines`): a recurring prompt that asks the model at a
//! clock time or on an interval and answers in the one main chat. It starts the same kind of turn
//! the session driver does (`start_driver_turn`): the prompt is not stored as a message, the
//! reply is, and the turn runs unattended with the tools that change HQ withheld.
//!
//! A planned run is claimed before it starts (`routine_runs`, unique by rule and planned time), so
//! a restart, a second process or a clock that went back never starts it twice. Overdue runs fold
//! into one that says how many it stands for. A busy chat gives the claim back and the next pass
//! tries again; a run that was running when HQ stopped is marked lost and is not run again.

use std::sync::Arc;
use std::time::Duration;

use hq_db::routines::{self, Routine};
use hq_tools::routines::prompt::{firing_prompt, read_notes};
use hq_tools::routines::schedule::Schedule;
use serde_json::json;

use crate::WsState;
use crate::ws::DriverStart;

const PASS_EVERY: Duration = Duration::from_secs(30);

pub(crate) fn spawn_routine_runner(state: Arc<WsState>) {
    tokio::spawn(async move {
        let lost = routines::settle_after_restart(&state.db, chrono::Utc::now().timestamp());
        if let Ok(n) = lost
            && n > 0
        {
            tracing::info!(
                n,
                "routines: runs that were unfinished when HQ stopped marked lost"
            );
        }
        let mut changes = state.db.changes();
        loop {
            run_pass(&state, chrono::Utc::now().timestamp()).await;
            // A routine fires at a clock time the database does not announce, so with one active
            // it looks every 30 s. With none, it sleeps until one is made (a write wakes it).
            let any = routines::list_active(&state.db)
                .map(|r| !r.is_empty())
                .unwrap_or(true);
            let wait = if any {
                PASS_EVERY
            } else {
                hq_db::changes::IDLE_FALLBACK
            };
            changes.wait(wait).await;
        }
    });
}

/// One pass that starts real turns in the main chat.
async fn run_pass(state: &Arc<WsState>, now: i64) {
    run_pass_with(state, now, |thread, prompt, meta| {
        let state = state.clone();
        async move { crate::ws::start_driver_turn(&state, &thread, prompt, meta).await }
    })
    .await;
}

/// One look at every active routine. At most one run starts per pass: the main chat has one reply
/// at a time, so the others would only find it busy.
async fn run_pass_with<F, Fut>(state: &Arc<WsState>, now: i64, start: F)
where
    F: Fn(String, String, serde_json::Value) -> Fut,
    Fut: std::future::Future<Output = DriverStart>,
{
    let Ok(active) = routines::list_active(&state.db) else {
        return;
    };
    for routine in active {
        if routine.expires_at.is_some_and(|e| e <= now) {
            let _ = routines::end(&state.db, &routine.id, now);
            continue;
        }
        if fire_if_due(state, &routine, now, &start).await {
            return;
        }
    }
}

/// Returns true when this pass should stop (a run started, or the chat is busy).
async fn fire_if_due<F, Fut>(state: &Arc<WsState>, routine: &Routine, now: i64, start: &F) -> bool
where
    F: Fn(String, String, serde_json::Value) -> Fut,
    Fut: std::future::Future<Output = DriverStart>,
{
    let (Ok(tz), Ok(rule)) = (routine.tz.parse(), Schedule::parse(&routine.schedule)) else {
        tracing::warn!(routine = %routine.id, "routines: schedule or zone unreadable, skipped");
        return false;
    };
    let last = routines::last_planned(&state.db, &routine.id)
        .ok()
        .flatten();
    let Some(due) = rule.due(tz, routine.anchor_at, last, now) else {
        return false;
    };
    let Ok(thread) = state.db.with_conn(hq_db::chat::main_thread) else {
        return false;
    };
    let thread_id = thread.thread_id;
    if !crate::session_driver::chat_is_open(state, &thread_id) {
        return false;
    }
    match routines::claim_run(&state.db, &routine.id, due.planned_at, due.folded, now) {
        Ok(true) => {}
        // Already claimed by another pass or process, or the database is unwell: not this pass.
        _ => return false,
    }
    let notes = routine
        .notes_path
        .as_deref()
        .and_then(|p| read_notes(&state.vault_path, p));
    let prompt = firing_prompt(
        routine,
        tz,
        due.planned_at,
        due.folded,
        now,
        notes.as_deref(),
    );
    let meta = json!({
        "mode": hq_tools::routines::DRIVER_MODE,
        "routine_id": routine.id,
        "title": routine.title,
        "planned_at": due.planned_at,
        "folded": due.folded,
    });
    match start(thread_id.clone(), prompt, meta).await {
        DriverStart::Started => {
            let _ = routines::mark_running(&state.db, &routine.id, due.planned_at);
            crate::session_driver::broadcast_sync(state, &thread_id);
            true
        }
        DriverStart::Busy | DriverStart::NoConfig | DriverStart::Refused => {
            let _ = routines::release_claim(&state.db, &routine.id, due.planned_at);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::routines::NewRoutine;
    use std::sync::Mutex;

    /// What a pass asked its starter to run: (thread, prompt, meta).
    type Started = Arc<Mutex<Vec<(String, String, serde_json::Value)>>>;

    fn state_with_routine(rule: &Schedule, anchor: i64) -> (Arc<WsState>, Routine) {
        let state = Arc::new(WsState::new(
            std::env::temp_dir().join(format!("hq-routine-test-{}", uuid::Uuid::new_v4())),
            None,
        ));
        let r = routines::create(
            &state.db,
            &NewRoutine {
                title: "Build check",
                prompt: "Look at the open pull requests.",
                schedule: &rule.to_json(),
                tz: "Africa/Kampala",
                notes_path: None,
                expires_at: None,
            },
            anchor,
        )
        .unwrap();
        (state, r)
    }

    fn every_hour() -> Schedule {
        Schedule::Every { minutes: 60 }
    }

    /// A pass whose starter records what it was asked to run and answers `outcome`.
    async fn pass(state: &Arc<WsState>, now: i64, outcome: DriverStart, seen: &Started) {
        let seen = seen.clone();
        let outcome = Arc::new(Mutex::new(Some(outcome)));
        run_pass_with(state, now, move |thread, prompt, meta| {
            seen.lock().unwrap().push((thread, prompt, meta));
            let o = outcome
                .lock()
                .unwrap()
                .take()
                .unwrap_or(DriverStart::Started);
            async move { o }
        })
        .await;
    }

    #[tokio::test]
    async fn a_due_run_starts_in_the_main_chat_once_and_a_busy_chat_gives_the_claim_back() {
        let (state, r) = state_with_routine(&every_hour(), 1_000_000);
        let seen = Arc::new(Mutex::new(Vec::new()));
        pass(&state, 1_000_000 + 3599, DriverStart::Started, &seen).await;
        assert!(seen.lock().unwrap().is_empty(), "not due yet");

        pass(&state, 1_000_000 + 3600, DriverStart::Busy, &seen).await;
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert!(
            routines::recent_runs(&state.db, &r.id, 5)
                .unwrap()
                .is_empty(),
            "claim given back"
        );

        pass(&state, 1_000_000 + 3660, DriverStart::Started, &seen).await;
        let runs = routines::recent_runs(&state.db, &r.id, 5).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!((runs[0].planned_at, runs[0].folded), (1_000_000 + 3600, 0));
        assert_eq!(runs[0].state, routines::RUN_RUNNING);
        pass(&state, 1_000_000 + 3700, DriverStart::Started, &seen).await;
        assert_eq!(
            seen.lock().unwrap().len(),
            2,
            "the same planned time never starts twice"
        );

        let seen = seen.lock().unwrap();
        let main = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        assert_eq!(seen[1].0, main, "runs answer in the one main chat");
        assert!(seen[1].1.contains("Look at the open pull requests."));
        assert_eq!(seen[1].2["mode"], "routine");
        assert_eq!(seen[1].2["routine_id"], r.id.as_str());
    }

    #[tokio::test]
    async fn a_paused_rule_and_an_expired_rule_do_not_run() {
        let (state, r) = state_with_routine(&every_hour(), 1_000_000);
        let seen = Arc::new(Mutex::new(Vec::new()));
        routines::pause(&state.db, &r.id, 1_000_100).unwrap();
        pass(&state, 1_000_000 + 7200, DriverStart::Started, &seen).await;

        let (state2, r2) = state_with_routine(&every_hour(), 1_000_000);
        state2
            .db
            .with_conn(|c| {
                c.execute(
                    "UPDATE routines SET expires_at = 1000500 WHERE id = ?1",
                    [&r2.id],
                )?;
                Ok(())
            })
            .unwrap();
        pass(&state2, 1_000_000 + 7200, DriverStart::Started, &seen).await;
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(
            routines::get(&state2.db, &r2.id).unwrap().unwrap().status,
            routines::STATUS_ENDED
        );
    }

    #[tokio::test]
    async fn downtime_folds_into_one_run_that_says_so() {
        let (state, r) = state_with_routine(&every_hour(), 1_000_000);
        let seen = Arc::new(Mutex::new(Vec::new()));
        pass(
            &state,
            1_000_000 + 5 * 3600 + 30,
            DriverStart::Started,
            &seen,
        )
        .await;
        let runs = routines::recent_runs(&state.db, &r.id, 5).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(
            (runs[0].planned_at, runs[0].folded),
            (1_000_000 + 5 * 3600, 4)
        );
        assert!(
            seen.lock().unwrap()[0]
                .1
                .contains("4 earlier planned runs were missed")
        );
    }

    #[tokio::test]
    async fn only_one_run_starts_per_pass() {
        let (state, _a) = state_with_routine(&every_hour(), 1_000_000);
        routines::create(
            &state.db,
            &NewRoutine {
                title: "Second",
                prompt: "Another.",
                schedule: &every_hour().to_json(),
                tz: "Africa/Kampala",
                notes_path: None,
                expires_at: None,
            },
            1_000_000,
        )
        .unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        pass(&state, 1_000_000 + 3700, DriverStart::Started, &seen).await;
        assert_eq!(seen.lock().unwrap().len(), 1);
        pass(&state, 1_000_000 + 3730, DriverStart::Started, &seen).await;
        assert_eq!(
            seen.lock().unwrap().len(),
            2,
            "the other waits for the next pass"
        );
    }
}
