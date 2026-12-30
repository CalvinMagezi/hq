//! The daily briefs, the part that reads the device: facts in, a stored brief and one inbox item
//! out. The decisions are pure and live in `hq_core::briefs`; the rows are `hq_db::briefs`.
//! Design: `docs/architecture/daily-briefs-2026-12-18.md`.
//!
//! No model, no network, no message text. Every read is capped, and a part that cannot be read is
//! left out, never guessed.

pub mod asks;

use anyhow::Result;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use hq_core::brief_words::{LaneRoom, RoomPace, RoomWindow};
use hq_core::briefs::{
    self, BRIEF_SOURCE, CharterRef, CiRef, Context, DueRef, GoalNews, GoalNote, HelperCounts,
    HelperRef, LaneLine, LaneWhat, NOTICE_SOURCE, Plan, Pre, Rule, STALE_PARK_DAYS, Signals, Slot,
    StaleWork, TaskRef, TopicRef, UnclaimedRef,
};
use hq_core::config::HqConfig;
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::nudge_ledger::{self, Outcome};
use hq_db::owner_clock;
use hq_db::tasks::{NextTaskQuery, TaskFilter, list_tasks};
use rusqlite::{Connection, params};

use crate::tasks::next_step::{LaneStatus, LaneTask, StepKind, next_step_for_lane};

/// Tasks read per lane.
const LANE_SCAN: usize = 200;
/// Days without a touch after which an in-progress task counts as stale.
const STALE_DAYS: i64 = 5;
/// The assignee name for the person using HQ.
const OWNER: &str = "owner";
/// A computer silent for less than this is a blip, not news.
const HOST_SILENT_MINUTES: i64 = 30;
/// Requests read when counting what waits on the owner.
const REQUESTS_READ: usize = 200;
/// Rows read for each list; the brief shows fewer.
const LIST_READ: usize = 10;
/// A lane reading older than this says nothing about the allowance now.
const QUOTA_FRESH_HOURS: i64 = 6;
/// Candidates read for overnight suggestions before the filters.
const READY_READ: usize = 12;
/// Hours before the owner's midnight from which a gate's wait counts as overnight: 18:00.
const HELD_FROM_HOURS_BEFORE_MIDNIGHT: i64 = 6;
/// The assignee the queue is asked for: HQ's own work, plus tasks nobody holds.
const QUEUE_ASSIGNEE: &str = "hq";
/// A lease with no heartbeat for this long has ended (the daily stale pass uses the same).
const LEASE_TTL_SECS: i64 = 900;
/// How long a morning notice stays in the inbox: it says what the day's brief says, and the brief
/// itself expires with its day.
const NOTICE_LIFE_HOURS: i64 = 24;

/// What one pass did, for the log and the tests.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PassReport {
    pub built: Vec<Slot>,
    pub held: Vec<(Slot, Rule)>,
}

/// The owner's day at `now`: the local date and the minute of the day.
pub fn local_clock(db: &Database, now: DateTime<Utc>) -> (NaiveDate, u32) {
    use chrono::Timelike;
    let l = owner_clock::local(db, now);
    (l.date_naive(), l.hour() * 60 + l.minute())
}

fn pref_bool(db: &Database, key: &str, default: bool) -> bool {
    match hq_db::owner_prefs::get(db, key) {
        Ok(Some(v)) => v == "true",
        _ => default,
    }
}

fn pref_minute(db: &Database, slot: Slot) -> Option<u32> {
    let stored = hq_db::owner_prefs::get(db, slot.pref_key()).ok().flatten();
    briefs::slot_minute(stored.as_deref(), slot)
}

