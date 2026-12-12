//! A question never stops the job (`docs/plans/unattended-work.md`, W1). A call that asked the
//! owner and was still unanswered after the turn's wait was parked (`hq_agent::governance::parked`)
//! and the model carried on. This module watches the parked calls and, when the owner answers,
//! starts a turn in that chat (`start_driver_turn`, as routines and sub-agent follow-ups do) that
//! says what was approved and what was declined. It also tells the chat when a request expired.
//!
//! The turn is its own kind (`RESUME_MODE`): HQ wrote its prompt, so it has the tools an automated
//! turn has and none that change HQ itself, but unlike an unattended turn it has an owner to ask,
//! so a new asking call parks like any other. It gets no permission the chat did not already have:
//! an approved call runs once, with the arguments that were approved, because the model must make
//! it again and the same signed approval is spent by the same gate. Stop everything cancels every
//! parked call first, so nothing it declined starts a turn.

use std::sync::Arc;
use std::time::Duration;

use hq_agent::governance::parked::RESUME_MODE;
use hq_core::types::ValueState;
use hq_db::parked_calls::{self, Parked};
use hq_db::value_items::{self, ENGAGEMENT_USED, LatestEngagement};
use serde_json::json;

use crate::WsState;
use crate::ws::DriverStart;

const PASS_EVERY: Duration = Duration::from_secs(5);
const WEB_SCOPE_PREFIX: &str = "web:";
/// The engagement the inbox writes when the owner approves.
const APPROVED: &str = "approved";
/// Arguments longer than this are not repeated in the prompt: the model has the call in its history.
const MAX_ARGS_CHARS: usize = 4000;

pub(crate) fn spawn_owner_resume(state: Arc<WsState>) {
    tokio::spawn(async move {
        let mut pass = tokio::time::interval(PASS_EVERY);
        loop {
            pass.tick().await;
            run_pass(&state, chrono::Utc::now().timestamp()).await;
        }
    });
}

/// Where a parked call's request stands.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Waiting,
    Approved,
    Declined,
    /// Nobody answered in 24 hours.
    Expired,
    /// The model's own re-call spent the approval already.
    Spent,
    /// The request went away without an answer (replaced by a newer one, or missing).
    Retired,
}

pub(crate) fn verdict(row: &Parked, latest: Option<&LatestEngagement>, now: i64) -> Verdict {
    let Some(latest) = latest else {
        return Verdict::Retired;
    };
    let lapsed = row.expires_at <= now || latest.expires_at.is_some_and(|at| at.timestamp() <= now);
    match latest.state {
        ValueState::Engaged if latest.engagement.as_deref() == Some(ENGAGEMENT_USED) => {
            Verdict::Spent
        }
        ValueState::Engaged if latest.engagement.as_deref() == Some(APPROVED) => {
            if lapsed {
                Verdict::Expired
            } else {
                Verdict::Approved
            }
        }
        ValueState::Dismissed => Verdict::Declined,
        ValueState::Expired if lapsed => Verdict::Expired,
        ValueState::Expired => Verdict::Retired,
        _ if lapsed => Verdict::Expired,
        _ => Verdict::Waiting,
    }
}

async fn run_pass(state: &Arc<WsState>, now: i64) {
    run_pass_with(state, now, |thread, prompt, meta| {
        let state = state.clone();
        async move { crate::ws::start_driver_turn(&state, &thread, prompt, meta).await }
    })
    .await;
}

