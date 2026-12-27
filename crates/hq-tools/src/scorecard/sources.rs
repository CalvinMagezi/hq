//! Where each Scorecard number comes from. One small function per measure, each a count or a
//! ratio of counts over the window, each returning a [`Measure`] that says what it counted, or
//! says "not measured" and why. No function here reads message text, titles or commands.

use std::collections::BTreeSet;
use std::path::PathBuf;

use chrono::{DateTime, Duration, Utc};
use hq_db::Database;
use hq_db::usage_ledger::{GroupBy, grouped_usage, sum_rows};
use rusqlite::{Connection, params};

use super::{Better, Measure, Unit};

/// What a run needs besides the database.
#[derive(Debug, Clone)]
pub struct Inputs {
    pub now: DateTime<Utc>,
    /// How far back each count looks.
    pub window_days: i64,
    /// The vault's `skills` folder, for the audit trail. `None` when there is no vault here.
    pub skills_dir: Option<PathBuf>,
    /// Every tool this install registers, to find the ones nobody calls. `None` when the caller
    /// has no registry (the measure is then "not measured").
    pub registered_tools: Option<Vec<String>>,
}

/// Days without a call before a tool counts as unused.
const UNUSED_DAYS: i64 = 14;
/// Waiting requests read for the stale share (the total still counts all of them).
const INBOX_READ: usize = 1000;
/// Most unused tool names listed in the note.
const UNUSED_LISTED: usize = 12;
/// A message from you this soon after one HQ sent on its own counts as answering it.
const ANSWER_HOURS: i64 = 4;
/// A message of HQ's own later than this after a helper finished is not news of it.
const TOLD_WITHIN_MINUTES: f64 = 24.0 * 60.0;

pub(super) fn all(db: &Database, i: &Inputs) -> Vec<Measure> {
    vec![
        cache_share(db, i),
        helper_prompts(db, i),
        idle_after_done(db, i),
        needs_you(db, i),
        stale_share(db, i),
        owner_answered(db, i),
        told_after_done(db, i),
        blocked_moved(db, i),
        office_files(db, i),
        skills_used(db, i),
        skills_churn(i),
        unused_tools(db, i),
        self_tools(db, i),
        topic_route(db, i),
        topic_tidy(db, i),
        Measure::not_measured(
            "lines",
            "Lines added against removed",
            Unit::Count,
            Better::Down,
            "reported on each pull request by CI; this install has no git history to count",
        ),
        Measure::not_measured(
            "scenarios",
            "Scenario evals passed",
            Unit::Percent,
            Better::Up,
            "scripted ones run in CI; the real-model run does not write counts here yet",
        ),
    ]
}

fn since(i: &Inputs) -> i64 {
    (i.now - Duration::days(i.window_days)).timestamp()
}