/// One pass of the daemon task: for each slot whose time has come, builds the brief or records
/// why not. Cheap when nothing is due: a clock read and three preferences.
pub fn run_pass(db: &Database, config: &HqConfig, now: DateTime<Utc>) -> Result<PassReport> {
    let mut out = PassReport::default();
    let master_on = config.daemon.daily_brief;
    let (today, now_minute) = local_clock(db, now);
    let day = today.format("%Y-%m-%d").to_string();
    let now_ts = now.timestamp();

    // With the three moments there is one summary a day, said in the chat by the pulse
    // (`hq_web::pulse`) from the row stored here. No card, no notice and no question of its own.
    let as_message = hq_db::owner_prefs::three_moments(db);
    let minutes: Vec<(Slot, Option<u32>)> = Slot::ALL
        .into_iter()
        .filter(|s| !as_message || *s == Slot::Morning)
        .map(|s| (s, pref_minute(db, s)))
        .collect();
    let enabled_slots = minutes.iter().filter(|m| m.1.is_some()).count();
    if master_on && enabled_slots > 0 {
        for item in hq_db::briefs::expire_before(db, &day)? {
            let _ = hq_db::value_items::retire(db, &item);
        }
    }
    let mut signals: Option<Signals> = None;
    for (slot, slot_minute) in minutes {
        let (shown_today, notices_today) = hq_db::briefs::shown_and_notices(db, &day)?;
        let (streak, days_since) = hq_db::briefs::unanswered_streak(db, &day, now_ts)?;
        let ctx = Context {
            slot,
            day: day.clone(),
            now_minute,
            slot_minute,
            master_on,
            handled_today: hq_db::briefs::handled(db, &day, slot)?,
            shown_today,
            enabled_slots,
            notices_today,
            snoozed_today: hq_db::briefs::skipped_today(db, &day)?,
            unanswered_streak: streak,
            days_since_shown: days_since,
            last_shown: hq_db::briefs::last_shown(db, &day, now_ts)?,
            unopened_keys: hq_db::briefs::unopened_keys(db)?,
            say_nothing: pref_bool(db, hq_db::owner_prefs::BRIEFS_SAY_NOTHING, false),
            suggest_work: pref_bool(db, hq_db::owner_prefs::BRIEFS_SUGGEST_WORK, true),
        };
        match briefs::pre_check(&ctx) {
            Pre::Wait => {}
            Pre::Hold(rule) => {
                if rule.records() && hq_db::briefs::insert_held(db, &day, slot, rule, now_ts)? {
                    record(db, Outcome::Withheld, rule.as_str(), now_ts);
                    out.held.push((slot, rule));
                }
            }
            Pre::Go => {
                let s = signals.get_or_insert_with(|| gather(db, config, now, today));
                match briefs::plan(&ctx, s) {
                    Plan::Hold(rule) => {
                        if hq_db::briefs::insert_held(db, &day, slot, rule, now_ts)? {
                            record(db, Outcome::Withheld, rule.as_str(), now_ts);
                            out.held.push((slot, rule));
                        }
                    }
                    Plan::Build(brief) if as_message => {
                        if hq_db::briefs::insert_built(db, &brief, None, now_ts)?.is_some() {
                            record(db, Outcome::Shown, "", now_ts);
                            out.built.push(slot);
                        }
                    }
                    Plan::Build(brief) => {
                        let item = ValueItem::new(
                            BRIEF_SOURCE,
                            ValueKind::Fyi,
                            slot.title().to_string(),
                            brief.headline.clone(),
                        )
                        .with_dedup_key(format!("brief-{day}-{}", slot.as_str()));
                        let item_id = item.id.clone();
                        let Some(id) =
                            hq_db::briefs::insert_built(db, &brief, Some(&item_id), now_ts)?
                        else {
                            continue;
                        };
                        let item = item.with_link(format!("brief:{id}"));
                        if let Err(e) = hq_db::value_items::emit(db, &item) {
                            tracing::warn!(error = %e, "briefs: the inbox item could not be written");
                        }
                        record(db, Outcome::Shown, "", now_ts);
                        out.built.push(slot);
                        raise_notice(db, &brief, now);
                        asks::raise_for(
                            db,
                            slot,
                            &day,
                            s.stale_work.count,
                            &brief.startable(),
                            now,
                        );
                    }
                }
            }
        }
    }
    Ok(out)
}

/// The one item that makes a device buzz for a morning brief with a decision or a failure. It
/// says counts and nothing else; the brief and its task titles stay on the owner's devices.
fn raise_notice(db: &Database, brief: &hq_core::briefs::Brief, now: DateTime<Utc>) {
    let Some(line) = brief.notice_line.as_deref().filter(|_| brief.notice) else {
        return;
    };
    let mut item = ValueItem::new(
        NOTICE_SOURCE,
        ValueKind::Fyi,
        format!("Morning: {line}"),
        String::new(),
    )
    .with_dedup_key(format!("brief-notice-{}", brief.day));
    item.expires_at = Some(now + Duration::hours(NOTICE_LIFE_HOURS));
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        tracing::warn!(error = %e, "briefs: the morning notice could not be written");
    }
}

