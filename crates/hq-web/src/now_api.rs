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
use hq_db::harness_sessions_registry::settle;
use hq_db::now_suggestions::{self, NowAnswer};
use hq_db::topics::{quiet, store as topic_store, summary, trust};
use hq_tools::capabilities::now::{
    self, BackupGap, Due, FinishedHelper, KINDS, Matter, QuietTopic, ReviewQueue, Signals,
    Suggestion, Waiting,
};
use serde::Deserialize;
use serde_json::json;

use crate::WsState;
use crate::error::ApiError;

/// Tasks read for the ranker. Only the top of each list matters.
const TASKS_READ: usize = 10;
/// Finished helpers read for the ranker.
const HELPERS_READ: usize = 5;
/// How far back an overdue task still counts.
const OVERDUE_DAYS: i64 = 14;
/// Quiet topics read for the ranker, before the ones a model may not be told are dropped.
const TOPICS_READ: usize = 5;

/// Quiet topics whose name may reach a model: a tap sends the name back as the owner's own words,
/// so a name that came from outside text (`hq_db::topics::trust`) is never offered. None while
/// topics are off.
fn quiet_topics_of(db: &Database, at: DateTime<Utc>, topics_on: bool) -> Vec<QuietTopic> {
    if !topics_on {
        return Vec::new();
    }
    db.with_conn(|c| {
        let mut out = Vec::new();
        for q in quiet::quiet_topics(c, at, TOPICS_READ)? {
            let Some(row) = topic_store::get(c, &q.id)? else {
                continue;
            };
            if trust::model_name(c, &row)?.is_some() {
                // Only a summary that still matches the topic and came from the owner's words.
                let line = summary::valid(c, &q.id)?
                    .filter(|s| !s.tainted)
                    .map(|s| s.line)
                    .filter(|l| !l.trim().is_empty());
                out.push(QuietTopic {
                    id: q.id,
                    name: q.name,
                    quiet_days: q.quiet_days,
                    line,
                });
            }
        }
        Ok(out)
    })
    .inspect_err(|e| tracing::warn!("now suggestions: could not read quiet topics: {e}"))
    .unwrap_or_default()
}

/// Helpers that finished with nobody having decided on them.
fn helpers_of(db: &Database) -> Vec<FinishedHelper> {
    db.with_conn(|c| settle::awaiting_decision(c, HELPERS_READ))
        .inspect_err(|e| tracing::warn!("now suggestions: could not read finished helpers: {e}"))
        .unwrap_or_default()
        .into_iter()
        .map(|h| FinishedHelper {
            id: h.id,
            label: h.label,
            summary: h.summary,
        })
        .collect()
}

/// The review queue and what its newest plan found would pass. A failure to read means no card.
fn review_of(db: &Database) -> Option<ReviewQueue> {
    let q = db
        .with_conn(hq_db::tasks::review_queue)
        .inspect_err(|e| tracing::warn!("now suggestions: could not read the review queue: {e}"))
        .ok()?;
    Some(ReviewQueue {
        waiting: q.waiting,
        would_pass: q.would_pass,
    })
}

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

fn signals(
    db: &Database,
    at: DateTime<Utc>,
    backup: Option<BackupGap>,
    topics_on: bool,
) -> anyhow::Result<Signals> {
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
        helpers: helpers_of(db),
        topics: quiet_topics_of(db, at, topics_on),
        matters: matters_of(db),
        backup,
        review: review_of(db),
    })
}

