//! The approvals census by source: what asked the owner, how often, what they answered and how
//! long it waited, plus the load figures the briefs quote (asks per helper-hour, pings per
//! away-hour). Workstream WA0 of the 2026-12-20 walk-away brief.
//!
//! This is the number to read before and after any change that is meant to cut asks. It reads
//! tables HQ already keeps, on this device:
//!
//! - exact-call approvals (`approval_decisions`, plus `owner_approvals` for those still waiting),
//! - helper dialog alerts (`dialog_alerts`),
//! - sandbox grants the owner had to decide (`sandbox_grants`),
//! - `ask_owner` questions (`owner_asks`),
//! - the other action-needed inbox items (merges, publishes, sign-ins: `value_items`),
//! - the policy escalations helpers raised (`harness_session_events`).
//!
//! Privacy: counts, wait seconds, tool names, kinds, stripped command shapes (program and leading
//! subcommand words, `approval_decisions::shape_of`) and closed folder classes. Never an
//! argument value, a path, a message or a title. Nothing here is sent anywhere.

use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_core::approval_load::ApprovalLoad;
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::Database;

/// Longest window the census reads; the call rows are kept 30 days.
pub const MAX_DAYS: i64 = 30;
/// Command shapes listed, most asked first. High enough to name every one in practice, so the
/// asks behind `host_run` add up; a cap only so a stray window cannot return thousands.
const MAX_SHAPES: usize = 200;
/// A running helper that has not updated for this long is counted only to its last update, so a
/// session nobody closed does not add hours forever.
const STALE_RUNNING_SECS: i64 = 6 * 3600;

// Stored times come in two shapes (SQLite `datetime` text and RFC 3339), so every comparison reads
// them as `CAST(strftime('%s', col) AS INTEGER)`. The statements below spell that out instead of
// building it with `format!`: no SQL text here is assembled from anything.

/// One kind of thing that asked the owner. Where a source cannot tell a yes from a no (a dialog
/// answer is the helper's own option text), `approved` and `declined` stay 0 and `answered`
/// carries the count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceRow {
    /// `approval`, `dialog`, `sandbox_grant`, `owner_ask` or `other_gate`.
    pub source: &'static str,
    /// The tool, dialog kind, capability, risk class or producer.
    pub detail: String,
    pub asked: usize,
    pub answered: usize,
    pub approved: usize,
    pub declined: usize,
    pub expired: usize,
    pub waiting: usize,
    /// Seconds the answered ones waited, summed.
    pub wait_secs: i64,
}

impl SourceRow {
    fn new(source: &'static str, detail: String) -> Self {
        Self {
            source,
            detail,
            asked: 0,
            answered: 0,
            approved: 0,
            declined: 0,
            expired: 0,
            waiting: 0,
            wait_secs: 0,
        }
    }
}

/// One command shape of `host_run`, the biggest single source of asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShapeRow {
    pub shape: String,
    pub folder_class: String,
    pub asked: usize,
    pub approved: usize,
    pub declined: usize,
    pub expired: usize,
    pub wait_secs: i64,
}

/// The whole census for one window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SourceCensus {
    pub days: i64,
    /// Every ask in the window, over all sources.
    pub total_asks: usize,
    /// Most asked first.
    pub sources: Vec<SourceRow>,
    /// `host_run` command shapes, most asked first.
    pub host_run_shapes: Vec<ShapeRow>,
    /// The tools a connected agent's cards asked to run, most asked first.
    pub connector_tools: Vec<(String, usize)>,
    /// Policy escalations helpers raised, by dialog kind (`command`, `edit`, `path`, `unknown`).
    pub escalations: Vec<(String, usize)>,
    pub load: LoadView,
}

/// [`ApprovalLoad`] with its two rates worked out, for the JSON a tool returns.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LoadView {
    #[serde(flatten)]
    pub counts: ApprovalLoad,
    pub asks_per_helper_hour: Option<f64>,
    pub pings_per_away_hour: Option<f64>,
}