fn record(db: &Database, outcome: Outcome, rule: &str, now: i64) {
    if let Err(e) = db.with_conn(|c| nudge_ledger::record(c, BRIEF_SOURCE, outcome, rule, now)) {
        tracing::warn!(error = %e, "briefs: could not count the pass");
    }
}

fn tainted(c: &Connection, id: &str) -> bool {
    hq_db::tasks::is_origin_tainted(c, id).unwrap_or(false)
}

fn task_ref(c: &Connection, display_id: &str, title: &str) -> TaskRef {
    TaskRef {
        id: display_id.to_string(),
        title: title.to_string(),
        tainted: tainted(c, display_id),
    }
}

/// Reads everything a brief may say. A part that fails to read is left out and logged.
pub fn gather(db: &Database, config: &HqConfig, now: DateTime<Utc>, today: NaiveDate) -> Signals {
    let mut s = Signals::default();
    let since_midnight = owner_clock::day_start(db, today);
    let day_start = since_midnight.timestamp();

    ok_or_log("requests", || {
        let (rows, _) = hq_db::inbox_clear::review(
            db,
            now,
            hq_db::inbox_tidy::supervisor_swept(),
            REQUESTS_READ,
        )?;
        let waiting: Vec<_> = rows
            .iter()
            .filter(|r| !r.verdict.starts_with("clears:"))
            .collect();
        s.requests = waiting.len();
        s.oldest_request_days = waiting.iter().map(|r| r.age_days).max().unwrap_or(0);
        Ok(())
    });
    ok_or_log("tasks", || {
        db.with_conn(|c| {
            let waiting = hq_db::tasks::waiting_on_owner(c, LIST_READ)?;
            let listed = waiting.iter().filter(|t| t.in_review).count();
            let in_review = usize::try_from(hq_db::tasks::review_queue(c)?.waiting).unwrap_or(0);
            s.in_review = in_review.saturating_sub(listed);
            s.waiting = waiting
                .into_iter()
                .map(|t| task_ref(c, &t.display_id, &t.title))
                .collect();
            s.due = hq_db::tasks::owner_due(
                c,
                today - Duration::days(14),
                today + Duration::days(1),
                LIST_READ,
            )?
            .into_iter()
            .map(|t| DueRef {
                days: (t.due - today).num_days(),
                task: task_ref(c, &t.display_id, &t.title),
            })
            .collect();
            s.done = completed_since(c, since_midnight)?;
            Ok(())
        })
    });
    ok_or_log("meetings", || {
        s.meetings = crate::intake::calendar::meetings_on(db, &config.vault_path, today)?;
        s.meeting_proposals = crate::intake::waiting_proposals(db)?;
        Ok(())
    });
    ok_or_log("helpers", || {
        // After a brief today, only what happened since: a failure the morning brief already said
        // is not news again at midday.
        let shown = hq_db::briefs::shown_at(db, &today.format("%Y-%m-%d").to_string())?
            .and_then(|at| DateTime::from_timestamp(at, 0));
        s.helpers_since_brief = shown.is_some();
        let from = shown.unwrap_or(now - Duration::hours(24));
        let counts = db.with_conn(|c| hq_db::fleet_digest::counts_between(c, from, now))?;
        s.helpers = HelperCounts {
            finished: counts.finished,
            ready_for_review: counts.ready_for_review,
            stopped: counts.stopped,
            failed: counts.failed,
        };
        db.with_conn(|c| {
            s.running_helpers = c.query_row(
                "SELECT COUNT(*) FROM harness_sessions WHERE status = 'running' \
                 AND archived_at IS NULL AND origin <> 'desktop'",
                [],
                |r| r.get::<_, i64>(0),
            )? as usize;
            s.awaiting = hq_db::harness_sessions_registry::settle::awaiting_decision(c, 3)?
                .into_iter()
                .map(|h| HelperRef {
                    id: h.id,
                    label: h.label,
                })
                .collect();
            Ok(())
        })
    });
    ok_or_log("stuck", || {
        s.paused_helpers = hq_db::helper_pauses::open(db)?.len();
        let at = now.timestamp();
        s.silent_hosts = hq_db::host_outages::list(db)?
            .iter()
            .map(|o| (o.host.clone(), o.minutes(at)))
            .filter(|(_, m)| *m >= HOST_SILENT_MINUTES)
            .collect();
        Ok(())
    });
    ok_or_log("lanes", || {
        for lane in hq_db::focus_lanes::list(db)?
            .into_iter()
            .filter(|l| !l.parked)
        {
            if let Some(line) = lane_line(db, &lane.name)? {
                s.lanes.push(line);
            }
        }
        Ok(())
    });
    ok_or_log("topic", || {
        let on = hq_db::owner_prefs::topics_on(db, config.topics.enabled);
        if on {
            s.topic = quiet_topic(db, now)?;
        }
        Ok(())
    });
    ok_or_log("checks", || {
        s.ci = hq_db::pr_watches::settled_since(db, day_start, 3)?
            .into_iter()
            .map(|(pr, outcome)| CiRef { pr, outcome })
            .collect();
        Ok(())
    });
    ok_or_log("allowance", || allowance(db, config, now, &mut s));
    ok_or_log("full passes", || {
        for p in hq_db::full_passes::live(db, now.timestamp())? {
            let until = DateTime::from_timestamp(p.ends_at, 0)
                .map(|at| clock_in(db, at))
                .unwrap_or_default();
            let hosts = p.hosts.join(", ");
            s.passes.push((
                p.id,
                format!("{} has full control of {hosts} until {until}", p.name),
            ));
        }
        Ok(())
    });
    ok_or_log("stale", || {
        let (count, oldest_days) =
            db.with_conn(|c| hq_db::tasks::parkable(c, STALE_PARK_DAYS * 24, LEASE_TTL_SECS))?;
        s.stale_work = StaleWork { count, oldest_days };
        Ok(())
    });
    s.night = Some(crate::night::readiness(db, config, now));
    ok_or_log("gates", || {
        // Since yesterday evening: what waited on the owner while they were away.
        let from = since_midnight - Duration::hours(HELD_FROM_HOURS_BEFORE_MIDNIGHT);
        s.held = hq_db::gate_dwell::since(db, from, now)?;
        Ok(())
    });
    ok_or_log("load", || {
        s.approval_load = Some(hq_db::approvals_census::load(
            db,
            hq_core::approval_load::BRIEF_WINDOW_HOURS,
            now,
        )?);
        Ok(())
    });
    ok_or_log("parallel", || {
        let load = db.with_conn(|c| {
            hq_db::turn_load::between(c, (now - Duration::hours(24)).timestamp(), now.timestamp())
        })?;
        s.replies_at_once = load.at_once;
        s.busiest_hour_calls = load.busiest_hour_calls;
        Ok(())
    });
    ok_or_log("overnight", || {
        let today_s = today.format("%Y-%m-%d").to_string();
        let skip = hq_db::briefs::dismissed(db, now.timestamp())?;
        let carried = hq_db::briefs::carry_for(db, &today_s)?;
        db.with_conn(|c| {
            s.carry = carried.iter().filter_map(|id| to_do_task(c, id)).collect();
            Ok(())
        })?;
        s.ready = ready_tasks(db, &skip)?;
        s.can_run_helpers =
            hq_db::helper_status::any_installed(db)? && hq_db::host_outages::list(db)?.is_empty();
        Ok(())
    });
    ok_or_log("goals", || {
        s.goals = goal_news(db, now.timestamp())?;
        s.goal_notes = goal_notes(db, now.timestamp())?;
        Ok(())
    });
    ok_or_log("charters", || {
        charter_signals(db, now, &mut s);
        Ok(())
    });
    ok_or_log("work with no claim", || unclaimed_signals(db, &mut s));
    s
}

