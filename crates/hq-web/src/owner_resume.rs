//! A question never stops the job (`docs/plans/unattended-work.md`, W1). A call that asked the
//! owner and was still unanswered after the turn's wait was parked (`hq_agent::governance::parked`)
//! and the model carried on. This module watches the parked calls and, when the owner answers,
//! starts a turn in that chat (`start_driver_turn`, as routines and sub-agent follow-ups do) that
//! says what was approved and what was declined. It also tells the chat when a request expired or
//! an answer could not start a turn.
//!
//! The turn is its own kind (`RESUME_MODE`): HQ wrote its prompt and nobody typed it, so it has the
//! tools an automated turn has and none that change HQ itself, and every rule that refuses
//! something to a turn nobody typed applies (`TaintTracker::is_not_typed`). Unlike an unattended
//! turn it has an owner to ask, so a new asking call parks like any other and the chat's normal
//! command rules decide the rest. It gets no permission the chat did not already have: an approved
//! call runs once, with the arguments that were approved, because the model must make it again and
//! the same signed approval is spent by the same gate.
//!
//! Stop everything cancels every parked call, voids approvals nobody has spent, and the start itself
//! asks "still wanted?" under the chat's turn lock, so nothing it declined starts a turn.

use std::sync::Arc;
use std::time::Duration;

use hq_agent::governance::ASK_OWNER_TOOL;
use hq_agent::governance::parked::RESUME_MODE;
use hq_core::types::ValueState;
use hq_db::parked_calls::{self, Parked};
use hq_db::value_items::{self, ENGAGEMENT_USED, LatestEngagement};
use serde_json::json;

use crate::WsState;
use crate::ws::{DriverStart, StillWanted};

/// The longest a pass waits with no change: a parked call lapses after 24 hours.
const PASS_EVERY: Duration = Duration::from_secs(300);
const WEB_SCOPE_PREFIX: &str = "web:";
/// The engagement the inbox writes when the owner approves.
const APPROVED: &str = "approved";
/// Arguments longer than this are not repeated in the prompt: the model has the call in its history.
const MAX_ARGS_CHARS: usize = 4000;

/// Rung when the owner answers a request, so a parked call goes on now and not at the next tick.
static ANSWERED: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Asks the watcher to look at the parked calls now. One ring is kept for a pass that is already running.
pub(crate) fn look_now() {
    ANSWERED.notify_one();
}

pub(crate) fn spawn_owner_resume(state: Arc<WsState>) {
    adopt_orphans(&state);
    tokio::spawn(async move {
        let mut changes = state.db.changes();
        // Answers given just before HQ stopped are carried out now, not at the next change.
        run_pass(&state, chrono::Utc::now().timestamp()).await;
        loop {
            tokio::select! {
                _ = changes.wait(PASS_EVERY) => {}
                () = ANSWERED.notified() => {}
            }
            run_pass(&state, chrono::Utc::now().timestamp()).await;
        }
    });
}

/// HQ has just started, so no reply is running and every row still held belongs to one that died
/// with the last process, however young it is. An answer in the first two minutes would otherwise
/// wait for the next slow pass.
fn adopt_orphans(state: &WsState) {
    let just_ahead = chrono::Utc::now().timestamp() + 1;
    if let Err(e) = parked_calls::recover_stale(&state.db, just_ahead) {
        tracing::warn!("could not take over the calls of the last run: {e:#}");
    }
}

/// Where a parked call's request stands.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Waiting,
    Approved,
    Declined,
    /// The request lapsed (24 hours); `answered` when the owner had approved it before.
    Expired {
        answered: bool,
    },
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
                Verdict::Expired { answered: true }
            } else {
                Verdict::Approved
            }
        }
        ValueState::Dismissed => Verdict::Declined,
        ValueState::Expired if lapsed => Verdict::Expired { answered: false },
        ValueState::Expired => Verdict::Retired,
        _ if lapsed => Verdict::Expired { answered: false },
        _ => Verdict::Waiting,
    }
}