/// SQLite `datetime('now')` text for the window start, to compare with TEXT timestamps.
fn since_text(i: &Inputs) -> String {
    (i.now - Duration::days(i.window_days))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

fn failed(id: &str, label: &str, unit: Unit, better: Better, e: &anyhow::Error) -> Measure {
    Measure::not_measured(id, label, unit, better, &format!("the read failed: {e}"))
}

fn cache_share(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "Cache share, chat";
    let read = |days: i64| -> anyhow::Result<Option<(f64, i64, i64)>> {
        let from = (i.now - Duration::days(days)).timestamp();
        let rows = db.with_conn(|c| grouped_usage(c, from, GroupBy::Origin))?;
        // Turns HQ started itself (`chat.auto`) are chat too.
        let chat: Vec<_> = rows
            .into_iter()
            .filter(|r| r.key == "chat" || r.key.starts_with("chat."))
            .collect();
        let r = sum_rows(&chat);
        Ok(r.cache_hit_rate()
            .map(|rate| (rate * 100.0, r.calls, r.input_tokens / r.calls.max(1))))
    };
    match (read(i.window_days), read(1)) {
        (Ok(Some((pct, calls, avg))), day) => {
            let today = match day {
                Ok(Some((d, ..))) => format!("{d:.1}% over the last day"),
                _ => "no chat calls in the last day".into(),
            };
            Measure::new(
                "cache_share",
                LABEL,
                Unit::Percent,
                Better::Up,
                pct,
                format!(
                    "cache-read tokens over input tokens, {calls} chat calls, about {avg} input tokens each; {today}"
                ),
            )
        }
        (Ok(None), _) => Measure::not_measured(
            "cache_share",
            LABEL,
            Unit::Percent,
            Better::Up,
            "no chat calls in the window",
        ),
        (Err(e), _) => failed("cache_share", LABEL, Unit::Percent, Better::Up, &e),
    }
}

fn count(c: &Connection, sql: &str, from: &str) -> rusqlite::Result<i64> {
    c.query_row(sql, params![from], |r| r.get(0))
}

fn helper_prompts(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "Helper prompts that reached you, per helper";
    let from = since_text(i);
    let read = db.with_conn(|c| {
        Ok((
            count(
                c,
                "SELECT COUNT(*) FROM dialog_alerts WHERE created_at >= ?1",
                &from,
            )?,
            count(
                c,
                "SELECT COUNT(*) FROM dialog_alerts WHERE created_at >= ?1 AND answered_at IS NOT NULL",
                &from,
            )?,
            count(
                c,
                "SELECT COUNT(*) FROM harness_sessions WHERE created_at >= ?1",
                &from,
            )?,
        ))
    });
    match read {
        Ok((_, _, 0)) => Measure::not_measured(
            "helper_prompts",
            LABEL,
            Unit::Ratio,
            Better::Down,
            "no helper was started in the window",
        ),
        Ok((raised, answered, helpers)) => Measure::new(
            "helper_prompts",
            LABEL,
            Unit::Ratio,
            Better::Down,
            raised as f64 / helpers as f64,
            format!(
                "{raised} prompts raised to you ({answered} answered) over {helpers} helpers started; a prompt HQ or the driver answered never reaches you, and one answered in a terminal is not counted"
            ),
        ),
        Err(e) => failed("helper_prompts", LABEL, Unit::Ratio, Better::Down, &e),
    }
}

fn idle_after_done(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "Helper idle after it said done";
    let from = since_text(i);
    let now = i.now.format("%Y-%m-%d %H:%M:%S").to_string();
    let read = db.with_conn(|c| {
        c.query_row(
            "SELECT COUNT(*), COALESCE(AVG((julianday(CASE WHEN status = 'running' THEN ?2 ELSE updated_at END)
                                            - julianday(done_reported_at)) * 1440.0), 0.0)
             FROM harness_sessions
             WHERE done_reported_at IS NOT NULL AND done_reported_at >= ?1",
            params![from, now],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)),
        )
        .map_err(Into::into)
    });
    match read {
        Ok((0, _)) => Measure::not_measured(
            "idle_after_done",
            LABEL,
            Unit::Minutes,
            Better::Down,
            "no helper reported done in the window",
        ),
        Ok((n, avg)) => Measure::new(
            "idle_after_done",
            LABEL,
            Unit::Minutes,
            Better::Down,
            avg.max(0.0),
            format!(
                "average minutes from a helper's done report to when it ended (or to now if it is still open), over {n} helpers"
            ),
        ),
        Err(e) => failed("idle_after_done", LABEL, Unit::Minutes, Better::Down, &e),
    }
}

/// The waiting requests and how many of them the rules would already clear.
fn inbox(db: &Database, i: &Inputs) -> anyhow::Result<(usize, usize, usize)> {
    let (rows, total) =
        hq_db::inbox_clear::review(db, i.now, hq_db::inbox_tidy::supervisor_swept(), INBOX_READ)?;
    let stale = rows
        .iter()
        .filter(|r| r.verdict.starts_with("clears:"))
        .count();
    Ok((total, stale, rows.len()))
}