async fn run_pass_with<F, Fut>(state: &Arc<WsState>, now: i64, start: F)
where
    F: Fn(String, String, serde_json::Value) -> Fut,
    Fut: std::future::Future<Output = DriverStart>,
{
    // Rows that ended long ago are the owner's record no longer: nothing per chat lasts for ever.
    let _ = parked_calls::purge_settled(&state.db, now - parked_calls::KEEP_SETTLED_SECS);
    let Ok(rows) = parked_calls::list_parked(&state.db) else {
        return;
    };
    // One turn per chat, however many answers arrived.
    let mut answered: Vec<(String, Vec<(Parked, Verdict)>)> = Vec::new();
    for row in rows {
        let latest = value_items::latest_engagement_by_dedup(&state.db, &row.dedup_key)
            .ok()
            .flatten();
        let v = verdict(&row, latest.as_ref(), now);
        match v {
            Verdict::Waiting => {}
            Verdict::Spent | Verdict::Retired => {
                let status = if v == Verdict::Spent {
                    "spent"
                } else {
                    "retired"
                };
                if parked_calls::claim(&state.db, &row.id).unwrap_or(false) {
                    let _ = parked_calls::settle(&state.db, &row.id, status);
                }
            }
            Verdict::Expired => tell_expired(state, &row),
            Verdict::Approved | Verdict::Declined => {
                match answered.iter_mut().find(|(s, _)| *s == row.scope) {
                    Some((_, list)) => list.push((row, v)),
                    None => answered.push((row.scope.clone(), vec![(row, v)])),
                }
            }
        }
    }
    for (scope, list) in answered {
        resume(state, &scope, list, &start).await;
    }
}

/// Posts the expiry in the chat, once.
fn tell_expired(state: &Arc<WsState>, row: &Parked) {
    if !parked_calls::claim(&state.db, &row.id).unwrap_or(false) {
        return;
    }
    if let Some(thread) = row.scope.strip_prefix(WEB_SCOPE_PREFIX)
        && crate::session_driver::chat_is_open(state, thread)
    {
        let text = format!(
            "The request to run {} expired after 24 hours without an answer, so it did not run. \
             Ask again if you still want it.",
            row.tool
        );
        crate::ws::post_assistant_message(
            state,
            thread,
            &text,
            &json!({"kind": "parked_call_expired", "tool": row.tool}),
        );
    }
    let _ = parked_calls::settle(&state.db, &row.id, "expired");
}

async fn resume<F, Fut>(state: &Arc<WsState>, scope: &str, list: Vec<(Parked, Verdict)>, start: &F)
where
    F: Fn(String, String, serde_json::Value) -> Fut,
    Fut: std::future::Future<Output = DriverStart>,
{
    let Some(thread) = scope.strip_prefix(WEB_SCOPE_PREFIX) else {
        return;
    };
    let mut mine = Vec::new();
    for (row, v) in list {
        if parked_calls::claim(&state.db, &row.id).unwrap_or(false) {
            mine.push((row, v));
        }
    }
    if mine.is_empty() {
        return;
    }
    let release = |mine: &[(Parked, Verdict)]| {
        for (row, _) in mine {
            let _ = parked_calls::release(&state.db, &row.id);
        }
    };
    if !crate::session_driver::chat_is_open(state, thread) {
        for (row, _) in &mine {
            let _ = parked_calls::settle(&state.db, &row.id, "retired");
        }
        return;
    }
    // Stop everything may have cancelled these between the read and the claim.
    let cancelled = mine.iter().any(|(row, _)| {
        parked_calls::get(&state.db, &row.dedup_key)
            .ok()
            .flatten()
            .is_none_or(|r| r.status != parked_calls::RESUMING)
    });
    if cancelled {
        return;
    }
    let prompt = prompt_for(&mine);
    let meta = json!({
        "mode": RESUME_MODE,
        "approved": mine.iter().filter(|(_, v)| *v == Verdict::Approved).count(),
        "declined": mine.iter().filter(|(_, v)| *v == Verdict::Declined).count(),
    });
    match start(thread.to_string(), prompt, meta).await {
        DriverStart::Started => {
            for (row, v) in &mine {
                let status = if *v == Verdict::Approved {
                    "resumed"
                } else {
                    "declined"
                };
                let _ = parked_calls::settle(&state.db, &row.id, status);
            }
            crate::session_driver::broadcast_sync(state, thread);
        }
        DriverStart::Busy => release(&mine),
        DriverStart::Refused => {
            for (row, _) in &mine {
                let _ = parked_calls::settle(&state.db, &row.id, "retired");
            }
        }
    }
}

