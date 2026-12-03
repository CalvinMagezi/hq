//! `GET /api/suggestions/now`: at most two things HQ could say while the chat is idle, from what
//! is pending (tasks due or overdue, things waiting on the owner, what an older chat left open),
//! and `POST /api/suggestions/now/answer` for what the owner did with one. Ranked on the device
//! by `hq_tools::capabilities::now`; no model decides or is told. What was shown and answered is
//! adoption data and stays in `offer_log` (`docs/security/ADOPTION_DATA.md`).

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::response::IntoResponse;
use chrono::{DateTime, Duration, Utc};
use hq_agent::fold::open_matters;
use hq_db::Database;
use hq_db::now_suggestions::{self, NowAnswer};
use hq_tools::capabilities::now::{
    self, BackupGap, Due, KINDS, Matter, Signals, Suggestion, Waiting,
};
use serde::Deserialize;
use serde_json::json;

use crate::WsState;
use crate::error::ApiError;

/// Tasks read for the ranker. Only the top of each list matters.
const TASKS_READ: usize = 10;
/// How far back an overdue task still counts.
const OVERDUE_DAYS: i64 = 14;

fn matters_of(db: &Database) -> Vec<Matter> {
    db.with_conn(hq_db::thread_folds::owner_active)
        .map(|blocks| open_matters::collect(&blocks))
        .unwrap_or_default()
        .into_iter()
        .map(|m| Matter {
            text: m.text,
            message_ref: m.message_ref,
            as_of: m.as_of,
        })
        .collect()
}

fn signals(db: &Database, at: DateTime<Utc>, backup: Option<BackupGap>) -> anyhow::Result<Signals> {
    let (hour, today) = hq_db::owner_prefs::wall_clock(db, at);
    let (due, waiting) = db.with_conn(|c| {
        Ok((
            hq_db::tasks::owner_due(
                c,
                today - Duration::days(OVERDUE_DAYS),
                today + Duration::days(1),
                TASKS_READ,
            )?,
            hq_db::tasks::waiting_on_owner(c, TASKS_READ)?,
        ))
    })?;
    Ok(Signals {
        hour,
        today,
        due: due
            .into_iter()
            .map(|t| Due {
                id: t.id,
                title: t.title,
                due: t.due,
            })
            .collect(),
        waiting: waiting
            .into_iter()
            .map(|t| Waiting {
                id: t.id,
                title: t.title,
            })
            .collect(),
        matters: matters_of(db),
        backup,
    })
}

/// The suggestions for `at`, with each one noted as shown today. A failure to read means none.
fn suggestions_now(db: &Database, at: DateTime<Utc>, backup: Option<BackupGap>) -> Vec<Suggestion> {
    let run = || -> anyhow::Result<Vec<Suggestion>> {
        let s = signals(db, at, backup)?;
        let now = at.timestamp();
        let (blocked, muted) = db.with_conn(|c| {
            Ok((
                now_suggestions::blocked(c, now)?,
                hq_db::offers::muted(c, now)?,
            ))
        })?;
        let picked = now::rank(&s, &blocked, &muted);
        let day = s.today.to_string();
        db.with_conn(|c| {
            for x in &picked {
                now_suggestions::record_shown(c, &x.key, x.kind, &day, now)?;
            }
            Ok(())
        })?;
        Ok(picked)
    };
    run()
        .inspect_err(|e| tracing::warn!("now suggestions: could not read what is pending: {e}"))
        .unwrap_or_default()
}

/// The gap in the backups, or none when a recent one exists. Reads the backup folder only.
fn backup_gap(config: Option<&hq_core::config::HqConfig>) -> Option<BackupGap> {
    let b = &config?.backup;
    let health =
        hq_backup::health::assess(b.enabled, b.dir.as_deref(), std::time::SystemTime::now());
    Some(BackupGap {
        label: health.short()?,
        said: health.problem()?,
    })
}

pub(crate) async fn now_handler(
    State(state): State<Arc<WsState>>,
) -> Result<impl IntoResponse, ApiError> {
    let db = state.db.clone();
    let config = state.hq_config.clone();
    let picked = tokio::task::spawn_blocking(move || {
        suggestions_now(&db, Utc::now(), backup_gap(config.as_deref()))
    })
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(json!({ "suggestions": picked })))
}