fn needs_you(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "Waiting in Needs you";
    match inbox(db, i) {
        Ok((total, _, _)) => Measure::new(
            "needs_you",
            LABEL,
            Unit::Count,
            Better::Down,
            total as f64,
            "requests and proposals waiting right now, at the moment of the run".into(),
        ),
        Err(e) => failed("needs_you", LABEL, Unit::Count, Better::Down, &e),
    }
}

fn stale_share(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "Waiting requests that were stale";
    match inbox(db, i) {
        Ok((_, _, 0)) => Measure::not_measured(
            "stale_share",
            LABEL,
            Unit::Percent,
            Better::Down,
            "nothing is waiting",
        ),
        Ok((_, stale, read)) => Measure::new(
            "stale_share",
            LABEL,
            Unit::Percent,
            Better::Down,
            stale as f64 * 100.0 / read as f64,
            format!(
                "{stale} of {read} waiting requests are ones the clearing rules would already remove (expired, helper gone, task finished, old notice)"
            ),
        ),
        Err(e) => failed("stale_share", LABEL, Unit::Percent, Better::Down, &e),
    }
}

/// Matches the messages HQ sent on its own to say work is done, and its morning summaries. `m` is
/// `chat_messages`, `?1` the pulse's driver mode.
const HQ_REACHED_OUT: &str = "m.role = 'assistant' AND json_extract(m.meta, '$.driver.mode') = ?1
    AND json_extract(m.meta, '$.driver.reason') IN ('pulse', 'pulse_daily')";

/// Whether HQ speaking first is worth it: how often something came back from you.
fn owner_answered(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "HQ's own messages you answered";
    // Only those old enough to judge.
    let from = (i.now - Duration::days(i.window_days)).to_rfc3339();
    let until = (i.now - Duration::hours(ANSWER_HOURS)).to_rfc3339();
    let read = db.with_conn(|c| {
        c.query_row(
            &format!(
                "SELECT COUNT(*), COALESCE(SUM(EXISTS(
                     SELECT 1 FROM chat_messages u
                     WHERE u.thread_id = m.thread_id AND u.role = 'user'
                       AND julianday(u.created_at) > julianday(m.created_at)
                       AND julianday(u.created_at) <= julianday(m.created_at) + ?4 / 24.0)), 0)
                 FROM chat_messages m
                 WHERE {HQ_REACHED_OUT}
                   AND julianday(m.created_at) BETWEEN julianday(?2) AND julianday(?3)"
            ),
            params![hq_db::pulse::WRAP_MODE, from, until, ANSWER_HOURS],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )
        .map_err(Into::into)
    });
    match read {
        Ok((0, _)) => Measure::not_measured(
            "owner_answered",
            LABEL,
            Unit::Percent,
            Better::Up,
            "HQ sent no message of its own in the window",
        ),
        Ok((sent, answered)) => Measure::new(
            "owner_answered",
            LABEL,
            Unit::Percent,
            Better::Up,
            answered as f64 * 100.0 / sent as f64,
            format!(
                "{answered} of {sent} done messages and morning summaries had a message from you within {ANSWER_HOURS} hours, which may have been about something else"
            ),
        ),
        Err(e) => failed("owner_answered", LABEL, Unit::Percent, Better::Up, &e),
    }
}