/// The kinds of goal event worth a line in the morning.
const GOAL_NEWS: [&str; 7] = [
    "passed",
    "met",
    "paused",
    "stuck",
    "line_false",
    "widen",
    "planned",
];

/// Goals with something to say from the past day, newest goal first. Nothing changed, no lines.
fn goal_news(db: &Database, now: i64) -> Result<Vec<GoalNews>> {
    use hq_db::goals;
    let mut out = Vec::new();
    db.with_conn(|c| {
        for goal in goals::list(c, false)? {
            let Some(event) = goals::events(c, &goal.id, 50)?
                .into_iter()
                .find(|e| GOAL_NEWS.contains(&e.kind.as_str()) && now - e.at < 24 * 3600)
            else {
                continue;
            };
            let states = goals::lines(c, &goal.id)?;
            let total = goal.spec.done.iter().map(|d| d.target).sum();
            let done = goal
                .spec
                .done
                .iter()
                .enumerate()
                .filter_map(|(i, d)| {
                    let s = states.iter().find(|s| s.line == i as i64 + 1)?;
                    Some(if s.passed {
                        d.target
                    } else {
                        s.value.min(d.target)
                    })
                })
                .sum();
            out.push(GoalNews {
                id: goal.id.clone(),
                title: goal.spec.title.clone(),
                done,
                total,
                news: event.text,
                at: event.at,
            });
        }
        Ok(())
    })?;
    Ok(out)
}

