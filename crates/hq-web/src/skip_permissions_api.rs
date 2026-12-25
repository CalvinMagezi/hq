//! Skip permissions, the owner's half (`docs/security/SKIP_PERMISSIONS.md`): one switch in the chat
//! header. While it is on HQ asks nothing on any computer or phone it can reach, except the short
//! list in `hq_tools::skip_permissions`. It stays on until the owner turns it off, or until the time
//! they chose.
//!
//! These routes sit behind the owner's web token and are the only way to turn it on: no tool, helper
//! or connector can (`crates/hq-tools/tests/skip_permissions_stays_with_the_owner.rs`).

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use hq_db::skip_permissions::{self as switch, EndWhy};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;

/// Shortest and longest timer. No timer at all is the usual way.
const MIN_MINUTES: i64 = 5;
const MAX_MINUTES: i64 = 7 * 24 * 60;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct OnBody {
    /// Turns itself off after this many minutes; left out, it stays on until turned off.
    #[serde(default)]
    pub minutes: Option<i64>,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Turns it on, or changes the timer of the stretch that is on. It takes the place of a walk-away
/// that is running: this one covers more.
pub(crate) fn begin(
    db: &hq_db::Database,
    body: &OnBody,
    now: i64,
) -> Result<switch::Row, ApiError> {
    let ends_at = match body.minutes {
        None => None,
        Some(m) if (MIN_MINUTES..=MAX_MINUTES).contains(&m) => Some(now + m * 60),
        Some(_) => {
            return Err(ApiError::bad_request(format!(
                "minutes is from {MIN_MINUTES} to {MAX_MINUTES}, or left out for no timer"
            )));
        }
    };
    let failed = |e: anyhow::Error| ApiError::Internal(e.to_string());
    let row = switch::turn_on(db, ends_at, now).map_err(failed)?;
    hq_db::charters::end_scope(
        db,
        hq_core::walk_away::SCOPE,
        hq_core::charter::EndWhy::Stopped,
        now,
    )
    .map_err(failed)?;
    Ok(row)
}

/// How long ago HQ may have asked for the switch to answer it. An older card is not what the owner
/// is looking at when they turn it on, so it stays for them.
const JUST_ASKED_MINUTES: i64 = 60;

/// Says yes to what HQ asked just before the owner turned the switch on, where the switch would let
/// the same call run: the step that waits goes on, as in Claude Code. What still waits with the
/// switch on stays. Returns the cards it answered.
pub(crate) fn answer_waiting(
    db: &hq_db::Database,
    vault: &std::path::Path,
) -> anyhow::Result<Vec<String>> {
    use crate::notifications_api::ENGAGEMENT_APPROVED;
    use hq_db::value_items::Answered;
    let since = chrono::Utc::now() - chrono::Duration::minutes(JUST_ASKED_MINUTES);
    let vault = vault.to_string_lossy();
    let mut answered = Vec::new();
    for call in hq_db::owner_approvals::waiting_since(db, since)? {
        if hq_tools::skip_permissions::passes_now(
            &call.tool,
            &call.args,
            call.tainted,
            Some(&vault),
        ) && matches!(
            hq_db::value_items::answer_by_id(db, &call.item_id, ENGAGEMENT_APPROVED)?,
            Answered::Recorded
        ) {
            answered.push(call.item_id);
        }
    }
    Ok(answered)
}

/// Lets the steps that waited go on now, and takes their cards off every screen.
fn let_go(state: &WsState) {
    let answered = match answer_waiting(&state.db, &state.vault_path) {
        Ok(ids) if ids.is_empty() => return,
        Ok(ids) => ids,
        Err(e) => {
            tracing::warn!(error = %e, "skip permissions: answering what waited failed");
            return;
        }
    };
    tracing::info!(
        cards = answered.len(),
        "skip permissions: answered what waited"
    );
    hq_agent::governance::ring_answer_bell();
    crate::owner_resume::look_now();
    for id in answered {
        state.broadcast(
            &json!({
                "type": "notification:resolved",
                "id": format!("val_{id}"),
                "action": "approve",
                "new_state": crate::notifications_api::ENGAGEMENT_APPROVED,
            })
            .to_string(),
        );
    }
}

/// What the header and the sheet read.
pub(crate) fn status_json(db: &hq_db::Database, now: i64) -> Value {
    let still_waits = hq_tools::skip_permissions::still_waits();
    let limits = json!({ "min": MIN_MINUTES, "max": MAX_MINUTES });
    let Some(row) = switch::active(db, now).ok().flatten() else {
        return json!({ "active": false, "minutes": limits, "still_waits": still_waits });
    };
    let (ran, held, refused) = switch::counts(db, row.started_at).unwrap_or_default();
    json!({
        "active": true,
        "started_at": row.started_at,
        "ends_at": row.ends_at,
        "ran": ran,
        "held": held,
        "refused": refused,
        "minutes": limits,
        "still_waits": still_waits,
    })
}

fn announce(state: &WsState) {
    state.announce_change("skip_permissions");
    state.announce_change("walk_away");
    crate::notifications_api::announce_inbox(state);
}

/// `GET /api/skip-permissions`
pub(crate) async fn status_handler(State(state): State<Arc<WsState>>) -> Response {
    Json(status_json(&state.db, now())).into_response()
}

/// `POST /api/skip-permissions` `{minutes?}`
pub(crate) async fn on_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<OnBody>,
) -> Response {
    let now = now();
    match begin(&state.db, &body, now) {
        Ok(row) => {
            tracing::warn!(id = %row.id, minutes = ?body.minutes, "skip permissions: the owner turned it on");
            let_go(&state);
            announce(&state);
            Json(status_json(&state.db, now)).into_response()
        }
        Err(e) => e.into_response(),
    }
}