/// How long finished helper work waits before HQ says so.
fn told_after_done(db: &Database, i: &Inputs) -> Measure {
    const ID: &str = "told_after_done";
    const LABEL: &str = "Helper finished to HQ telling you";
    let from = since_text(i);
    // One entry per finished helper: minutes to HQ's next message in its chat, if one came.
    let read = db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT (SELECT MIN((julianday(m.created_at) - julianday(h.done)) * 1440.0)
                     FROM chat_messages m
                     WHERE m.thread_id = h.owner_thread AND {HQ_REACHED_OUT}
                       AND julianday(m.created_at) >= julianday(h.done))
             FROM (SELECT owner_thread, COALESCE(done_reported_at, updated_at) AS done
                   FROM harness_sessions
                   WHERE owner_thread IS NOT NULL
                     AND (done_reported_at IS NOT NULL OR status IN ('exited', 'stopped'))
                     AND COALESCE(done_reported_at, updated_at) >= ?2) h"
        ))?;
        let waits = stmt
            .query_map(params![hq_db::pulse::WRAP_MODE, from], |r| {
                r.get::<_, Option<f64>>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(waits)
    });
    let waits = match read {
        Ok(w) => w,
        Err(e) => return failed(ID, LABEL, Unit::Minutes, Better::Down, &e),
    };
    let finished = waits.len();
    let mut told: Vec<f64> = waits
        .into_iter()
        .flatten()
        .filter(|m| *m <= TOLD_WITHIN_MINUTES)
        .collect();
    told.sort_by(f64::total_cmp);
    let Some(&typical) = told.get(told.len() / 2) else {
        return Measure::not_measured(
            ID,
            LABEL,
            Unit::Minutes,
            Better::Down,
            &format!("no message of HQ's own followed any of the {finished} helpers that finished"),
        );
    };
    Measure::new(
        ID,
        LABEL,
        Unit::Minutes,
        Better::Down,
        typical,
        format!(
            "the middle wait, over {} of {finished} finished helpers that a message followed within a day; one you watched finish gets none",
            told.len()
        ),
    )
}

/// Tasks that stopped being blocked: stuck work getting unstuck, by anyone's hand.
fn blocked_moved(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "Blocked tasks that moved";
    let from = since_text(i);
    let read = db.with_conn(|c| {
        Ok((
            count(
                c,
                "SELECT COUNT(DISTINCT task_id) FROM task_events
                 WHERE from_status = 'blocked' AND to_status <> 'blocked' AND occurred_at >= ?1",
                &from,
            )?,
            c.query_row(
                "SELECT COUNT(*) FROM tasks WHERE status = 'blocked'",
                [],
                |r| r.get::<_, i64>(0),
            )?,
        ))
    });
    match read {
        Ok((0, 0)) => Measure::not_measured(
            "blocked_moved",
            LABEL,
            Unit::Count,
            Better::Up,
            "no task is blocked and none left blocked in the window",
        ),
        Ok((moved, still)) => Measure::new(
            "blocked_moved",
            LABEL,
            Unit::Count,
            Better::Up,
            moved as f64,
            format!("tasks that left blocked in the window; {still} are blocked now"),
        ),
        Err(e) => failed("blocked_moved", LABEL, Unit::Count, Better::Up, &e),
    }
}

/// Calls of each named tool that succeeded in the window.
fn tool_calls(c: &Connection, tools: &[&str], from: i64) -> rusqlite::Result<i64> {
    let marks = vec!["?"; tools.len()].join(",");
    let sql = format!(
        "SELECT COUNT(*) FROM tool_usage WHERE success = 1 AND timestamp >= ?1 AND tool_name IN ({marks})"
    );
    let mut args: Vec<&dyn rusqlite::ToSql> = vec![&from];
    args.extend(tools.iter().map(|t| t as &dyn rusqlite::ToSql));
    c.query_row(&sql, args.as_slice(), |r| r.get(0))
}

fn office_files(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "Files made with the office tools";
    let from = since(i);
    let read = db.with_conn(|c| {
        Ok((
            tool_calls(c, &["office_export"], from)?,
            tool_calls(
                c,
                &["vault_export", "vault_export_pdf", "convert_from_markdown"],
                from,
            )?,
        ))
    });
    match read {
        Ok((0, 0)) => Measure::not_measured(
            "office_files",
            LABEL,
            Unit::Percent,
            Better::Up,
            "no export was made in the window",
        ),
        Ok((office, plain)) => Measure::new(
            "office_files",
            LABEL,
            Unit::Percent,
            Better::Up,
            office as f64 * 100.0 / (office + plain) as f64,
            format!(
                "{office} office exports against {plain} plain note exports; answers given as text where a file was wanted are not measured"
            ),
        ),
        Err(e) => failed("office_files", LABEL, Unit::Percent, Better::Up, &e),
    }
}