/// The past day's spot check and goal idea. An idea the owner has acted on is not repeated.
fn goal_notes(db: &Database, now: i64) -> Result<Vec<GoalNote>> {
    use hq_db::goals;
    let mut out = Vec::new();
    db.with_conn(|c| {
        for goal in goals::list(c, false)? {
            for event in goals::events(c, &goal.id, 50)? {
                let open = match event.kind.as_str() {
                    "spot_check" => hq_core::goal::spot_check_task(&event.text)
                        .map(|task| format!("task:{task}")),
                    "proposed" if goal.state == hq_core::goal::State::Draft => {
                        Some("tasks".to_string())
                    }
                    _ => continue,
                };
                if now - event.at < 24 * 3600 {
                    out.push(GoalNote {
                        key: format!("goal-note:{}:{}", goal.id, event.at),
                        text: event.text,
                        open,
                    });
                }
            }
        }
        Ok(())
    })?;
    Ok(out)
}

/// The key every owner-approval card starts with (`governance::owner_approval`); this crate sits
/// below the governance layer, so the word is spelled out here.
const APPROVAL_KEY_PREFIX: &str = "owner-approval:";

/// Pull requests the hourly sweep found with no claim on their task.
fn unclaimed_signals(db: &Database, s: &mut Signals) -> Result<()> {
    let (rows, unnamed) = db.with_conn(hq_db::tasks::unclaimed_work)?;
    s.unnamed_prs = unnamed;
    s.unclaimed = rows
        .into_iter()
        .filter_map(|(pr, display_id)| {
            Some(UnclaimedRef {
                pr: format!("{}#{}", pr.repo, pr.number),
                task_id: pr.task_id?,
                display_id,
            })
        })
        .collect();
    Ok(())
}

/// What a charter will do next, and how many green pull requests wait for the owner's Merge.
/// Reads only HQ's own rows: no model, no host.
fn charter_signals(db: &Database, now: DateTime<Utc>, s: &mut Signals) {
    s.merge_cards = hq_db::owner_approvals::waiting_calls(db, APPROVAL_KEY_PREFIX, "pr_merge")
        .map_or(0, |calls| calls.len());
    let Ok(rows) = hq_db::charters::active(db, now.timestamp()) else {
        return;
    };
    for row in rows {
        // A charter that does not cover the next freed task still says it is in force.
        let covers_next = row
            .classes
            .iter()
            .any(|c| c == hq_core::charter::Class::NextTask.as_str());
        let next = if covers_next {
            row.tasks
                .iter()
                .filter_map(|id| s.ready.iter().find(|t| &t.id == id).cloned())
                .collect()
        } else {
            Vec::new()
        };
        s.charters.push(CharterRef {
            id: row.id.clone(),
            goal: row.goal.clone(),
            until: clock_in(db, DateTime::from_timestamp(row.ends_at, 0).unwrap_or(now)),
            next,
        });
    }
}