/// The suggestions for `at`, with each one noted as shown today. A failure to read means none.
fn suggestions_now(
    db: &Database,
    at: DateTime<Utc>,
    backup: Option<BackupGap>,
    topics_on: bool,
) -> Vec<Suggestion> {
    let run = || -> anyhow::Result<Vec<Suggestion>> {
        let s = signals(db, at, backup, topics_on)?;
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
    let topics_on = crate::topics_api::enabled(&state);
    let picked = tokio::task::spawn_blocking(move || {
        suggestions_now(&db, Utc::now(), backup_gap(config.as_deref()), topics_on)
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
    crate::owner_seen::note(&state, "answer", hq_db::owner_presence::KIND_ANSWER);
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
            )?;
            // Picking a quiet topic up is activity in it, so it is not offered again for being quiet.
            if answer == NowAnswer::Tapped
                && body.kind == now::KIND_TOPIC
                && let Some(id) = body.key.strip_prefix(now::TOPIC_KEY_PREFIX)
            {
                quiet::touch(c, id, at)?;
            }
            Ok(())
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
    use serde_json::json;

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
        let picked = suggestions_now(&state.db, morning(), none.clone(), false);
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
        assert!(suggestions_now(&state.db, morning(), none, false).is_empty());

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

    fn in_review(db: &Database, id: &str) {
        db.with_conn(|c| {
            hq_db::tasks::update_task(
                c,
                id,
                &hq_db::tasks::TaskPatch {
                    status: Some(hq_db::tasks::STATUS_READY_FOR_REVIEW.to_string()),
                    ..Default::default()
                },
                None,
            )
        })
        .unwrap();
    }

    #[test]
    fn a_long_review_queue_shows_as_one_card_with_the_plan_count_and_dismisses_for_the_week() {
        let (_dir, state) = state();
        let agent = ["claude".to_string()];
        db_tasks(&state.db, &agent, 6);
        let picked = suggestions_now(&state.db, morning(), None, false);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].kind, now::KIND_REVIEW);
        assert_eq!(picked[0].label, "6 tasks wait for review");
        // A plan that found two would pass makes the card say so.
        let cfg = hq_core::config::VerificationConfig::default();
        let sweep = state
            .db
            .with_conn(|c| hq_db::tasks::plan_sweep_items(c, &hq_db::tasks::SweepScope::All, &cfg))
            .unwrap();
        state
            .db
            .with_conn(|c| {
                for id in ["r0", "r1"] {
                    hq_db::tasks::plan_item(
                        c,
                        &sweep.id,
                        id,
                        hq_db::tasks::BUCKET_PASSED,
                        "merged",
                        &json!({}),
                    )?;
                }
                Ok(())
            })
            .unwrap();
        let picked = suggestions_now(&state.db, morning(), None, false);
        assert_eq!(picked[0].label, "6 to review, 2 would pass");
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
        assert!(suggestions_now(&state.db, morning(), None, false).is_empty());
    }

    fn db_tasks(db: &Database, assignees: &[String], n: usize) {
        db.with_conn(|c| {
            create_initiative_once(c);
            Ok(())
        })
        .unwrap();
        for i in 0..n {
            let id = format!("r{i}");
            db.with_conn(|c| {
                create_task(
                    c,
                    &id,
                    "in-1",
                    &NewTask {
                        title: &id,
                        assignees,
                        created_by: "test",
                        ..Default::default()
                    },
                )
            })
            .unwrap();
            in_review(db, &id);
        }
    }

    #[test]
    fn an_idle_instance_with_nothing_pending_says_nothing() {
        let (_dir, state) = state();
        assert!(suggestions_now(&state.db, morning(), None, false).is_empty());
    }

    #[test]
    fn a_due_task_is_suggested_once_noted_and_then_stays_away_after_a_dismissal() {
        let (_dir, state) = state();
        add_task(&state.db, "t1", "Pay rent", "2026-12-03");
        let first = suggestions_now(&state.db, morning(), None, false);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].label, "Due today: Pay rent");
        // Asking again the same day shows it again and records nothing more.
        assert_eq!(suggestions_now(&state.db, morning(), None, false).len(), 1);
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
        assert!(suggestions_now(&state.db, morning(), None, false).is_empty());
    }

    #[test]
    fn a_hidden_kind_is_not_suggested_and_a_suggestion_does_not_use_up_offer_pacing() {
        let (_dir, state) = state();
        add_task(&state.db, "t1", "Pay rent", "2026-12-03");
        suggestions_now(&state.db, morning(), None, false);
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
        assert!(suggestions_now(&state.db, morning(), None, false).is_empty());
    }

    /// A topic of the main chat with four messages, last active on 28 November.
    fn quiet_topic(db: &Database, name: &str, source: topic_store::NameSource) -> String {
        db.with_conn(|c| {
            let thread = hq_db::chat::main_thread(c)?.thread_id;
            let topic = topic_store::create(c, &thread, name, source, None)?;
            for i in 0..4 {
                let m = hq_db::chat::add_message(c, &thread, "user", &format!("note {i}"))?;
                c.execute(
                    "INSERT INTO topic_messages (message_id, thread_id, topic_id, source, assigned_at)
                     VALUES (?1, ?2, ?3, 'owner', '2026-11-28T09:00:00+00:00')",
                    rusqlite::params![m.message_id, thread, topic.id],
                )?;
            }
            c.execute(
                "UPDATE topics SET last_activity_at = '2026-11-28T09:00:00+00:00' WHERE id = ?1",
                rusqlite::params![topic.id],
            )?;
            Ok(topic.id)
        })
        .unwrap()
    }

    #[test]
    fn a_quiet_topic_shows_only_with_topics_on() {
        let (_dir, state) = state();
        let id = quiet_topic(&state.db, "Fees page", topic_store::NameSource::Owner);
        quiet_topic(&state.db, "Guessed name", topic_store::NameSource::Hq);
        assert!(suggestions_now(&state.db, morning(), None, false).is_empty());
        let picked = suggestions_now(&state.db, morning(), None, true);
        // One quiet topic at a time; an HQ-made name may be the one picked.
        assert_eq!(picked.len(), 1, "{picked:?}");
        assert_eq!(picked[0].kind, now::KIND_TOPIC);
        assert!(
            picked[0].key == format!("topic:{id}") || picked[0].label == "Pick up: Guessed name",
            "{picked:?}"
        );
    }

    #[test]
    fn a_quiet_topic_carries_its_summary_line_only_while_valid_and_untainted() {
        let (_dir, state) = state();
        let id = quiet_topic(&state.db, "Fees page", topic_store::NameSource::Owner);
        let save = |tainted: bool| {
            state
                .db
                .with_conn(|c| {
                    let last: String = c.query_row(
                        "SELECT message_id FROM topic_messages WHERE topic_id = ?1
                          ORDER BY assigned_at DESC, rowid DESC LIMIT 1",
                        [&id],
                        |r| r.get(0),
                    )?;
                    summary::save(
                        c,
                        &id,
                        "long",
                        "Drafted; price list open.",
                        &last,
                        tainted,
                        "m",
                    )
                })
                .unwrap();
        };
        assert_eq!(
            suggestions_now(&state.db, morning(), None, true)[0].why,
            "Quiet for 4 days, with work still open"
        );
        save(false);
        let picked = suggestions_now(&state.db, morning(), None, true);
        assert_eq!(picked[0].why, "Quiet for 4 days. Drafted; price list open.");
        save(true);
        assert_eq!(
            suggestions_now(&state.db, morning(), None, true)[0].why,
            "Quiet for 4 days, with work still open"
        );
    }

    #[test]
    fn a_finished_helper_nobody_decided_on_comes_up_and_leaves_when_dismissed() {
        let (_dir, state) = state();
        state
            .db
            .with_conn(|c| {
                use hq_db::harness_sessions_registry as reg;
                reg::insert(
                    c,
                    &reg::NewSession {
                        id: "hs-a",
                        harness: "agy",
                        label: "critique",
                        cwd: "/tmp",
                        mission_id: None,
                        placement: reg::Placement {
                            host: "local",
                            agent_name: "hs-a",
                            workspace_id: "w",
                            pane_id: "w:p",
                        },
                        purpose: None,
                    },
                )?;
                reg::set_owner(c, "hs-a", Some("thread-1"))?;
                c.execute(
                    "UPDATE harness_sessions SET drive = 1, last_agent_status = 'done',
                            settle_since = datetime('now'), settle_escalated_at = datetime('now')
                      WHERE id = 'hs-a'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        let picked = suggestions_now(&state.db, morning(), None, false);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].kind, now::KIND_HELPER);
        assert_eq!(picked[0].label, "Helper done: critique");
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
        assert!(suggestions_now(&state.db, morning(), None, false).is_empty());
    }

    #[tokio::test]
    async fn tapping_a_topic_suggestion_picks_the_topic_up_so_it_is_not_offered_again() {
        let (_dir, state) = state();
        let id = quiet_topic(&state.db, "Fees page", topic_store::NameSource::Owner);
        let key = format!("topic:{id}");
        answer_handler(
            State(state.clone()),
            Json(AnswerBody {
                key: key.clone(),
                kind: now::KIND_TOPIC.into(),
                answer: "dismissed".into(),
            }),
        )
        .await
        .unwrap();
        let last = |db: &Database| -> String {
            db.with_conn(|c| {
                Ok(c.query_row(
                    "SELECT last_activity_at FROM topics WHERE id = ?1",
                    [&id],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
        };
        assert_eq!(
            last(&state.db),
            "2026-11-28T09:00:00+00:00",
            "a dismissal is not activity"
        );
        answer_handler(
            State(state.clone()),
            Json(AnswerBody {
                key,
                kind: now::KIND_TOPIC.into(),
                answer: "tapped".into(),
            }),
        )
        .await
        .unwrap();
        assert!(
            last(&state.db).as_str() > "2026-11-28T09:00:00+00:00",
            "{}",
            last(&state.db)
        );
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