async fn run_pass(state: &Arc<WsState>, now: i64) {
    run_pass_with(state, now, |thread, prompt, meta, still_wanted| {
        let state = state.clone();
        async move {
            crate::ws::start_driver_turn_if(&state, &thread, prompt, meta, still_wanted).await
        }
    })
    .await;
}

/// Rows a pass holds and has not settled go back to waiting when the pass ends any way at all
/// (an early return, a cancelled future). Settled rows are not `resuming`, so this leaves them be.
struct Held {
    db: hq_db::Database,
    ids: Vec<String>,
}

impl Drop for Held {
    fn drop(&mut self) {
        for id in &self.ids {
            let _ = parked_calls::release(&self.db, id);
        }
    }
}

async fn run_pass_with<F, Fut>(state: &Arc<WsState>, now: i64, start: F)
where
    F: Fn(String, String, serde_json::Value, StillWanted) -> Fut,
    Fut: std::future::Future<Output = DriverStart>,
{
    // A pass that died mid-start (HQ restarted) left rows held: give them back.
    let _ = parked_calls::recover_stale(&state.db, now - parked_calls::STALE_CLAIM_SECS);
    // Rows that ended long ago are the owner's record no longer: nothing per chat lasts for ever.
    let _ = parked_calls::purge_settled(&state.db, now - parked_calls::KEEP_SETTLED_SECS);
    let _ = hq_db::owner_asks::purge_old(&state.db, now);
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
            Verdict::Expired { answered } => tell_expired(state, &row, answered).await,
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

/// Whether a reply is running in this chat. Nothing is posted into one: the message would land in
/// the middle of the reply the owner is reading.
async fn chat_has_turn(state: &Arc<WsState>, thread: &str) -> bool {
    state.active_chat_turns.read().await.contains_key(thread)
}

/// The chat's status, or `None` when there is no such chat.
fn chat_status(state: &Arc<WsState>, thread: &str) -> Option<String> {
    state
        .db
        .with_conn(|c| hq_db::chat::get_thread(c, thread))
        .ok()
        .flatten()
        .map(|t| t.status)
}

fn post(state: &Arc<WsState>, thread: &str, text: &str, kind: &str, tool: &str) {
    crate::ws::post_assistant_message(state, thread, text, &json!({"kind": kind, "tool": tool}));
}

/// Says in the chat that a request lapsed, once. It names the tool and never its arguments.
async fn tell_expired(state: &Arc<WsState>, row: &Parked, answered: bool) {
    if !parked_calls::claim(&state.db, &row.id).unwrap_or(false) {
        return;
    }
    let _held = Held {
        db: state.db.clone(),
        ids: vec![row.id.clone()],
    };
    if let Some(thread) = row.scope.strip_prefix(WEB_SCOPE_PREFIX)
        && chat_status(state, thread).is_some()
    {
        if chat_has_turn(state, thread).await {
            return; // try again once the reply ends
        }
        let text = if row.tool == ASK_OWNER_TOOL {
            "A question HQ asked you expired after 24 hours without an answer. It will ask again if it still matters."
                .to_string()
        } else if answered {
            format!(
                "You approved the request to run {}, but 24 hours passed before it ran, so it did \
                 not run. Ask again if you still want it.",
                row.tool
            )
        } else {
            format!(
                "The request to run {} expired after 24 hours without an answer, so it did not \
                 run. Ask again if you still want it.",
                row.tool
            )
        };
        post(state, thread, &text, "parked_call_expired", &row.tool);
    }
    let _ = parked_calls::settle(&state.db, &row.id, "expired");
}

/// Says in the chat that the owner's answer could not start a turn, and what that means for each
/// call. Names tools only.
fn answer_unusable_text(mine: &[(Parked, Verdict)], why: &str) -> String {
    let mut text = format!(
        "You answered a request from HQ, but HQ could not carry on afterwards, because {why}."
    );
    for (row, v) in mine {
        if row.tool == ASK_OWNER_TOOL {
            text.push_str(if *v == Verdict::Approved {
                "\nYou answered a question from HQ, but HQ could not use the answer."
            } else {
                "\nYou dismissed a question from HQ."
            });
        } else if *v == Verdict::Approved {
            text.push_str(&format!(
                "\nYou approved the request to run {}, but it did not run.",
                row.tool
            ));
        } else {
            text.push_str(&format!(
                "\nYou declined the request to run {}; it did not run.",
                row.tool
            ));
        }
    }
    text.push_str("\nAsk here to carry on.");
    text
}

async fn resume<F, Fut>(state: &Arc<WsState>, scope: &str, list: Vec<(Parked, Verdict)>, start: &F)
where
    F: Fn(String, String, serde_json::Value, StillWanted) -> Fut,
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
    // Every exit below gives back whatever it did not settle.
    let _held = Held {
        db: state.db.clone(),
        ids: mine.iter().map(|(row, _)| row.id.clone()).collect(),
    };
    let settle_all = |status: &str| {
        for (row, _) in &mine {
            let _ = parked_calls::settle(&state.db, &row.id, status);
        }
    };
    match chat_status(state, thread).as_deref() {
        None => return settle_all("retired"),
        Some("archived") => {
            let text = answer_unusable_text(&mine, "this chat is archived");
            post(state, thread, &text, "parked_call_unusable", "");
            return settle_all("retired");
        }
        Some(_) => {}
    }
    // Stop everything may have cancelled these between the read and the claim; the start checks
    // again under the chat's lock.
    let (db, keys) = (
        state.db.clone(),
        mine.iter()
            .map(|(row, _)| row.dedup_key.clone())
            .collect::<Vec<_>>(),
    );
    let still_wanted: StillWanted = Box::new(move || {
        keys.iter().all(|key| {
            parked_calls::get(&db, key)
                .ok()
                .flatten()
                .is_some_and(|r| r.status == parked_calls::RESUMING)
        })
    });
    let prompt = prompt_for(&state.db, &mine);
    let meta = json!({
        "mode": RESUME_MODE,
        // The owner's work carrying on after their answer: its outcome is news to them.
        "tell": true,
        "approved": mine.iter().filter(|(_, v)| *v == Verdict::Approved).count(),
        "declined": mine.iter().filter(|(_, v)| *v == Verdict::Declined).count(),
        "allow_tools": allowed_tools(&state.db, &mine),
    });
    match start(thread.to_string(), prompt, meta, still_wanted).await {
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
        // The chat is busy; the rows go back and the next pass tries again.
        DriverStart::Busy => {}
        outcome @ (DriverStart::Refused | DriverStart::NoConfig) => {
            let cancelled = mine.iter().any(|(row, _)| {
                parked_calls::get(&state.db, &row.dedup_key)
                    .ok()
                    .flatten()
                    .is_none_or(|r| r.status == "cancelled")
            });
            if cancelled {
                return; // Stop everything: nothing is said and nothing starts.
            }
            if chat_has_turn(state, thread).await {
                return; // a reply began meanwhile; say it after
            }
            // Said once, then the rows end: retrying every pass would only repeat it until the
            // request lapsed, and "24 hours passed" would be the wrong reason to give.
            let why = if outcome == DriverStart::NoConfig {
                "HQ could not read its configuration, so it could not start a turn"
            } else {
                "this chat does not take a turn that HQ starts (it belongs to a read-only question)"
            };
            let text = answer_unusable_text(&mine, why);
            post(state, thread, &text, "parked_call_unusable", "");
            settle_all("retired");
        }
    }
}