/// `POST /api/skip-permissions/off`: holds from the next call on.
pub(crate) async fn off_handler(State(state): State<Arc<WsState>>) -> Response {
    let now = now();
    match switch::turn_off(&state.db, EndWhy::Off, now) {
        Ok(was_on) => {
            if was_on {
                tracing::warn!("skip permissions: the owner turned it off");
            }
            announce(&state);
            Json(status_json(&state.db, now)).into_response()
        }
        Err(e) => ApiError::Internal(e.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::Database;

    #[test]
    fn it_stays_on_with_no_timer_and_a_timer_ends_it() {
        let db = Database::open_memory().unwrap();
        let at = 1_000_000;
        assert_eq!(status_json(&db, at)["active"], false);
        begin(&db, &OnBody::default(), at).unwrap();
        let on = status_json(&db, at + 90 * 24 * 3600);
        assert_eq!(on["active"], true);
        assert!(on["ends_at"].is_null());
        let timed = OnBody { minutes: Some(60) };
        begin(&db, &timed, at + 10).unwrap();
        assert_eq!(status_json(&db, at + 3_600)["started_at"], at);
        assert_eq!(status_json(&db, at + 3_610)["active"], false);
    }

    #[test]
    fn a_timer_of_no_length_or_of_a_month_is_refused_and_changes_nothing() {
        let db = Database::open_memory().unwrap();
        for m in [0, 4, -1, 31 * 24 * 60, i64::MAX] {
            assert!(
                begin(&db, &OnBody { minutes: Some(m) }, 1_000).is_err(),
                "{m}"
            );
        }
        assert!(!switch::is_on(&db, 1_000));
    }

    #[test]
    fn it_takes_the_place_of_a_walk_away_and_says_what_still_waits() {
        let db = Database::open_memory().unwrap();
        let at = now();
        let away = crate::walk_away_api::StartBody {
            minutes: 60,
            note: None,
        };
        crate::walk_away_api::begin(&db, &Default::default(), &away, at).unwrap();
        begin(&db, &OnBody::default(), at).unwrap();
        assert!(!hq_db::charters::walking_away(&db, at));
        let still = status_json(&db, at)["still_waits"]
            .as_array()
            .unwrap()
            .len();
        assert!(still > 0);
    }

    #[test]
    fn what_it_holds_does_not_ring_but_a_question_does() {
        use hq_core::types::{ValueItem, ValueKind};
        let db = Database::open_memory().unwrap();
        let at = now();
        let card = |source: &str, title: &str| {
            let item = ValueItem::new(source, ValueKind::ActionNeeded, title, "b").owner_only(true);
            hq_db::value_items::insert(&db, &item).unwrap();
            item
        };
        let approval = card(hq_db::owner_approvals::SOURCE, "Send this mail?");
        assert!(!crate::web_push::skip_permissions_holds(&db, &approval));
        begin(&db, &OnBody::default(), at - 5).unwrap();
        let question = card("owner-ask", "Which colour?");
        assert!(crate::web_push::skip_permissions_holds(&db, &approval));
        assert!(!crate::web_push::skip_permissions_holds(&db, &question));
        let held = || {
            let res = crate::notifications_api::aggregate_notifications(
                &db,
                Some("pending"),
                None,
                50,
                false,
            )
            .unwrap();
            let mut held: Vec<_> = crate::quiet_hold::held(res, &db, None)
                .notifications
                .into_iter()
                .map(|n| (n.title, n.held))
                .collect();
            held.sort();
            held
        };
        let expected = [
            ("Send this mail?".to_string(), true),
            ("Which colour?".to_string(), false),
        ];
        assert_eq!(held(), expected);
        // Turning it off does not make the held ones ring late.
        switch::turn_off(&db, EndWhy::Off, now() + 1).unwrap();
        assert_eq!(held(), expected);
    }

    #[test]
    fn turning_it_on_answers_what_was_just_asked_and_leaves_the_rest() {
        use hq_core::types::{ValueItem, ValueKind};
        let db = Database::open_memory().unwrap();
        let ask = |tool: &str, args: Value, minutes_ago: i64| {
            let mut item = ValueItem::new(
                hq_db::owner_approvals::SOURCE,
                ValueKind::ActionNeeded,
                "t",
                "b",
            )
            .with_dedup_key(format!("owner-approval:web:t1:{tool}:{args}"))
            .owner_only(true);
            item.created_at = chrono::Utc::now() - chrono::Duration::minutes(minutes_ago);
            hq_db::value_items::insert(&db, &item).unwrap();
            hq_db::owner_approvals::record(&db, &item.id, tool, &args).unwrap();
            item
        };
        let run =
            |argv: &[&str]| json!({"host": "laptop", "cwd": "/Users/alice/code/app", "argv": argv});
        let look = ask("host_run", run(&["git", "rev-parse", "HEAD"]), 3);
        let old = ask("host_run", run(&["git", "status"]), 90);
        let mail = ask(
            "google_workspace",
            json!({"command": "gmail +send --to a@example.com"}),
            1,
        );
        begin(&db, &OnBody::default(), now()).unwrap();
        let vault = std::path::Path::new("/vault");
        assert_eq!(answer_waiting(&db, vault).unwrap(), vec![look.id.clone()]);
        let yes = |item: &ValueItem| {
            hq_db::value_items::is_signed_approval(&db, item.dedup_key.as_deref().unwrap()).unwrap()
        };
        assert!(yes(&look) && !yes(&old) && !yes(&mail));
        assert!(answer_waiting(&db, vault).unwrap().is_empty());
    }
}