/// `07:00`, in the owner's time zone.
fn clock_in(db: &Database, at: DateTime<Utc>) -> String {
    owner_clock::local(db, at).format("%H:%M").to_string()
}

/// Why a start tapped on a brief may not go ahead now, in plain words, or `Ok` when every task is
/// still ready and a helper could take it. Everything the brief checked when it was built is read
/// again, because the card may be hours old.
pub fn recheck(
    db: &Database,
    config: &HqConfig,
    now: DateTime<Utc>,
    ids: &[String],
) -> Result<(), String> {
    let read = |what: &str| format!("HQ could not read {what} just now, so nothing was started.");
    let skip =
        hq_db::briefs::dismissed(db, now.timestamp()).map_err(|_| read("your task queue"))?;
    let ready = ready_tasks(db, &skip).map_err(|_| read("your task queue"))?;
    for id in ids {
        if !ready.iter().any(|t| &t.id == id) {
            return Err(format!("{id} is no longer ready to start."));
        }
    }
    let installed = hq_db::helper_status::any_installed(db).map_err(|_| read("the helper list"))?;
    let outages = hq_db::host_outages::list(db).map_err(|_| read("your computers"))?;
    if !installed || !outages.is_empty() {
        return Err("No connected computer is ready to run helpers right now.".to_string());
    }
    let running: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM harness_sessions WHERE status = 'running' \
                 AND archived_at IS NULL AND origin <> 'desktop'",
                [],
                |r| r.get(0),
            )?)
        })
        .map_err(|_| read("the running helpers"))?;
    if running as usize >= briefs::BUSY_HELPERS {
        return Err("Helpers are already busy; try again when one finishes.".to_string());
    }
    let mut s = Signals::default();
    if allowance(db, config, now, &mut s).is_ok() && s.allowance_ok == Some(false) {
        return Err("Every helper allowance is near its limit right now.".to_string());
    }
    Ok(())
}

fn ok_or_log(part: &str, f: impl FnOnce() -> Result<()>) {
    if let Err(e) = f() {
        tracing::warn!(part, error = %e, "briefs: could not read this part");
    }
}

/// Tasks completed since `since`, newest first.
fn completed_since(c: &Connection, since: DateTime<Utc>) -> Result<Vec<TaskRef>> {
    let mut stmt = c.prepare(
        "SELECT display_id, title FROM tasks WHERE status = 'complete' \
         AND archived_at IS NULL AND datetime(completed_at) >= datetime(?1) \
         ORDER BY completed_at DESC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(
            params![
                since.format("%Y-%m-%d %H:%M:%S").to_string(),
                LIST_READ as i64
            ],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .map(|(id, title)| task_ref(c, &id, &title))
        .collect())
}

/// A task that is still to do, for a carried suggestion.
fn to_do_task(c: &Connection, display_id: &str) -> Option<TaskRef> {
    let title: String = c
        .query_row(
            "SELECT title FROM tasks WHERE display_id = ?1 AND status = 'to_do' \
             AND archived_at IS NULL AND shelved_at IS NULL",
            params![display_id],
            |r| r.get(0),
        )
        .ok()?;
    Some(task_ref(c, display_id, &title))
}

/// Tasks a helper could start now. Not from outside text, not the owner's, nobody holding them,
/// and not crossed off.
pub fn ready_tasks(
    db: &Database,
    skip: &std::collections::BTreeSet<String>,
) -> Result<Vec<TaskRef>> {
    db.with_conn(|c| {
        let q = NextTaskQuery {
            assignee: QUEUE_ASSIGNEE,
            include_unassigned: true,
            initiative_id: None,
            tag: None,
            no_code_work: false,
            resume_after_secs: None,
        };
        let mut out = Vec::new();
        for t in hq_db::tasks::next_tasks(c, &q, READY_READ)? {
            let owners = t.assignees.iter().any(|a| a.eq_ignore_ascii_case(OWNER));
            if owners || skip.contains(&t.display_id) || tainted(c, &t.display_id) {
                continue;
            }
            out.push(TaskRef {
                id: t.display_id,
                title: t.title,
                tainted: false,
            });
        }
        Ok(out)
    })
}