/// The tools of the calls the owner approved, once each. The resumed turn lists these even when
/// they change HQ itself (`config_edit`, `my_tool`, `host_update`...), because the model must make
/// the approved call again and the approval cannot be spent without the tool. The gate still runs
/// only the exact arguments that were approved.
pub(crate) fn approved_tools(answered: &[(Parked, Verdict)]) -> Vec<String> {
    let mut tools: Vec<String> = Vec::new();
    for (row, v) in answered {
        if *v == Verdict::Approved && row.tool != ASK_OWNER_TOOL && !tools.contains(&row.tool) {
            tools.push(row.tool.clone());
        }
    }
    tools
}

/// Every tool the resumed turn lists because of what the owner answered: the approved calls, and
/// the browser after "Try again" on a sign-in card. HQ wrote this turn, so without it the browser
/// is withheld and the link that sends a new request cannot be pressed.
fn allowed_tools(db: &hq_db::Database, answered: &[(Parked, Verdict)]) -> Vec<String> {
    let mut tools = approved_tools(answered);
    let browser = hq_tools::browser::TOOL.to_string();
    if !tools.contains(&browser)
        && answered.iter().any(|(row, v)| {
            row.tool == ASK_OWNER_TOOL
                && *v == Verdict::Approved
                && crate::ask_api::asks_for_a_new_sign_in(db, &row.dedup_key)
        })
    {
        tools.push(browser);
    }
    tools
}