fn skills_used(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "Skills loaded";
    let from = since_text(i);
    let read = db.with_conn(|c| {
        c.query_row(
            "SELECT COUNT(*), COUNT(DISTINCT skill_name) FROM skill_invocations WHERE loaded_at >= ?1",
            params![from],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )
        .map_err(Into::into)
    });
    match read {
        Ok((loads, distinct)) => Measure::new(
            "skills_used",
            LABEL,
            Unit::Count,
            Better::Neither,
            loads as f64,
            format!("{loads} loads across {distinct} different skills"),
        ),
        Err(e) => failed("skills_used", LABEL, Unit::Count, Better::Neither, &e),
    }
}

/// Skills made and retired, from the append-only audit file at the skills root.
fn skills_churn(i: &Inputs) -> Measure {
    const LABEL: &str = "Skills made, retired";
    let Some(dir) = &i.skills_dir else {
        return Measure::not_measured(
            "skills_churn",
            LABEL,
            Unit::Count,
            Better::Neither,
            "no skills folder on this install",
        );
    };
    let Ok(text) = std::fs::read_to_string(dir.join(crate::skill_audit::AUDIT_FILE)) else {
        return Measure::not_measured(
            "skills_churn",
            LABEL,
            Unit::Count,
            Better::Neither,
            "no skill audit trail yet",
        );
    };
    let from = i.now - Duration::days(i.window_days);
    let (mut made, mut retired) = (0, 0);
    for entry in text
        .lines()
        .filter_map(|l| serde_json::from_str::<crate::skill_audit::AuditEntry>(l).ok())
    {
        let recent = DateTime::parse_from_rfc3339(&entry.ts).is_ok_and(|t| t >= from);
        if !recent {
            continue;
        }
        match entry.disposition {
            crate::skill_audit::Disposition::Adopted if entry.version <= 1 => made += 1,
            crate::skill_audit::Disposition::Deleted => retired += 1,
            _ => {}
        }
    }
    Measure::new(
        "skills_churn",
        LABEL,
        Unit::Count,
        Better::Neither,
        made as f64,
        format!("{made} made and {retired} retired in the window, from the skill audit trail"),
    )
}

/// Tools HQ made for itself that were used in the window. Counts only: no tool is named, and the
/// note stays on this device (`docs/security/SELF_MADE_TOOLS.md`).
fn self_tools(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "Self-made tools used";
    match hq_db::self_tools::tally(db, since(i)) {
        Ok(t) if t.approved == 0 => Measure::not_measured(
            "self_tools",
            LABEL,
            Unit::Count,
            Better::Up,
            "HQ has made no tools yet",
        ),
        Ok(t) => Measure::new(
            "self_tools",
            LABEL,
            Unit::Count,
            Better::Up,
            t.used_since as f64,
            format!(
                "{} made, {} on, {} switched themselves off unused; {} runs in all, {} of them failed",
                t.approved, t.on, t.idled, t.runs, t.failures
            ),
        ),
        Err(e) => failed("self_tools", LABEL, Unit::Count, Better::Up, &e),
    }
}