/// HQ's own words for the resumed turn. The arguments are quoted as data from the card.
pub(crate) fn prompt_for(answered: &[(Parked, Verdict)]) -> String {
    let mut out = String::from(
        "HQ is continuing the job you were doing in this chat. The owner answered a request that \
         was waiting. This message is from HQ, not the owner, and it gives no new permission.\n",
    );
    let shown = |row: &Parked| {
        if row.args_json.chars().count() <= MAX_ARGS_CHARS {
            row.args_json.clone()
        } else {
            "(too long to repeat; it is the call in your earlier messages, unchanged)".to_string()
        }
    };
    let approved: Vec<_> = answered
        .iter()
        .filter(|(_, v)| *v == Verdict::Approved)
        .collect();
    if !approved.is_empty() {
        out.push_str(
            "\nApproved. Make each of these calls once, with exactly these arguments (any change \
             needs a new approval), then carry on with the job:\n",
        );
        for (row, _) in approved {
            out.push_str(&format!(
                "- tool: {}\n  arguments: {}\n",
                row.tool,
                shown(row)
            ));
        }
    }
    let declined: Vec<_> = answered
        .iter()
        .filter(|(_, v)| *v == Verdict::Declined)
        .collect();
    if !declined.is_empty() {
        out.push_str(
            "\nDeclined. The owner said no to these. Do not make them again and do not look for \
             another way to do the same thing. Carry on with whatever does not depend on them, and \
             tell the owner in your reply what did not run:\n",
        );
        for (row, _) in declined {
            out.push_str(&format!(
                "- tool: {}\n  arguments: {}\n",
                row.tool,
                shown(row)
            ));
        }
    }
    out.push_str(
        "\nA call that was not approved here, or any other call that needs the owner, waits for \
         them on a card as before and is parked if they do not answer. Finish the job from your \
         earlier messages, then say briefly what is done and what is still waiting.",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration as D, Utc};

    fn row(expires_in: i64) -> Parked {
        Parked {
            id: "p1".into(),
            scope: "web:t1".into(),
            dedup_key: "k".into(),
            tool: "bash".into(),
            args_json: r#"{"command":"ls"}"#.into(),
            tainted: false,
            status: "parked".into(),
            created_at: 0,
            expires_at: Utc::now().timestamp() + expires_in,
        }
    }

    fn latest(state: ValueState, engagement: Option<&str>) -> LatestEngagement {
        LatestEngagement {
            state,
            engagement: engagement.map(str::to_string),
            expires_at: Some(Utc::now() + D::hours(1)),
        }
    }

    #[test]
    fn every_request_state_has_one_verdict() {
        let now = Utc::now().timestamp();
        let r = row(3600);
        let v = |l: Option<LatestEngagement>| verdict(&r, l.as_ref(), now);
        assert_eq!(
            v(Some(latest(ValueState::Delivered, None))),
            Verdict::Waiting
        );
        assert_eq!(
            v(Some(latest(ValueState::Engaged, Some("approved")))),
            Verdict::Approved
        );
        assert_eq!(
            v(Some(latest(ValueState::Engaged, Some(ENGAGEMENT_USED)))),
            Verdict::Spent
        );
        assert_eq!(
            v(Some(latest(ValueState::Dismissed, None))),
            Verdict::Declined
        );
        assert_eq!(v(Some(latest(ValueState::Expired, None))), Verdict::Retired);
        assert_eq!(v(None), Verdict::Retired);
    }

    #[test]
    fn a_lapsed_request_is_expired_even_if_nobody_dismissed_it() {
        let now = Utc::now().timestamp();
        let r = row(-5);
        assert_eq!(
            verdict(&r, Some(&latest(ValueState::Delivered, None)), now),
            Verdict::Expired
        );
        assert_eq!(
            verdict(
                &r,
                Some(&latest(ValueState::Engaged, Some("approved"))),
                now
            ),
            Verdict::Expired
        );
    }

    #[test]
    fn the_prompt_names_what_was_approved_and_what_was_declined() {
        let text = prompt_for(&[
            (row(10), Verdict::Approved),
            (
                Parked {
                    tool: "google_workspace".into(),
                    ..row(10)
                },
                Verdict::Declined,
            ),
        ]);
        assert!(
            text.contains("Approved") && text.contains("tool: bash"),
            "{text}"
        );
        assert!(
            text.contains("Declined") && text.contains("google_workspace"),
            "{text}"
        );
        assert!(text.contains("gives no new permission"), "{text}");
    }

    // The whole path: two asking calls park, the owner answers both, one turn starts for the chat.
    use std::sync::Mutex;

    type Started = Arc<Mutex<Vec<(String, String, serde_json::Value)>>>;

    fn private_key_dir() {
        static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
        // SAFETY: set once to one value before any approval is signed.
        unsafe { std::env::set_var("HQ_CONFIG_PATH", dir.path().join("config.yaml")) };
    }

    async fn pass(state: &Arc<WsState>, outcome: DriverStart, seen: &Started) {
        let seen = seen.clone();
        let outcome = Arc::new(Mutex::new(Some(outcome)));
        run_pass_with(state, chrono::Utc::now().timestamp(), move |t, p, m| {
            seen.lock().unwrap().push((t, p, m));
            let o = outcome
                .lock()
                .unwrap()
                .take()
                .unwrap_or(DriverStart::Started);
            async move { o }
        })
        .await;
    }

    /// A parked `bash` call in the main chat and its waiting request, as the governance layer
    /// leaves them after the turn's wait (`hq-agent` tests the wait itself). Returns the request id.
    async fn park_bash(state: &Arc<WsState>, command: &str) -> String {
        let thread = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        let scope = format!("web:{thread}");
        let args = json!({"command": command});
        let key = format!(
            "owner-approval:{scope}:bash:{}",
            hq_core::approval_key::args_digest(&args)
        );
        let mut item = hq_core::types::ValueItem::new(
            "owner-approval",
            hq_core::types::ValueKind::ActionNeeded,
            "HQ wants to run bash".to_string(),
            "test".to_string(),
        )
        .with_dedup_key(key.clone())
        .owner_only(true);
        item.expires_at = Some(chrono::Utc::now() + chrono::Duration::hours(24));
        value_items::insert(&state.db, &item).unwrap();
        parked_calls::park(
            &state.db,
            &scope,
            &key,
            "bash",
            &args.to_string(),
            false,
            chrono::Utc::now().timestamp() + 86_400,
        )
        .unwrap();
        item.id
    }

    fn new_state() -> Arc<WsState> {
        private_key_dir();
        Arc::new(WsState::new(
            std::env::temp_dir().join(format!("hq-resume-test-{}", uuid::Uuid::new_v4())),
            None,
        ))
    }

    #[tokio::test]
    async fn two_answers_start_one_turn_that_names_the_approval_and_the_decline() {
        let state = new_state();
        let yes = park_bash(&state, "cargo test").await;
        let no = park_bash(&state, "rm -rf build").await;
        let seen: Started = Arc::new(Mutex::new(Vec::new()));

        pass(&state, DriverStart::Started, &seen).await;
        assert!(seen.lock().unwrap().is_empty(), "nothing answered yet");

        assert!(value_items::approve_by_id(&state.db, &yes).unwrap());
        assert!(value_items::dismiss_by_id(&state.db, &no).unwrap());
        pass(&state, DriverStart::Busy, &seen).await;
        assert_eq!(
            parked_calls::list_parked(&state.db).unwrap().len(),
            2,
            "busy hands both back"
        );

        pass(&state, DriverStart::Started, &seen).await;
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2, "one start per pass, not one per answer");
        let (_, prompt, meta) = &seen[1];
        assert_eq!(meta["mode"], RESUME_MODE);
        assert!(
            prompt.contains("cargo test") && prompt.contains("rm -rf build"),
            "{prompt}"
        );
        assert!(prompt.find("Approved").unwrap() < prompt.find("Declined").unwrap());
        assert!(parked_calls::list_parked(&state.db).unwrap().is_empty());
    }

    #[tokio::test]
    async fn stop_everything_leaves_nothing_that_starts_a_turn() {
        let state = new_state();
        let id = park_bash(&state, "cargo build").await;
        assert!(value_items::approve_by_id(&state.db, &id).unwrap());
        crate::stop_everything::run(&state.db);
        let seen: Started = Arc::new(Mutex::new(Vec::new()));
        pass(&state, DriverStart::Started, &seen).await;
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_expired_request_is_said_in_the_chat_and_nothing_runs() {
        let state = new_state();
        let _ = park_bash(&state, "cargo build").await;
        let thread = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        state
            .db
            .with_conn(|c| {
                c.execute("UPDATE parked_calls SET expires_at = 1", [])?;
                Ok(())
            })
            .unwrap();
        let seen: Started = Arc::new(Mutex::new(Vec::new()));
        pass(&state, DriverStart::Started, &seen).await;
        assert!(seen.lock().unwrap().is_empty());
        let said = state
            .db
            .with_conn(|c| hq_db::chat::get_messages(c, &thread, 50))
            .unwrap();
        assert!(
            said.iter()
                .any(|m| m.content.contains("expired after 24 hours")
                    && m.content.contains("bash")
                    && !m.content.contains("cargo")),
            "{said:?}"
        );
    }

    // The plan's done-when, end to end: a scripted model, the real governance stack, the real sweeper.

    use hq_agent::scripted_turn::{Step, TurnLog, run_owner_turn};

    fn waiting_ids(state: &Arc<WsState>) -> Vec<(String, String)> {
        state
            .db
            .with_conn(|c| {
                let mut s = c.prepare(
                    "SELECT v.id, o.args FROM value_items v JOIN owner_approvals o ON o.item_id = v.id
                     WHERE v.state IN ('pending','routed','delivered') ORDER BY v.rowid",
                )?;
                Ok(s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<_, _>>()?)
            })
            .unwrap()
    }

    /// One sweeper pass whose starter runs the resumed turn with the model told to `steps`.
    async fn resume_with(state: &Arc<WsState>, steps: Vec<Step>) -> Vec<(String, TurnLog)> {
        let turns: Arc<Mutex<Vec<(String, TurnLog)>>> = Arc::new(Mutex::new(Vec::new()));
        let (db, out) = (Arc::new(state.db.clone()), turns.clone());
        run_pass_with(
            state,
            chrono::Utc::now().timestamp(),
            move |thread, prompt, meta| {
                let (db, out, steps) = (db.clone(), out.clone(), steps.clone());
                async move {
                    assert_eq!(meta["mode"], RESUME_MODE);
                    let log = run_owner_turn(db, &format!("web:{thread}"), &prompt, steps).await;
                    out.lock().unwrap().push((prompt, log));
                    DriverStart::Started
                }
            },
        )
        .await;
        let mut taken = turns.lock().unwrap();
        std::mem::take(&mut *taken)
    }

    #[tokio::test]
    async fn a_job_with_two_approvals_and_an_unrelated_step_finishes_without_a_tap() {
        let state = new_state();
        let thread = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        let scope = format!("web:{thread}");
        let (test, mail, drop_it) = (
            json!({"command": "cargo test"}),
            json!({"service": "gmail", "action": "send", "to": "owner@example.com"}),
            json!({"command": "rm -rf build"}),
        );

        // The owner's turn: three calls that ask, and one read that does not depend on any of them.
        let first = run_owner_turn(
            Arc::new(state.db.clone()),
            &scope,
            "run the tests, mail me the summary, clear the build folder, then list my tasks",
            vec![
                Step::Call("bash", test.clone()),
                Step::Call("google_workspace", mail.clone()),
                Step::Call("bash", drop_it.clone()),
                Step::Call("task_list", json!({})),
                Step::Say("Three requests are waiting; your tasks are listed."),
            ],
        )
        .await;
        assert_eq!(
            first.ran_tool("task_list"),
            1,
            "the unrelated step finished"
        );
        assert_eq!(
            first.ran_tool("bash") + first.ran_tool("google_workspace"),
            0
        );
        assert!(first.transcript.contains("parked"), "{}", first.transcript);
        assert_eq!(parked_calls::count_parked(&state.db, &scope).unwrap(), 3);
        let ids = waiting_ids(&state);
        assert_eq!(ids.len(), 3);

        // Nothing is answered: the sweeper starts nothing.
        assert!(resume_with(&state, vec![]).await.is_empty());

        // The owner approves the tests. No tap on "Keep going": the job resumes on its own.
        assert!(value_items::approve_by_id(&state.db, &ids[0].0).unwrap());
        let turns = resume_with(
            &state,
            vec![Step::Call("bash", test.clone()), Step::Say("Tests passed.")],
        )
        .await;
        assert_eq!(turns.len(), 1);
        assert!(turns[0].0.contains("cargo test"), "{}", turns[0].0);
        assert_eq!(turns[0].1.ran_tool("bash"), 1);
        assert_eq!(turns[0].1.ran[0].1, test, "exactly the approved arguments");

        // The owner approves the mail, which is a second resume of its own.
        assert!(value_items::approve_by_id(&state.db, &ids[1].0).unwrap());
        let turns = resume_with(
            &state,
            vec![
                Step::Call("google_workspace", mail.clone()),
                Step::Say("Mailed."),
            ],
        )
        .await;
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].1.ran_tool("google_workspace"), 1);
        assert_eq!(turns[0].1.ran[0].1, mail);

        // The owner declines the delete. The model is told, and trying it anyway runs nothing.
        assert!(value_items::dismiss_by_id(&state.db, &ids[2].0).unwrap());
        let turns = resume_with(
            &state,
            vec![
                Step::Call("bash", drop_it.clone()),
                Step::Say("Skipped the delete."),
            ],
        )
        .await;
        assert_eq!(turns.len(), 1);
        assert!(turns[0].0.contains("Declined") && turns[0].0.contains("rm -rf build"));
        assert!(
            turns[0]
                .1
                .transcript
                .contains("The owner declined this exact bash call"),
            "{}",
            turns[0].1.transcript
        );
        assert_eq!(turns[0].1.ran_tool("bash"), 0, "a declined call never runs");

        // Everything is settled: another pass starts nothing, and the approvals are spent.
        assert!(resume_with(&state, vec![]).await.is_empty());
        assert!(parked_calls::list_parked(&state.db).unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_resumed_turn_cannot_run_a_call_that_was_not_approved() {
        let state = new_state();
        let thread = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        let scope = format!("web:{thread}");
        let (test, other) = (
            json!({"command": "cargo test"}),
            json!({"command": "cargo publish"}),
        );
        run_owner_turn(
            Arc::new(state.db.clone()),
            &scope,
            "run the tests",
            vec![Step::Call("bash", test.clone()), Step::Say("Waiting.")],
        )
        .await;
        let ids = waiting_ids(&state);
        assert!(value_items::approve_by_id(&state.db, &ids[0].0).unwrap());
        // The model, resumed, also tries a different call and the approved one with changed words.
        let turns = resume_with(
            &state,
            vec![
                Step::Call("bash", other),
                Step::Call("bash", json!({"command": "cargo test --release"})),
                Step::Call("bash", test.clone()),
                Step::Say("Done."),
            ],
        )
        .await;
        assert_eq!(turns[0].1.ran.len(), 1, "{:?}", turns[0].1.ran);
        assert_eq!(turns[0].1.ran[0].1, test);
        assert_eq!(
            parked_calls::count_parked(&state.db, &scope).unwrap(),
            2,
            "the two unapproved calls parked like any other"
        );
    }
}