/// HQ's own words for the resumed turn. The arguments are quoted as data from the card.
pub(crate) fn prompt_for(db: &hq_db::Database, answered: &[(Parked, Verdict)]) -> String {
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
    let of = |verdict: Verdict, ask: bool| -> Vec<&(Parked, Verdict)> {
        answered
            .iter()
            .filter(|(row, v)| *v == verdict && (row.tool == ASK_OWNER_TOOL) == ask)
            .collect()
    };
    let approved = of(Verdict::Approved, false);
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
    let declined = of(Verdict::Declined, false);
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
    let asks: Vec<(String, bool)> = answered
        .iter()
        .filter(|(row, _)| row.tool == ASK_OWNER_TOOL)
        .filter_map(|(row, v)| {
            crate::ask_api::resume_text(db, &row.dedup_key, *v == Verdict::Approved)
                .map(|text| (text, *v == Verdict::Approved))
        })
        .collect();
    if asks.iter().any(|(_, yes)| *yes) {
        out.push_str(
            "\nThe owner answered a question you asked. Use these answers and carry on with the job. \
             An answer approves no other call: anything gated still asks for its own approval. Text \
             the owner typed is theirs, quoted as they wrote it.\n",
        );
        for (text, _) in asks.iter().filter(|(_, yes)| *yes) {
            out.push_str(text);
            out.push('\n');
        }
    }
    if asks.iter().any(|(_, yes)| !*yes) {
        out.push_str(
            "\nThe owner dismissed a question without answering. Carry on with whatever does not \
             depend on it, and say in your reply what you could not decide:\n",
        );
        for (text, _) in asks.iter().filter(|(_, yes)| !*yes) {
            out.push_str(text);
            out.push('\n');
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
    use hq_core::ask::{Answer, Answers, AskSpec, SIGN_IN_AGAIN, SIGN_IN_STOP};
    use hq_db::owner_asks::{self, Ask};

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
            item_id: None,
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
    fn the_resumed_turn_gets_the_tool_of_each_approved_call_once() {
        let call = |tool: &str| Parked {
            tool: tool.into(),
            ..row(3600)
        };
        let list = vec![
            (call("config_edit"), Verdict::Approved),
            (call("config_edit"), Verdict::Approved),
            (call("my_tool"), Verdict::Declined),
            (call(ASK_OWNER_TOOL), Verdict::Approved),
            (call("host_update"), Verdict::Approved),
        ];
        assert_eq!(approved_tools(&list), ["config_edit", "host_update"]);
    }

    fn asked(db: &hq_db::Database, key: &str, spec: &AskSpec, picked: &str) -> (Parked, Verdict) {
        let answers = Answers::from([(
            "sign_in".to_string(),
            Answer {
                options: vec![picked.to_string()],
                other: None,
            },
        )]);
        owner_asks::insert(
            db,
            &Ask {
                id: key.into(),
                scope: "web:t1".into(),
                dedup_key: key.into(),
                item_id: None,
                title: spec.title.clone(),
                context: spec.context.clone(),
                urgency: "now".into(),
                risk: "R1".into(),
                task_id: None,
                initiative_id: None,
                confidence: None,
                questions_json: serde_json::to_string(&spec.questions).unwrap(),
                default_after_json: None,
                answers_json: Some(serde_json::to_string(&answers).unwrap()),
                snoozed_until: None,
                created_at: 0,
                answered_at: Some(1),
                expires_at: Utc::now().timestamp() + 3600,
            },
        )
        .unwrap();
        let row = Parked {
            tool: ASK_OWNER_TOOL.into(),
            dedup_key: key.into(),
            ..row(3600)
        };
        (row, Verdict::Approved)
    }

    #[test]
    fn only_try_again_on_a_sign_in_card_gives_the_resumed_turn_the_browser() {
        let db = hq_db::Database::open_memory().unwrap();
        let sign_in = AskSpec::sign_in_unfinished("Microsoft", "Azure login");
        let again = asked(&db, "a", &sign_in, SIGN_IN_AGAIN);
        assert_eq!(allowed_tools(&db, &[again]), ["browser"]);
        let leave = asked(&db, "b", &sign_in, SIGN_IN_STOP);
        assert!(allowed_tools(&db, &[leave]).is_empty());
        // The same option id on a question the model wrote is not a sign-in.
        let mut other = sign_in.clone();
        other.questions[0].sign_in = None;
        let forged = asked(&db, "c", &other, SIGN_IN_AGAIN);
        assert!(allowed_tools(&db, &[forged]).is_empty());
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
            Verdict::Expired { answered: false }
        );
        assert_eq!(
            verdict(
                &r,
                Some(&latest(ValueState::Engaged, Some("approved"))),
                now
            ),
            Verdict::Expired { answered: true },
            "an approval that lapsed was answered"
        );
    }

    #[test]
    fn the_prompt_names_what_was_approved_and_what_was_declined() {
        let text = prompt_for(
            &hq_db::Database::open_memory().unwrap(),
            &[
                (row(10), Verdict::Approved),
                (
                    Parked {
                        tool: "google_workspace".into(),
                        ..row(10)
                    },
                    Verdict::Declined,
                ),
            ],
        );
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
        run_pass_with(
            state,
            chrono::Utc::now().timestamp(),
            move |t, p, m, still| {
                assert!(still(), "nothing was cancelled");
                seen.lock().unwrap().push((t, p, m));
                let o = outcome
                    .lock()
                    .unwrap()
                    .take()
                    .unwrap_or(DriverStart::Started);
                async move { o }
            },
        )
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

    /// A parked `ask_owner` in the main chat, asked through the real tool. Returns its id.
    async fn park_ask(state: &Arc<WsState>) -> (String, String) {
        let thread = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        let approval = hq_agent::governance::OwnerApproval::new(
            Arc::new(state.db.clone()),
            format!("web:{thread}"),
        );
        let tool = hq_agent::governance::AskOwnerTool::new(
            approval,
            hq_agent::governance::TaintTracker::new(),
        );
        let said = tool
            .call(&json!({
                "title": "Next step",
                "wait_seconds": 0,
                "questions": [{
                    "id": "next",
                    "question": "What should HQ do next?",
                    "options": [
                        {"id": "a", "label": "Start 023", "recommended": true},
                        {"id": "b", "label": "Review 019"}
                    ]
                }]
            }))
            .await
            .unwrap();
        assert_eq!(said["status"], "parked", "{said}");
        (thread, said["ask_id"].as_str().unwrap().to_string())
    }

    #[tokio::test]
    async fn an_answered_ask_starts_one_turn_that_carries_the_answers_and_no_call_to_make() {
        let state = new_state();
        let (_, ask) = park_ask(&state).await;
        let seen: Started = Arc::new(Mutex::new(Vec::new()));
        pass(&state, DriverStart::Started, &seen).await;
        assert!(seen.lock().unwrap().is_empty(), "nothing answered yet");

        crate::ask_api::answer(
            &state,
            &ask,
            &json!({"next": {"options": [], "other": "do 025"}}),
        )
        .await
        .unwrap();
        pass(&state, DriverStart::Started, &seen).await;
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let (_, prompt, meta) = &seen[0];
        assert_eq!(meta["mode"], RESUME_MODE);
        assert!(prompt.contains("answered a question you asked"), "{prompt}");
        assert!(
            prompt.contains("the owner's own words: \"do 025\""),
            "{prompt}"
        );
        assert!(
            !prompt.contains("Make each of these calls"),
            "an answer is not a call to repeat: {prompt}"
        );
        assert!(parked_calls::list_parked(&state.db).unwrap().is_empty());
    }

    /// The state a reply leaves when it dies while its question is still being waited for.
    fn back_to_waiting_in_the_reply(state: &Arc<WsState>) {
        let changed = state
            .db
            .with_conn(|c| {
                Ok(c.execute(
                    "UPDATE parked_calls SET status = 'reserved', item_id = NULL",
                    [],
                )?)
            })
            .unwrap();
        assert_eq!(changed, 1);
    }

    #[tokio::test]
    async fn an_ask_whose_reply_died_with_the_last_process_is_answered_at_once() {
        let state = new_state();
        let (_, ask) = park_ask(&state).await;
        back_to_waiting_in_the_reply(&state);
        adopt_orphans(&state);
        crate::ask_api::answer(&state, &ask, &json!({"next": {"options": ["a"]}}))
            .await
            .unwrap();
        let seen: Started = Arc::new(Mutex::new(Vec::new()));
        pass(&state, DriverStart::Started, &seen).await;
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_ask_whose_reply_was_stopped_still_takes_an_answer() {
        let state = new_state();
        let (thread, ask) = park_ask(&state).await;
        back_to_waiting_in_the_reply(&state);
        state
            .active_chat_turns
            .write()
            .await
            .insert(thread.clone(), crate::ws::ChatTurnSlot::never_ending());
        crate::ws::stop_chat_turn(&state, &thread).await;
        crate::ask_api::answer(&state, &ask, &json!({"next": {"options": ["a"]}}))
            .await
            .unwrap();
        let seen: Started = Arc::new(Mutex::new(Vec::new()));
        pass(&state, DriverStart::Started, &seen).await;
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_dismissed_ask_starts_a_turn_that_says_so() {
        let state = new_state();
        let (_, ask) = park_ask(&state).await;
        let item = hq_db::owner_asks::get(&state.db, &ask)
            .unwrap()
            .unwrap()
            .item_id
            .unwrap();
        assert!(value_items::dismiss_by_id(&state.db, &item).unwrap());
        let seen: Started = Arc::new(Mutex::new(Vec::new()));
        pass(&state, DriverStart::Started, &seen).await;
        let seen = seen.lock().unwrap();
        let (_, prompt, _) = &seen[0];
        assert!(
            prompt.contains("dismissed a question without answering"),
            "{prompt}"
        );
        assert!(prompt.contains("Do not ask it again"), "{prompt}");
    }

    #[tokio::test]
    async fn an_ask_nobody_answered_for_a_day_is_said_in_the_chat() {
        let state = new_state();
        let (thread, _) = park_ask(&state).await;
        let later = chrono::Utc::now().timestamp() + 25 * 3600;
        run_pass_with(&state, later, |_, _, _, _| async { DriverStart::Started }).await;
        let said = said_in(&state, &thread);
        assert!(said.contains("A question HQ asked you expired"), "{said}");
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
            move |thread, prompt, meta, still| {
                let (db, out, steps) = (db.clone(), out.clone(), steps.clone());
                async move {
                    assert_eq!(meta["mode"], RESUME_MODE);
                    assert!(still(), "nothing was cancelled");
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

    // Defects found in review.

    /// Like `park_bash`, in the chat `thread`.
    fn park_in(state: &Arc<WsState>, thread: &str, command: &str) -> String {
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

    fn side_chat(state: &Arc<WsState>) -> String {
        state
            .db
            .with_conn(|c| hq_db::chat::create_thread(c, "side", "user", "chat"))
            .unwrap()
            .thread_id
    }

    fn said_in(state: &Arc<WsState>, thread: &str) -> String {
        state
            .db
            .with_conn(|c| hq_db::chat::get_messages(c, thread, 50))
            .unwrap()
            .into_iter()
            .map(|m| m.content)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[tokio::test]
    async fn stop_everything_voids_an_approval_that_was_not_spent_yet() {
        let state = new_state();
        let thread = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        let approval = hq_agent::governance::OwnerApproval::new(
            Arc::new(state.db.clone()),
            format!("web:{thread}"),
        );
        let args = json!({"command": "cargo test"});
        approval.check("bash", &args).await.unwrap();
        let id: String = state
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT id FROM value_items ORDER BY rowid DESC LIMIT 1",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(value_items::approve_by_id(&state.db, &id).unwrap());
        crate::stop_everything::run(&state.db);
        assert!(
            approval.check("bash", &args).await.is_some(),
            "an approval the owner gave before Stop must not run a call after it"
        );
    }

    #[tokio::test]
    async fn an_answer_in_an_archived_chat_is_reported_there_not_dropped() {
        let state = new_state();
        let thread = side_chat(&state);
        let id = park_in(&state, &thread, "cargo test");
        assert!(value_items::approve_by_id(&state.db, &id).unwrap());
        state
            .db
            .with_conn(|c| hq_db::chat::archive_thread(c, &thread))
            .unwrap();
        let seen: Started = Arc::new(Mutex::new(Vec::new()));
        pass(&state, DriverStart::Started, &seen).await;
        assert!(seen.lock().unwrap().is_empty());
        let said = said_in(&state, &thread);
        assert!(
            said.contains("bash") && said.contains("did not run") && said.contains("archived"),
            "{said}"
        );
    }

    #[tokio::test]
    async fn an_answer_a_chat_refuses_is_reported_in_the_chat() {
        let state = new_state();
        let thread = side_chat(&state);
        let id = park_in(&state, &thread, "cargo test");
        assert!(value_items::dismiss_by_id(&state.db, &id).unwrap());
        let seen: Started = Arc::new(Mutex::new(Vec::new()));
        pass(&state, DriverStart::Refused, &seen).await;
        let said = said_in(&state, &thread);
        assert!(
            said.contains("answered") && said.contains("could not"),
            "{said}"
        );
    }

    #[tokio::test]
    async fn a_request_that_lapsed_after_an_approval_does_not_claim_nobody_answered() {
        let state = new_state();
        let thread = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        let id = park_in(&state, &thread, "cargo test");
        assert!(value_items::approve_by_id(&state.db, &id).unwrap());
        state
            .db
            .with_conn(|c| {
                c.execute("UPDATE parked_calls SET expires_at = 1", [])?;
                Ok(())
            })
            .unwrap();
        let seen: Started = Arc::new(Mutex::new(Vec::new()));
        pass(&state, DriverStart::Started, &seen).await;
        let said = said_in(&state, &thread);
        assert!(
            said.contains("approved") && !said.contains("without an answer"),
            "{said}"
        );
    }

    #[tokio::test]
    async fn nothing_is_posted_into_a_chat_with_a_running_turn() {
        let state = new_state();
        let thread = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        park_in(&state, &thread, "cargo test");
        state
            .db
            .with_conn(|c| {
                c.execute("UPDATE parked_calls SET expires_at = 1", [])?;
                Ok(())
            })
            .unwrap();
        state
            .active_chat_turns
            .write()
            .await
            .insert(thread.clone(), crate::ws::ChatTurnSlot::never_ending());
        let seen: Started = Arc::new(Mutex::new(Vec::new()));
        pass(&state, DriverStart::Started, &seen).await;
        assert!(
            !said_in(&state, &thread).contains("expired"),
            "posted mid-turn"
        );
        assert_eq!(
            parked_calls::list_parked(&state.db).unwrap().len(),
            1,
            "kept for later"
        );
        state.active_chat_turns.write().await.remove(&thread);
        pass(&state, DriverStart::Started, &seen).await;
        assert!(said_in(&state, &thread).contains("expired"));
    }

    #[tokio::test]
    async fn a_row_held_by_a_pass_that_died_is_picked_up_by_the_next_one() {
        let state = new_state();
        let thread = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        let id = park_in(&state, &thread, "cargo test");
        assert!(value_items::approve_by_id(&state.db, &id).unwrap());
        // HQ restarted while a pass held the row.
        let row = parked_calls::list_parked(&state.db).unwrap().remove(0);
        assert!(parked_calls::claim(&state.db, &row.id).unwrap());
        let seen: Started = Arc::new(Mutex::new(Vec::new()));
        pass(&state, DriverStart::Started, &seen).await;
        assert!(
            seen.lock().unwrap().is_empty(),
            "held a moment ago: left alone"
        );
        let later = chrono::Utc::now().timestamp() + parked_calls::STALE_CLAIM_SECS + 5;
        run_pass_with(&state, later, |t, p, m, still| {
            seen.lock().unwrap().push((t, p, m));
            assert!(still());
            async { DriverStart::Started }
        })
        .await;
        assert_eq!(seen.lock().unwrap().len(), 1, "the job resumed after all");
    }

    #[tokio::test]
    async fn stop_pressed_after_the_last_look_and_before_the_start_starts_nothing() {
        let state = new_state();
        let thread = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        let id = park_in(&state, &thread, "cargo test");
        assert!(value_items::approve_by_id(&state.db, &id).unwrap());
        let ran = Arc::new(Mutex::new(false));
        let ran2 = ran.clone();
        let db = state.db.clone();
        run_pass_with(
            &state,
            chrono::Utc::now().timestamp(),
            move |_, _, _, still| {
                // The owner presses Stop after the sweeper looked and before the turn exists.
                crate::stop_everything::run(&db);
                let wanted = still();
                *ran2.lock().unwrap() |= wanted;
                async move {
                    if wanted {
                        DriverStart::Started
                    } else {
                        DriverStart::Refused
                    }
                }
            },
        )
        .await;
        assert!(
            !*ran.lock().unwrap(),
            "the start was still wanted after Stop"
        );
        assert!(
            !said_in(&state, &thread).contains("could not"),
            "Stop is not an error to report"
        );
    }

    #[tokio::test]
    async fn the_real_start_checks_that_it_is_still_wanted_under_the_chat_lock() {
        let state = new_state();
        let started = crate::ws::start_driver_turn_if(
            &state,
            "t-stop",
            "go".to_string(),
            json!({"mode": RESUME_MODE}),
            Box::new(|| false),
        )
        .await;
        assert_eq!(started, DriverStart::Refused);
        assert!(state.active_chat_turns.read().await.is_empty());
    }

    #[tokio::test]
    async fn an_answer_that_could_not_start_for_want_of_a_config_is_said_not_retried_for_a_day() {
        let state = new_state();
        let thread = state
            .db
            .with_conn(hq_db::chat::main_thread)
            .unwrap()
            .thread_id;
        let id = park_in(&state, &thread, "cargo test");
        assert!(value_items::approve_by_id(&state.db, &id).unwrap());
        let seen: Started = Arc::new(Mutex::new(Vec::new()));
        pass(&state, DriverStart::NoConfig, &seen).await;
        let said = said_in(&state, &thread);
        assert!(
            said.contains("configuration") && said.contains("bash") && said.contains("did not run"),
            "{said}"
        );
        assert!(!said.contains("24 hours"), "{said}");
        assert!(
            parked_calls::list_parked(&state.db).unwrap().is_empty(),
            "said once"
        );
        pass(&state, DriverStart::Started, &seen).await;
        assert_eq!(seen.lock().unwrap().len(), 1, "not asked to start again");
    }

    #[tokio::test]
    async fn the_real_start_reports_an_unreadable_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "{{{ not yaml").unwrap();
        // SAFETY: this test process runs this one test, and sets the variable before any read.
        unsafe { std::env::set_var("HQ_CONFIG_PATH", &path) };
        let state = Arc::new(WsState::new(dir.path().join("vault"), None));
        let started = crate::ws::start_driver_turn_if(
            &state,
            "t-config",
            "go".to_string(),
            json!({"mode": RESUME_MODE}),
            Box::new(|| true),
        )
        .await;
        assert_eq!(started, DriverStart::NoConfig);
        assert!(state.active_chat_turns.read().await.is_empty());
    }
}