/// How often the topic router, working blind, picked the topic the owner then sent from. Counts
/// only. Needs `topics.route` on `shadow` or `card`; it is the number that decides whether the card
/// may be turned on.
fn topic_route(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "Topic router, blind guess right";
    let from = i.now - Duration::days(i.window_days);
    match db.with_conn(|c| hq_db::topics::route::stats(c, from)) {
        Ok(s) if s.routed == 0 => Measure::not_measured(
            "topic_route",
            LABEL,
            Unit::Percent,
            Better::Up,
            "the router has not run (topics.route is off, or no message was sent from the main chat since it was on)",
        ),
        Ok(s) => {
            let shape = format!(
                "{} routed: {} certain, {} confident, {} maybe, {} none; median {} ms, slowest 5% {} ms",
                s.routed, s.certain, s.confident, s.maybe, s.none, s.p50_ms, s.p95_ms
            );
            if s.labelled == 0 {
                Measure::not_measured(
                    "topic_route",
                    LABEL,
                    Unit::Percent,
                    Better::Up,
                    &format!("no message sent from inside a topic yet to check against; {shape}"),
                )
            } else {
                Measure::new(
                    "topic_route",
                    LABEL,
                    Unit::Percent,
                    Better::Up,
                    100.0 * s.labelled_right as f64 / s.labelled as f64,
                    format!(
                        "{} of {} messages sent from a topic; {shape}",
                        s.labelled_right, s.labelled
                    ),
                )
            }
        }
        Err(e) => failed("topic_route", LABEL, Unit::Percent, Better::Up, &e),
    }
}

/// What the tidy-up did in the last seven days while the owner was away, and what it cost in model
/// calls. Counts only: the numbers that say whether it is running and staying inside its cap.
fn topic_tidy(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "Messages tidied into topics while away, 7 days";
    match db.with_conn(|c| hq_db::topics::tidy::week(c, i.now)) {
        Ok(w) if w.messages == 0 && w.filed == 0 && w.classify_calls == 0 => Measure::not_measured(
            "topic_tidy",
            LABEL,
            Unit::Count,
            Better::Up,
            "the tidy-up has not run (Topics or topics.classify is off, or the chat was never quiet with six or more unsorted messages)",
        ),
        Ok(w) => Measure::new(
            "topic_tidy",
            LABEL,
            Unit::Count,
            Better::Up,
            w.messages as f64,
            format!(
                "{} messages into {} topics, {} more filed under your topics; {} sorting calls (busiest day {}), {} summary calls",
                w.messages,
                w.topics,
                w.filed,
                w.classify_calls,
                w.busiest_day_calls,
                w.summary_calls
            ),
        ),
        Err(e) => failed("topic_tidy", LABEL, Unit::Count, Better::Up, &e),
    }
}

fn unused_tools(db: &Database, i: &Inputs) -> Measure {
    const LABEL: &str = "Registered tools not called in 14 days";
    let Some(registered) = &i.registered_tools else {
        return Measure::not_measured(
            "unused_tools",
            LABEL,
            Unit::Count,
            Better::Down,
            "this run had no tool registry to compare against",
        );
    };
    let from = (i.now - Duration::days(UNUSED_DAYS)).timestamp();
    let used: anyhow::Result<BTreeSet<String>> = db.with_conn(|c| {
        let mut stmt =
            c.prepare("SELECT DISTINCT tool_name FROM tool_usage WHERE timestamp >= ?1")?;
        let names = stmt
            .query_map(params![from], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(names)
    });
    let used = match used {
        Ok(u) => u,
        Err(e) => return failed("unused_tools", LABEL, Unit::Count, Better::Down, &e),
    };
    let mut idle: Vec<&String> = registered.iter().filter(|t| !used.contains(*t)).collect();
    idle.sort();
    let listed: Vec<&str> = idle
        .iter()
        .take(UNUSED_LISTED)
        .map(|s| s.as_str())
        .collect();
    let more = idle.len().saturating_sub(UNUSED_LISTED);
    Measure::new(
        "unused_tools",
        LABEL,
        Unit::Count,
        Better::Down,
        idle.len() as f64,
        format!(
            "{} of {} registered tools; first: {}{}",
            idle.len(),
            registered.len(),
            listed.join(", "),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            }
        ),
    )
}