impl LoadView {
    fn of(counts: ApprovalLoad) -> Self {
        Self {
            asks_per_helper_hour: counts.asks_per_helper_hour().map(round2),
            pings_per_away_hour: counts.pings_per_away_hour().map(round2),
            counts,
        }
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// The census for the last `days` days (1 to [`MAX_DAYS`]) ending at `now`.
pub fn census(db: &Database, days: i64, now: DateTime<Utc>) -> Result<SourceCensus> {
    let days = days.clamp(1, MAX_DAYS);
    let to = now.timestamp();
    let from = to - days * 86_400;
    db.with_conn(|c| {
        let mut sources = Vec::new();
        approvals(c, from, &mut sources)?;
        dialogs(c, from, &mut sources)?;
        grants(c, from, to, &mut sources)?;
        asks(c, from, to, &mut sources)?;
        other_gates(c, from, &mut sources)?;
        sources.sort_by(|a, b| {
            b.asked
                .cmp(&a.asked)
                .then_with(|| a.source.cmp(b.source))
                .then_with(|| a.detail.cmp(&b.detail))
        });
        let total_asks = sources.iter().map(|s| s.asked).sum();
        Ok(SourceCensus {
            days,
            total_asks,
            sources,
            host_run_shapes: host_run_shapes(c, from)?,
            connector_tools: connector_tools(c, from)?,
            escalations: escalations(c, from)?,
            load: LoadView::of(load_on(c, from, to, total_asks)?),
        })
    })
}

/// Just the load for the last `hours` hours: what a brief quotes.
pub fn load(db: &Database, hours: i64, now: DateTime<Utc>) -> Result<ApprovalLoad> {
    let to = now.timestamp();
    let from = to - hours.max(1) * 3600;
    db.with_conn(|c| {
        let mut sources = Vec::new();
        approvals(c, from, &mut sources)?;
        dialogs(c, from, &mut sources)?;
        grants(c, from, to, &mut sources)?;
        asks(c, from, to, &mut sources)?;
        other_gates(c, from, &mut sources)?;
        let total = sources.iter().map(|s| s.asked).sum();
        load_on(c, from, to, total)
    })
}

fn push(
    rows: &mut Vec<SourceRow>,
    source: &'static str,
    detail: String,
    f: impl Fn(&mut SourceRow),
) {
    let mut row = SourceRow::new(source, detail);
    f(&mut row);
    rows.push(row);
}

fn n(v: i64) -> usize {
    usize::try_from(v.max(0)).unwrap_or(0)
}

/// Exact-call approvals: decided ones from the decision log, still-waiting ones from the call
/// log. A decision counts at the time it was asked.
fn approvals(c: &Connection, from: i64, out: &mut Vec<SourceRow>) -> Result<()> {
    let mut stmt = c.prepare(
        "SELECT tool,
                SUM(verdict = 'approved'), SUM(verdict = 'declined'), SUM(verdict = 'expired'),
                COALESCE(SUM(seconds_waited), 0)
           FROM approval_decisions WHERE CAST(strftime('%s', asked_at) AS INTEGER) >= ?1
          GROUP BY tool",
    )?;
    let rows = stmt.query_map(params![from], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })?;
    for row in rows {
        let (tool, yes, no, gone, wait) = row?;
        push(out, "approval", tool, |s| {
            s.approved = n(yes);
            s.declined = n(no);
            s.expired = n(gone);
            s.answered = s.approved + s.declined;
            s.asked = s.answered + s.expired;
            s.wait_secs = wait;
        });
    }
    let mut stmt = c.prepare(
        "SELECT o.tool, COUNT(*) FROM owner_approvals o JOIN value_items v ON v.id = o.item_id
          WHERE CAST(strftime('%s', o.created_at) AS INTEGER) >= ?1
            AND v.state IN ('pending', 'routed', 'delivered')
            AND NOT EXISTS (SELECT 1 FROM approval_decisions d WHERE d.item_id = o.item_id)
          GROUP BY o.tool",
    )?;
    let waiting = stmt
        .query_map(params![from], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (tool, count) in waiting {
        match out
            .iter_mut()
            .find(|s| s.source == "approval" && s.detail == tool)
        {
            Some(row) => {
                row.waiting += n(count);
                row.asked += n(count);
            }
            None => push(out, "approval", tool, |s| {
                s.waiting = n(count);
                s.asked = n(count);
            }),
        }
    }
    Ok(())
}

/// Helper dialog alerts by kind (`command`, `edit`, `path`, `question`, `trust`, `other`).
fn dialogs(c: &Connection, from: i64, out: &mut Vec<SourceRow>) -> Result<()> {
    let mut stmt = c.prepare(
        "SELECT kind, COUNT(*), SUM(answered_at IS NOT NULL),
                COALESCE(SUM(CASE WHEN answered_at IS NOT NULL
                    THEN CAST(strftime('%s', answered_at) AS INTEGER)
                       - CAST(strftime('%s', created_at) AS INTEGER) END), 0)
           FROM dialog_alerts WHERE CAST(strftime('%s', created_at) AS INTEGER) >= ?1
          GROUP BY kind",
    )?;
    let rows = stmt
        .query_map(params![from], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (kind, total, done, wait) in rows {
        push(out, "dialog", kind, |s| {
            s.asked = n(total);
            s.answered = n(done);
            s.waiting = n(total - done);
            s.wait_secs = wait.max(0);
        });
    }
    Ok(())
}

/// Sandbox grants the owner had to decide, or still has to: by capability. A grant HQ's policy
/// settled alone is not an ask.
fn grants(c: &Connection, from: i64, to: i64, out: &mut Vec<SourceRow>) -> Result<()> {
    let _ = to;
    let mut stmt = c.prepare(
        "SELECT capability,
                COUNT(*),
                SUM(state IN ('active', 'revoked', 'expired')),
                SUM(state IN ('declined', 'refused')),
                SUM(state = 'pending'),
                COALESCE(SUM(CASE WHEN decided_at IS NOT NULL THEN decided_at - requested_at END), 0)
           FROM sandbox_grants
          WHERE requested_at >= ?1 AND (decided_by = 'owner' OR state = 'pending')
            AND capability <> 'profile'
          GROUP BY capability",
    )?;
    let rows = stmt
        .query_map(params![from], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (capability, total, yes, no, pending, wait) in rows {
        push(out, "sandbox_grant", capability, |s| {
            s.asked = n(total);
            s.approved = n(yes);
            s.declined = n(no);
            s.waiting = n(pending);
            s.answered = s.approved + s.declined;
            s.wait_secs = wait.max(0);
        });
    }
    Ok(())
}

/// `ask_owner` questions by risk class.
fn asks(c: &Connection, from: i64, to: i64, out: &mut Vec<SourceRow>) -> Result<()> {
    let mut stmt = c.prepare(
        "SELECT risk, COUNT(*),
                SUM(answers_json IS NOT NULL),
                SUM(answers_json IS NULL AND expires_at < ?2),
                COALESCE(SUM(CASE WHEN answered_at IS NOT NULL THEN answered_at - created_at END), 0)
           FROM owner_asks WHERE created_at >= ?1 GROUP BY risk",
    )?;
    let rows = stmt
        .query_map(params![from, to], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (risk, total, done, gone, wait) in rows {
        push(out, "owner_ask", risk, |s| {
            s.asked = n(total);
            s.answered = n(done);
            s.expired = n(gone);
            s.waiting = n(total - done - gone);
            s.wait_secs = wait.max(0);
        });
    }
    Ok(())
}

/// Action-needed inbox items no other table above covers (merges, publishes, sign-ins, access),
/// by the producer that raised them. Producers are fixed words (`session-merge`).
fn other_gates(c: &Connection, from: i64, out: &mut Vec<SourceRow>) -> Result<()> {
    let mut stmt = c.prepare(
        "SELECT v.source_task, COUNT(*),
                SUM(v.state = 'engaged'), SUM(v.state = 'dismissed'), SUM(v.state = 'expired'),
                COALESCE(SUM(CASE WHEN v.state = 'engaged' AND v.engaged_at IS NOT NULL
                    THEN CAST(strftime('%s', v.engaged_at) AS INTEGER)
                       - CAST(strftime('%s', v.created_at) AS INTEGER) END), 0)
           FROM value_items v
          WHERE v.kind = 'action_needed'
            AND CAST(strftime('%s', v.created_at) AS INTEGER) >= ?1
            AND v.source_task <> 'sandbox-grants'
            AND v.id NOT IN (SELECT item_id FROM owner_approvals)
            AND v.id NOT IN (SELECT item_id FROM dialog_alerts)
            AND v.id NOT IN (SELECT item_id FROM owner_asks WHERE item_id IS NOT NULL)
          GROUP BY v.source_task",
    )?;
    let rows = stmt
        .query_map(params![from], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (producer, total, yes, dismissed, gone, wait) in rows {
        push(out, "other_gate", producer, |s| {
            s.asked = n(total);
            s.answered = n(yes + dismissed);
            s.approved = n(yes);
            s.declined = n(dismissed);
            s.expired = n(gone);
            s.waiting = n(total - yes - dismissed - gone);
            s.wait_secs = wait.max(0);
        });
    }
    Ok(())
}

/// The commands behind `host_run` asks, by stripped shape and folder class.
fn host_run_shapes(c: &Connection, from: i64) -> Result<Vec<ShapeRow>> {
    let mut stmt = c.prepare(
        "SELECT shape, folder_class, COUNT(*),
                SUM(verdict = 'approved'), SUM(verdict = 'declined'), SUM(verdict = 'expired'),
                COALESCE(SUM(seconds_waited), 0)
           FROM approval_decisions
          WHERE tool = 'host_run' AND CAST(strftime('%s', asked_at) AS INTEGER) >= ?1
          GROUP BY shape, folder_class
          ORDER BY COUNT(*) DESC, shape ASC, folder_class ASC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![from, MAX_SHAPES as i64], |r| {
            Ok(ShapeRow {
                shape: r.get(0)?,
                folder_class: r.get(1)?,
                asked: n(r.get(2)?),
                approved: n(r.get(3)?),
                declined: n(r.get(4)?),
                expired: n(r.get(5)?),
                wait_secs: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Which tools the connector's cards were for. A card's key is
/// `connector:<grant>:<tool>:<digest of the arguments>`; only the tool's name is read out.
fn connector_tools(c: &Connection, from: i64) -> Result<Vec<(String, usize)>> {
    let mut stmt = c.prepare(
        "SELECT dedup_key FROM value_items
          WHERE kind = 'action_needed' AND source_task = 'mcp-connector'
            AND CAST(strftime('%s', created_at) AS INTEGER) >= ?1",
    )?;
    let keys = stmt
        .query_map(params![from], |r| r.get::<_, Option<String>>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for key in keys.into_iter().flatten() {
        if let Some(tool) = key.split(':').nth(2).filter(|t| !t.is_empty()) {
            *counts.entry(tool.to_string()).or_default() += 1;
        }
    }
    let mut out: Vec<(String, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(out)
}

/// Escalated policy decisions by dialog kind: what helpers' command policies left to the owner.
fn escalations(c: &Connection, from: i64) -> Result<Vec<(String, usize)>> {
    let mut stmt = c.prepare(
        "SELECT CASE WHEN json_extract(detail, '$.kind') IN ('command', 'edit', 'path')
                     THEN json_extract(detail, '$.kind') ELSE 'unknown' END AS dialog_kind,
                COUNT(*)
           FROM harness_session_events
          WHERE kind = 'policy_decision' AND json_valid(detail)
            AND json_extract(detail, '$.outcome') = 'escalated'
            AND CAST(strftime('%s', created_at) AS INTEGER) >= ?1
          GROUP BY dialog_kind ORDER BY COUNT(*) DESC, dialog_kind ASC",
    )?;
    let rows = stmt
        .query_map(params![from], |r| {
            Ok((r.get::<_, String>(0)?, n(r.get(1)?)))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The load figures for `[from, to]` (epoch seconds), given the asks already counted.
fn load_on(c: &Connection, from: i64, to: i64, asks: usize) -> Result<ApprovalLoad> {
    let (away_hours, pings) = away(c, from, to)?;
    Ok(ApprovalLoad {
        window_hours: ((to - from) / 3600).max(1),
        asks,
        helper_hours: helper_hours(c, from, to)?,
        away_hours,
        pings,
    })
}

/// Hours helper sessions were alive in the window. A session counts from its start to its last
/// update, or to `to` while it still runs and was updated within [`STALE_RUNNING_SECS`].
fn helper_hours(c: &Connection, from: i64, to: i64) -> Result<f64> {
    let mut stmt = c.prepare(
        "SELECT CAST(strftime('%s', created_at) AS INTEGER),
                CAST(strftime('%s', updated_at) AS INTEGER), status
           FROM harness_sessions
          WHERE CAST(strftime('%s', updated_at) AS INTEGER) >= ?1 OR status = 'running'",
    )?;
    let rows = stmt
        .query_map(params![from], |r| {
            Ok((
                r.get::<_, Option<i64>>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut secs = 0i64;
    for (start, updated, status) in rows {
        let (Some(start), Some(updated)) = (start, updated) else {
            continue;
        };
        let end = if status == "running" && to - updated <= STALE_RUNNING_SECS {
            to
        } else {
            updated.min(to)
        };
        let (a, b) = (start.max(from), end);
        if b > a {
            secs += b - a;
        }
    }
    Ok(secs as f64 / 3600.0)
}

/// Away-hours in the window and the pings raised in them. An hour is away when the owner sent no
/// chat message and opened no inbox item in it (hours are clock hours, UTC).
fn away(c: &Connection, from: i64, to: i64) -> Result<(u32, usize)> {
    let mut active: std::collections::BTreeSet<i64> = std::collections::BTreeSet::new();
    let mut take = |sql: &str| -> Result<()> {
        let mut stmt = c.prepare(sql)?;
        for t in stmt.query_map(params![from, to], |r| r.get::<_, Option<i64>>(0))? {
            if let Some(t) = t? {
                active.insert(t.div_euclid(3600));
            }
        }
        Ok(())
    };
    take(
        "SELECT CAST(strftime('%s', created_at) AS INTEGER) AS t FROM chat_messages
          WHERE role = 'user' AND t >= ?1 AND t <= ?2",
    )?;
    take(
        "SELECT CAST(strftime('%s', engaged_at) AS INTEGER) AS t FROM value_items
          WHERE engaged_at IS NOT NULL AND t >= ?1 AND t <= ?2",
    )?;
    let first = from.div_euclid(3600);
    let last = to.div_euclid(3600);
    let hours: Vec<i64> = (first..=last).collect();
    let away_hours = hours.iter().filter(|h| !active.contains(h)).count();
    let mut stmt = c.prepare(
        "SELECT CAST(strftime('%s', created_at) AS INTEGER) AS t FROM value_items
          WHERE kind = 'action_needed' AND t >= ?1 AND t <= ?2",
    )?;
    let mut pings = 0usize;
    for t in stmt.query_map(params![from, to], |r| r.get::<_, Option<i64>>(0))? {
        if let Some(t) = t?
            && !active.contains(&t.div_euclid(3600))
        {
            pings += 1;
        }
    }
    Ok((u32::try_from(away_hours).unwrap_or(u32::MAX), pings))
}

#[cfg(test)]
mod tests;