fn status_of(s: &str) -> LaneStatus {
    match s {
        "in_progress" => LaneStatus::InProgress,
        "blocked" => LaneStatus::Blocked,
        "ready_for_review" => LaneStatus::ReadyForReview,
        "complete" => LaneStatus::Complete,
        _ => LaneStatus::ToDo,
    }
}

fn priority_rank(p: Option<&str>) -> u8 {
    match p.map(str::to_ascii_lowercase).as_deref() {
        Some("urgent") => 0,
        Some("high") => 1,
        Some("low") => 3,
        _ => 2,
    }
}

fn days_since(ts: &str) -> i64 {
    chrono::NaiveDateTime::parse_from_str(ts.get(..19).unwrap_or(ts), "%Y-%m-%d %H:%M:%S")
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(ts.get(..19).unwrap_or(ts), "%Y-%m-%dT%H:%M:%S")
        })
        .map_or(0, |t| (Utc::now().naive_utc() - t).num_days())
}

/// The next step of one focus lane (the rules of the old daily brief, unchanged).
fn lane_line(db: &Database, lane: &str) -> Result<Option<LaneLine>> {
    let filter = TaskFilter {
        tag: Some(lane.to_string()),
        limit: Some(LANE_SCAN),
        ..TaskFilter::default()
    };
    db.with_conn(|c| {
        let tasks = list_tasks(c, &filter)?;
        let mut lane_tasks = Vec::with_capacity(tasks.len());
        for t in &tasks {
            let leased: bool = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM task_work_sessions WHERE task_id = ?1 AND ended_at IS NULL)",
                [&t.id],
                |r| r.get(0),
            )?;
            let checkpoint: bool = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM task_checkpoints WHERE task_id = ?1)",
                [&t.id],
                |r| r.get(0),
            )?;
            let idle = days_since(&t.updated_at);
            let mine = t.assignees.iter().any(|a| a.eq_ignore_ascii_case(OWNER))
                || t.waiting_on.as_deref().is_some_and(|w| w.eq_ignore_ascii_case(OWNER));
            let status = status_of(&t.status);
            lane_tasks.push(LaneTask {
                id: t.display_id.clone(),
                title: t.title.clone(),
                status,
                priority: priority_rank(t.priority.as_deref()),
                due: t.due_date.clone(),
                age_days: days_since(&t.created_at),
                owner_must_decide: mine
                    && matches!(status, LaneStatus::Blocked | LaneStatus::ReadyForReview),
                dependencies_done: t.blocked_by.is_empty(),
                has_lease: leased,
                has_checkpoint: checkpoint,
                stale: status == LaneStatus::InProgress && !leased && idle >= STALE_DAYS,
            });
        }
        let Some(step) = next_step_for_lane(&lane_tasks) else {
            return Ok(None);
        };
        let what = match step.kind {
            StepKind::OwnerDecision => LaneWhat::OwnerDecision,
            StepKind::Ready => LaneWhat::Ready,
            StepKind::Resume => LaneWhat::Resume,
            StepKind::Hygiene => LaneWhat::Hygiene,
        };
        let task = task_ref(c, &step.task_id, &step.title);
        Ok(Some(LaneLine {
            lane: lane.to_string(),
            what,
            task,
        }))
    })
}

/// The newest quiet topic whose name and summary came from the owner's own words.
fn quiet_topic(db: &Database, now: DateTime<Utc>) -> Result<Option<TopicRef>> {
    use hq_db::topics::{quiet, store, trust};
    db.with_conn(|c| {
        for q in quiet::quiet_topics(c, now, 5)? {
            let Some(row) = store::get(c, &q.id)? else {
                continue;
            };
            if trust::model_name(c, &row)?.is_some() {
                return Ok(Some(TopicRef {
                    id: q.id,
                    name: q.name,
                    quiet_days: q.quiet_days,
                }));
            }
        }
        Ok(None)
    })
}