#[derive(Deserialize)]
pub(crate) struct AnswerBody {
    key: String,
    kind: String,
    /// `tapped`, `dismissed`, or `done` for an open matter that is finished.
    answer: String,
}

pub(crate) async fn answer_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<AnswerBody>,
) -> Result<impl IntoResponse, ApiError> {
    let Some(answer) = NowAnswer::parse(&body.answer) else {
        return Err(ApiError::bad_request("answer is tapped, dismissed or done"));
    };
    if answer == NowAnswer::Done && body.kind != now::KIND_MATTER {
        return Err(ApiError::bad_request("only an open matter can be done"));
    }
    if !KINDS.contains(&body.kind.as_str()) {
        return Err(ApiError::bad_request("kind is not a kind of suggestion"));
    }
    // A key is a task id or a message ref; anything longer or odder is not one of ours.
    if body.key.is_empty() || body.key.len() > 200 || body.key.chars().any(char::is_control) {
        return Err(ApiError::bad_request("key is not a suggestion's key"));
    }
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let at = Utc::now();
        let (_, today) = hq_db::owner_prefs::wall_clock(&db, at);
        db.with_conn(|c| {
            now_suggestions::answer(
                c,
                &body.key,
                &body.kind,
                &today.to_string(),
                answer,
                at.timestamp(),
            )
        })
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::internal)?;
    Ok(Json(json!({ "ok": true })))
}