/// Lanes at or over the warn line, and whether any lane has headroom. A reading older than
/// [`QUOTA_FRESH_HOURS`] or without a percentage says nothing, and unknown is never zero.
pub(crate) fn allowance(
    db: &Database,
    config: &HqConfig,
    now: DateTime<Utc>,
    s: &mut Signals,
) -> Result<()> {
    if !config.quota.enabled {
        return Ok(());
    }
    let warn = config.quota.warn_percent;
    let samples = db.with_conn(hq_db::lane_quota_samples::latest_per_lane)?;
    let mut any_reading = false;
    let mut any_headroom = false;
    let mut rooms: Vec<LaneRoom> = Vec::new();
    for sample in samples {
        let q = &sample.quota;
        if now - q.observed_at > Duration::hours(QUOTA_FRESH_HOURS) {
            continue;
        }
        let worst_window = q
            .windows
            .iter()
            .filter(|w| w.used_percent.is_some())
            .max_by(|a, b| {
                a.used_percent
                    .partial_cmp(&b.used_percent)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        let Some(worst_window) = worst_window else {
            continue;
        };
        let worst = worst_window.used_percent.unwrap_or(0.0);
        any_reading = true;
        rooms.push(lane_room(db, config, q, worst_window, worst));
        if worst >= warn {
            s.low_lanes
                .push((q.lane.clone(), worst.round().clamp(0.0, 100.0) as u8));
        } else {
            any_headroom = true;
        }
    }
    // Two computers can report the same lane: the fuller reading is the one that will bite.
    s.low_lanes
        .sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    s.low_lanes.dedup_by(|a, b| a.0 == b.0);
    s.allowance_ok = any_reading.then_some(any_headroom);
    // One reading per lane, the busiest when two computers report the same lane.
    rooms.sort_by(|a, b| {
        a.lane
            .cmp(&b.lane)
            .then(b.used_percent.cmp(&a.used_percent))
    });
    rooms.dedup_by(|a, b| a.lane == b.lane);
    s.lane_room = rooms;
    Ok(())
}

/// What one lane has left in its busiest window, with the pace and, for a lane that needs the
/// news, the weekday it resets in the owner's zone. Read from the stored reading only.
fn lane_room(
    db: &Database,
    config: &HqConfig,
    q: &hq_core::quota::LaneQuota,
    w: &hq_core::quota::QuotaWindow,
    used: f64,
) -> LaneRoom {
    use hq_core::quota::WindowKind;
    let pace = crate::lane_pace::pace(
        w,
        q.observed_at,
        config.quota.warn_percent,
        config.quota.block_percent,
    );
    let ahead = pace.is_some_and(|p| p.status != crate::lane_pace::PaceStatus::OnPace);
    let pressed = ahead || used >= config.quota.warn_percent;
    LaneRoom {
        lane: q.lane.clone(),
        used_percent: used.round().clamp(0.0, 100.0) as u8,
        window: match w.kind {
            WindowKind::FiveHour => RoomWindow::FiveHour,
            WindowKind::Weekly => RoomWindow::Week,
            WindowKind::Monthly | WindowKind::Credits | WindowKind::Dollars => RoomWindow::Month,
        },
        pace: match pace {
            None => RoomPace::Unknown,
            Some(_) if ahead => RoomPace::Ahead,
            Some(_) => RoomPace::OnPace,
        },
        resets: w.resets_at.filter(|_| pressed).map(|at| weekday_in(db, at)),
    }
}

/// `Mon`, `Tue` and so on, in the owner's time zone.
fn weekday_in(db: &Database, at: DateTime<Utc>) -> String {
    owner_clock::local(db, at).format("%a").to_string()
}

/// How many tasks a "park all" would move now, for a card that was built earlier. A read that
/// fails counts as enough, so the row is not hidden by a hiccup.
pub fn parkable_count(db: &Database) -> usize {
    db.with_conn(|c| hq_db::tasks::parkable(c, STALE_PARK_DAYS * 24, LEASE_TTL_SECS))
        .map_or(usize::MAX, |(n, _)| n)
}

/// The owner's "park all" tap on the stale row: puts the in-progress tasks nobody holds back to
/// `to_do`. Returns how many moved.
pub fn park_stale(db: &Database) -> Result<hq_db::tasks::ParkOutcome> {
    db.with_conn(|c| hq_db::tasks::park_idle_in_progress(c, STALE_PARK_DAYS * 24, LEASE_TTL_SECS))
}

#[cfg(test)]
mod tests;