/// The kinds of suggestion the offers routes (Never show, Fewer like this) accept.
pub(crate) fn is_kind(t: &str) -> bool {
    KINDS.contains(&t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use hq_db::tasks::{NewTask, create_task};

    fn state() -> (tempfile::TempDir, Arc<WsState>) {
        let dir = tempfile::tempdir().unwrap();
        let state = Arc::new(WsState::new(dir.path().to_path_buf(), None));
        hq_db::owner_prefs::set(
            &state.db,
            hq_db::owner_prefs::OWNER_TIMEZONE,
            "Africa/Kampala",
        )
        .unwrap();
        (dir, state)
    }

    /// 09:00 in Kampala on Thursday 3 December 2026.
    fn morning() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 3, 6, 0, 0).unwrap()
    }

    fn add_task(db: &Database, id: &str, title: &str, due: &str) {
        db.with_conn(|c| {
            create_initiative_once(c);
            create_task(
                c,
                id,
                "in-1",
                &NewTask {
                    title,
                    due_date: Some(due),
                    assignees: &["owner".to_string()],
                    created_by: "test",
                    ..Default::default()
                },
            )
        })
        .unwrap();
    }

    fn create_initiative_once(c: &rusqlite::Connection) {
        let _ = hq_db::tasks::create_initiative(
            c, "in-1", "personal", None, "Agent HQ", "agent-hq", "AGENT-HQ",
        );
    }

    fn backup_config(enabled: bool, dir: Option<&std::path::Path>) -> hq_core::config::HqConfig {
        let mut config = hq_core::config::HqConfig::default();
        config.backup.enabled = enabled;
        config.backup.dir = dir.map(std::path::Path::to_path_buf);
        config
    }

    #[test]
    fn no_backup_set_up_shows_in_the_strip_once_noted_and_a_fresh_one_does_not() {
        let (_dir, state) = state();
        let none = backup_gap(Some(&backup_config(false, None)));
        let picked = suggestions_now(&state.db, morning(), none.clone());
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].kind, now::KIND_BACKUP);
        assert_eq!(picked[0].label, "No backup is set up");
        assert!(picked[0].why.starts_with("No backup is set up."));
        // A dismissal keeps it away for the rest of that week.
        state
            .db
            .with_conn(|c| {
                now_suggestions::answer(
                    c,
                    &picked[0].key,
                    picked[0].kind,
                    "2026-12-03",
                    NowAnswer::Dismissed,
                    morning().timestamp(),
                )
            })
            .unwrap();
        assert!(suggestions_now(&state.db, morning(), none).is_empty());

        let backups = tempfile::tempdir().unwrap();
        std::fs::write(
            backups.path().join("hq-backup-20261203T060000Z.hqbak"),
            b"x",
        )
        .unwrap();
        assert!(backup_gap(Some(&backup_config(true, Some(backups.path())))).is_none());
        // Without a config there is nothing to judge.
        assert!(backup_gap(None).is_none());
    }

    #[test]
    fn an_empty_backup_folder_with_backups_on_says_none_has_been_written() {
        let backups = tempfile::tempdir().unwrap();
        let gap = backup_gap(Some(&backup_config(true, Some(backups.path())))).unwrap();
        assert_eq!(gap.label, "No backup written yet");
    }

    #[test]
    fn an_idle_instance_with_nothing_pending_says_nothing() {
        let (_dir, state) = state();
        assert!(suggestions_now(&state.db, morning(), None).is_empty());
    }

    #[test]
    fn a_due_task_is_suggested_once_noted_and_then_stays_away_after_a_dismissal() {
        let (_dir, state) = state();
        add_task(&state.db, "t1", "Pay rent", "2026-12-03");
        let first = suggestions_now(&state.db, morning(), None);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].label, "Due today: Pay rent");
        // Asking again the same day shows it again and records nothing more.
        assert_eq!(suggestions_now(&state.db, morning(), None).len(), 1);
        let rows: i64 = state
            .db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM offer_log", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(rows, 1);
        state
            .db
            .with_conn(|c| {
                now_suggestions::answer(
                    c,
                    &first[0].key,
                    first[0].kind,
                    "2026-12-03",
                    NowAnswer::Dismissed,
                    morning().timestamp(),
                )
            })
            .unwrap();
        assert!(suggestions_now(&state.db, morning(), None).is_empty());
    }

    #[test]
    fn a_hidden_kind_is_not_suggested_and_a_suggestion_does_not_use_up_offer_pacing() {
        let (_dir, state) = state();
        add_task(&state.db, "t1", "Pay rent", "2026-12-03");
        suggestions_now(&state.db, morning(), None);
        let shown = state
            .db
            .with_conn(|c| hq_db::offers::shown_since(c, 0))
            .unwrap();
        assert_eq!(shown, 0, "a suggestion is not an offer under a reply");
        let now = morning().timestamp();
        state
            .db
            .with_conn(|c| hq_db::offers::set_never(c, now::KIND_DUE, now))
            .unwrap();
        assert!(suggestions_now(&state.db, morning(), None).is_empty());
    }

    #[tokio::test]
    async fn done_closes_an_open_matter_for_good_and_only_a_matter() {
        let (_dir, state) = state();
        let body = |kind: &str| AnswerBody {
            key: "matter:m:aaaa1111".into(),
            kind: kind.into(),
            answer: "done".into(),
        };
        assert!(
            answer_handler(State(state.clone()), Json(body(now::KIND_DUE)))
                .await
                .is_err(),
            "a due task is finished in Tasks, not here"
        );
        answer_handler(State(state.clone()), Json(body(now::KIND_MATTER)))
            .await
            .unwrap();
        let done = state
            .db
            .with_conn(hq_db::now_suggestions::done_matters)
            .unwrap();
        assert!(done.contains("matter:m:aaaa1111"));
    }

    #[tokio::test]
    async fn the_answer_route_takes_only_our_kinds_and_answers() {
        let (_dir, state) = state();
        let body = |kind: &str, answer: &str, key: &str| AnswerBody {
            key: key.into(),
            kind: kind.into(),
            answer: answer.into(),
        };
        assert!(
            answer_handler(
                State(state.clone()),
                Json(body("dated_todo", "tapped", "due:t1"))
            )
            .await
            .is_err()
        );
        assert!(
            answer_handler(
                State(state.clone()),
                Json(body(now::KIND_DUE, "yes", "due:t1"))
            )
            .await
            .is_err()
        );
        assert!(
            answer_handler(
                State(state.clone()),
                Json(body(now::KIND_DUE, "tapped", ""))
            )
            .await
            .is_err()
        );
        answer_handler(
            State(state.clone()),
            Json(body(now::KIND_DUE, "tapped", "due:t1")),
        )
        .await
        .unwrap();
        let answered: i64 = state
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM offer_log WHERE answer = 'yes' AND message_id LIKE 'now:due:t1:%'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(answered, 1);
    }
}
