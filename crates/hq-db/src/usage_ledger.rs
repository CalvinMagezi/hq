//! Reads and housekeeping over the spend ledger (`task_outcomes` and its `usage_daily` rollup).
//! Shared by `hq usage`, reconciliation and, later, budgets and forecasts, so every reader
//! counts a call the same way.

use anyhow::Result;
use chrono::{Datelike, TimeZone, Utc};
use hq_core::config::{Budget, BudgetAction, BudgetPeriod, BudgetScope};
use rusqlite::{Connection, params};
use serde::Serialize;

const SECS_PER_DAY: i64 = 86_400;

/// Which column the ledger is grouped by.
#[derive(Clone, Copy)]
pub enum GroupBy {
    Model,
    Provider,
    Origin,
    Day,
    DayAndModel,
}

impl GroupBy {
    fn key_sql(self) -> &'static str {
        match self {
            GroupBy::Model => "model",
            GroupBy::Provider => "provider",
            GroupBy::Origin => "origin",
            GroupBy::Day => "date(recorded_at, 'unixepoch')",
            GroupBy::DayAndModel => "date(recorded_at, 'unixepoch') || '  ' || model",
        }
    }

    /// The same key over a `usage_daily` row, which already carries the day as text.
    fn rolled_key_sql(self) -> &'static str {
        match self {
            GroupBy::Model => "model",
            GroupBy::Provider => "provider",
            GroupBy::Origin => "origin",
            GroupBy::Day => "day",
            GroupBy::DayAndModel => "day || '  ' || model",
        }
    }
}

/// Calls, tokens and cost for one group. `unpriced_calls` are calls whose cost is unknown, not zero.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageRow {
    pub key: String,
    pub calls: i64,
    pub failed_calls: i64,
    pub unpriced_calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    /// Tokens stored in the provider's cache, which Anthropic charges more for than plain input.
    /// A coding agent's `input_tokens` leaves them out.
    pub cache_write_tokens: i64,
    /// Already counted inside `output_tokens`.
    pub reasoning_tokens: i64,
    pub cost_usd: f64,
    /// The part of `cost_usd` that is an estimate at list price (a Copilot allowance), not a
    /// billed figure.
    pub estimated_usd: f64,
}

impl UsageRow {
    /// Share of prompt tokens served from the provider's cache, when any prompt was sent.
    pub fn cache_hit_rate(&self) -> Option<f64> {
        (self.input_tokens > 0).then(|| self.cache_read_tokens as f64 / self.input_tokens as f64)
    }
}

pub fn sum_rows(rows: &[UsageRow]) -> UsageRow {
    rows.iter().fold(UsageRow::default(), |acc, r| UsageRow {
        key: acc.key,
        calls: acc.calls + r.calls,
        failed_calls: acc.failed_calls + r.failed_calls,
        unpriced_calls: acc.unpriced_calls + r.unpriced_calls,
        input_tokens: acc.input_tokens + r.input_tokens,
        output_tokens: acc.output_tokens + r.output_tokens,
        cache_read_tokens: acc.cache_read_tokens + r.cache_read_tokens,
        cache_write_tokens: acc.cache_write_tokens + r.cache_write_tokens,
        reasoning_tokens: acc.reasoning_tokens + r.reasoning_tokens,
        cost_usd: acc.cost_usd + r.cost_usd,
        estimated_usd: acc.estimated_usd + r.estimated_usd,
    })
}

/// Spend and tokens grouped by `group` from `since` (unix seconds) on.
///
/// Raw rows older than the ledger's retention are folded into `usage_daily` by `rollup_and_prune`
/// and deleted, so this reads both: a report reaching back past retention still adds up. A rolled
/// up day counts whole (the fold keeps no time of day), so when `since` falls inside a folded day
/// that day's earlier calls are included too. The fold does not keep which calls were estimates,
/// so `estimated_usd` covers raw rows only.
pub fn grouped_usage(conn: &Connection, since: i64, group: GroupBy) -> Result<Vec<UsageRow>> {
    let sql = format!(
        "WITH src(k, calls, failed, unpriced, input, output, cache_read, cost, reasoning, estimated, cache_write) AS (
            SELECT {key}, 1, success = 0, cost_source = 'unpriced',
                   COALESCE(input_tokens, 0), COALESCE(output_tokens, 0),
                   COALESCE(cache_read_tokens, 0), COALESCE(cost_usd, 0.0),
                   COALESCE(reasoning_tokens, 0),
                   CASE WHEN cost_source = 'estimate' THEN COALESCE(cost_usd, 0.0) ELSE 0.0 END,
                   COALESCE(cache_write_tokens, 0)
            FROM task_outcomes WHERE recorded_at >= ?1
            UNION ALL
            SELECT {rolled_key}, calls, failed_calls, unpriced_calls,
                   COALESCE(input_tokens, 0), COALESCE(output_tokens, 0),
                   COALESCE(cache_read_tokens, 0), COALESCE(cost_usd, 0.0),
                   COALESCE(reasoning_tokens, 0), 0.0, COALESCE(cache_write_tokens, 0)
            FROM usage_daily WHERE day >= date(?1, 'unixepoch')
         )
         SELECT k, SUM(calls), SUM(failed), SUM(unpriced), SUM(input), SUM(output),
                SUM(cache_read), SUM(cost), SUM(reasoning), SUM(estimated), SUM(cache_write)
         FROM src GROUP BY k ORDER BY k",
        key = group.key_sql(),
        rolled_key = group.rolled_key_sql(),
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(params![since], |row| {
            Ok(UsageRow {
                key: row.get(0)?,
                calls: row.get(1)?,
                failed_calls: row.get(2)?,
                unpriced_calls: row.get(3)?,
                input_tokens: row.get(4)?,
                output_tokens: row.get(5)?,
                cache_read_tokens: row.get(6)?,
                cost_usd: row.get(7)?,
                reasoning_tokens: row.get(8)?,
                estimated_usd: row.get(9)?,
                cache_write_tokens: row.get(10)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Dollars recorded for one provider in `[since, until)`, plus how many calls had no known cost.
pub fn provider_spend(
    conn: &Connection,
    provider: &str,
    since: i64,
    until: i64,
) -> Result<(f64, i64)> {
    Ok(conn.query_row(
        "SELECT COALESCE(SUM(cost_usd), 0.0), COALESCE(SUM(cost_source = 'unpriced'), 0)
         FROM task_outcomes
         WHERE provider = ?1 AND recorded_at >= ?2 AND recorded_at < ?3",
        params![provider, since, until],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

/// Start of the UTC day, Monday-based week and month containing `now`: the periods providers
/// such as OpenRouter and Anthropic reset on.
pub fn utc_period_starts(now: i64) -> [(&'static str, i64); 3] {
    let day = now - now.rem_euclid(SECS_PER_DAY);
    let dt = Utc.timestamp_opt(now, 0).single().unwrap_or_default();
    let week = day - i64::from(dt.weekday().num_days_from_monday()) * SECS_PER_DAY;
    let month = Utc
        .with_ymd_and_hms(dt.year(), dt.month(), 1, 0, 0, 0)
        .single()
        .map_or(day, |m| m.timestamp());
    [("today", day), ("this week", week), ("this month", month)]
}

/// What HQ's own ledger recorded for one provider, in dollars, over the current UTC periods.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct LedgerWindows {
    pub today: f64,
    pub week: f64,
    pub month: f64,
    /// Calls this month whose cost HQ could not price, so the figures are a lower bound.
    pub unpriced_calls: i64,
}

pub fn ledger_windows(conn: &Connection, provider: &str, now: i64) -> Result<LedgerWindows> {
    let [(_, day), (_, week), (_, month)] = utc_period_starts(now);
    let until = now + 1;
    let (today, _) = provider_spend(conn, provider, day, until)?;
    let (week_usd, _) = provider_spend(conn, provider, week, until)?;
    let (month_usd, unpriced) = provider_spend(conn, provider, month, until)?;
    Ok(LedgerWindows {
        today,
        week: week_usd,
        month: month_usd,
        unpriced_calls: unpriced,
    })
}

/// Tokens sent to and read from one provider over the current UTC periods.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
pub struct LedgerTokens {
    pub today: i64,
    pub week: i64,
}

pub fn ledger_tokens(conn: &Connection, provider: &str, now: i64) -> Result<LedgerTokens> {
    let [(_, day), (_, week), _] = utc_period_starts(now);
    let since = |from: i64| -> Result<i64> {
        Ok(conn.query_row(
            "SELECT COALESCE(SUM(COALESCE(input_tokens, 0) + COALESCE(output_tokens, 0)), 0)
             FROM task_outcomes WHERE provider = ?1 AND recorded_at >= ?2 AND recorded_at <= ?3",
            rusqlite::params![provider, from, now],
            |row| row.get(0),
        )?)
    };
    Ok(LedgerTokens {
        today: since(day)?,
        week: since(week)?,
    })
}

/// Start and end (exclusive) of the UTC period containing `now`.
pub fn period_bounds(period: BudgetPeriod, now: i64) -> (i64, i64) {
    let [(_, day), (_, week), (_, month)] = utc_period_starts(now);
    match period {
        BudgetPeriod::Day => (day, day + SECS_PER_DAY),
        BudgetPeriod::Week => (week, week + 7 * SECS_PER_DAY),
        BudgetPeriod::Month => {
            let dt = Utc.timestamp_opt(month, 0).single().unwrap_or_default();
            let (y, m) = if dt.month() == 12 {
                (dt.year() + 1, 1)
            } else {
                (dt.year(), dt.month() + 1)
            };
            let next = Utc
                .with_ymd_and_hms(y, m, 1, 0, 0, 0)
                .single()
                .map_or(month, |t| t.timestamp());
            (month, next)
        }
    }
}

fn scope_clause(scope: &BudgetScope) -> (&'static str, Option<&str>) {
    match scope {
        // Coding agents' own usage is list-price equivalent and often a flat subscription, so it never
        // counts against a budget that covers everything; `origin:harness` budgets it on purpose.
        BudgetScope::Global => ("AND origin != 'harness'", None),
        BudgetScope::Provider(v) => ("AND provider = ?3", Some(v)),
        // The provider may report a dated snapshot of the model that was asked for.
        BudgetScope::Model(v) => ("AND (model = ?3 OR model LIKE ?3 || '-%')", Some(v)),
        BudgetScope::Origin(v) => ("AND (origin = ?3 OR origin LIKE ?3 || '.%')", Some(v)),
    }
}

/// Dollars recorded for the calls a budget scope covers in `[since, until)`. Unpriced calls add
/// nothing here: their cost is unknown, which the gate handles separately.
pub fn scope_spend(conn: &Connection, scope: &BudgetScope, since: i64, until: i64) -> Result<f64> {
    let (clause, value) = scope_clause(scope);
    let sql = format!(
        "SELECT COALESCE(SUM(cost_usd), 0.0) FROM task_outcomes
         WHERE recorded_at >= ?1 AND recorded_at < ?2 {clause}"
    );
    Ok(match value {
        Some(v) => conn.query_row(&sql, params![since, until, v], |r| r.get(0))?,
        None => conn.query_row(&sql, params![since, until], |r| r.get(0))?,
    })
}

/// Spend per hour for the calls a scope covers, as `(hour start, dollars)`, oldest first.
pub fn spend_by_hour(
    conn: &Connection,
    scope: &BudgetScope,
    since: i64,
    until: i64,
) -> Result<Vec<(i64, f64)>> {
    let (clause, value) = scope_clause(scope);
    let sql = format!(
        "SELECT recorded_at / 3600 * 3600 AS hour, SUM(cost_usd) FROM task_outcomes
         WHERE recorded_at >= ?1 AND recorded_at < ?2 {clause}
         GROUP BY hour ORDER BY hour"
    );
    let map = |r: &rusqlite::Row| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?));
    let mut stmt = conn.prepare(&sql)?;
    let rows = match value {
        Some(v) => stmt
            .query_map(params![since, until, v], map)?
            .collect::<rusqlite::Result<Vec<_>>>()?,
        None => stmt
            .query_map(params![since, until], map)?
            .collect::<rusqlite::Result<Vec<_>>>()?,
    };
    Ok(rows)
}

/// The groups that cost the most since `since`, biggest first.
pub fn top_drivers(
    conn: &Connection,
    group: GroupBy,
    since: i64,
    limit: usize,
) -> Result<Vec<UsageRow>> {
    let mut rows = grouped_usage(conn, since, group)?;
    rows.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd));
    rows.truncate(limit);
    Ok(rows)
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BudgetState {
    Ok,
    /// Past the lowest alert threshold.
    Warning,
    Exceeded,
}

pub fn classify(spent: f64, limit: f64, soft_pct: &[u8]) -> BudgetState {
    let pct = spent / limit * 100.0;
    if pct >= 100.0 {
        BudgetState::Exceeded
    } else if soft_pct.iter().any(|t| pct >= f64::from(*t)) {
        BudgetState::Warning
    } else {
        BudgetState::Ok
    }
}

/// One budget measured against the ledger right now.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BudgetStatus {
    pub name: String,
    pub scope: String,
    pub period: BudgetPeriod,
    pub action: BudgetAction,
    pub limit_usd: f64,
    pub spent_usd: f64,
    pub pct: f64,
    pub state: BudgetState,
    pub period_start: i64,
    pub resets_at: i64,
}

pub fn budget_status(conn: &Connection, budget: &Budget, now: i64) -> Result<BudgetStatus> {
    let (start, end) = period_bounds(budget.period, now);
    let spent = scope_spend(conn, &budget.scope, start, end)?;
    Ok(BudgetStatus {
        name: budget.name.clone(),
        scope: budget.scope.to_string(),
        period: budget.period,
        action: budget.action,
        limit_usd: budget.limit_usd,
        spent_usd: spent,
        pct: spent / budget.limit_usd * 100.0,
        state: classify(spent, budget.limit_usd, &budget.soft_pct),
        period_start: start,
        resets_at: end,
    })
}

/// Models that ran with no known price, newest first, so a doctor can name them.
pub fn unpriced_models(conn: &Connection, since: i64) -> Result<Vec<(String, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT model, COUNT(*) FROM task_outcomes
         WHERE cost_source = 'unpriced' AND success = 1 AND recorded_at >= ?1
         GROUP BY model ORDER BY COUNT(*) DESC",
    )?;
    let rows = stmt
        .query_map(params![since], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Fold raw rows older than `retain_days` into `usage_daily`, then delete them. One transaction,
/// so a crash cannot count a day twice or drop one. Returns the number of raw rows folded.
pub fn rollup_and_prune(conn: &Connection, now: i64, retain_days: i64) -> Result<usize> {
    let cutoff = now - retain_days * SECS_PER_DAY;
    let tx = crate::write_tx::immediate(conn)?;
    tx.execute(
        "INSERT INTO usage_daily
            (day, provider, model, origin, calls, failed_calls, unpriced_calls, input_tokens,
             output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, cost_usd)
         SELECT date(recorded_at, 'unixepoch'), provider, model, origin, COUNT(*),
                SUM(success = 0), SUM(cost_source = 'unpriced'),
                COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0),
                SUM(cache_read_tokens), SUM(cache_write_tokens), SUM(reasoning_tokens),
                SUM(cost_usd)
         FROM task_outcomes WHERE recorded_at < ?1
         GROUP BY 1, 2, 3, 4
         ON CONFLICT(day, provider, model, origin) DO UPDATE SET
            calls = calls + excluded.calls,
            failed_calls = failed_calls + excluded.failed_calls,
            unpriced_calls = unpriced_calls + excluded.unpriced_calls,
            input_tokens = input_tokens + excluded.input_tokens,
            output_tokens = output_tokens + excluded.output_tokens,
            cache_read_tokens = cache_read_tokens + excluded.cache_read_tokens,
            cache_write_tokens = cache_write_tokens + excluded.cache_write_tokens,
            reasoning_tokens = reasoning_tokens + excluded.reasoning_tokens,
            cost_usd = cost_usd + excluded.cost_usd",
        params![cutoff],
    )?;
    let folded = tx.execute(
        "DELETE FROM task_outcomes WHERE recorded_at < ?1",
        params![cutoff],
    )?;
    tx.commit()?;
    Ok(folded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_outcomes::{TaskOutcome, insert};

    const NOW: i64 = 1_789_905_600;
    const RETAIN_DAYS: i64 = 90;

    fn db() -> Connection {
        crate::test_template::memory()
    }

    fn put(conn: &Connection, at: i64, source: &str, origin: &str, cost: f64, cache: i64) {
        let mut o = TaskOutcome::now("s", 0, "m", "openrouter", "chat");
        o.recorded_at = at;
        o.input_tokens = Some(1000);
        o.output_tokens = Some(10);
        o.cache_read_tokens = cache;
        o.cost_usd = cost;
        o.cost_source = source.into();
        o.origin = origin.into();
        insert(conn, &o).unwrap();
    }

    #[test]
    fn tokens_are_counted_for_one_provider_in_today_and_this_week() {
        let conn = db();
        put(&conn, NOW, "table", "chat", 0.0, 0);
        put(&conn, NOW - 8 * SECS_PER_DAY, "table", "chat", 0.0, 0);
        let used = ledger_tokens(&conn, "openrouter", NOW).unwrap();
        assert_eq!((used.today, used.week), (1010, 1010));
        assert_eq!(ledger_tokens(&conn, "chatgpt", NOW).unwrap().week, 0);
    }

    #[test]
    fn spend_under_an_origin_includes_its_kinds() {
        let conn = db();
        put(&conn, NOW, "table", "chat", 1.0, 0);
        put(&conn, NOW, "table", "chat.auto", 2.0, 0);
        put(&conn, NOW, "table", "chatter", 4.0, 0);
        let scope = BudgetScope::Origin("chat".into());
        assert_eq!(scope_spend(&conn, &scope, NOW, NOW + 1).unwrap(), 3.0);
    }

    #[test]
    fn origin_grouping_counts_unpriced_calls_and_cache_hits() {
        let conn = db();
        put(&conn, NOW - 10, "table", "chat", 0.5, 800);
        put(&conn, NOW - 20, "unpriced", "memory", 0.0, 0);
        let rows = grouped_usage(&conn, NOW - 100, GroupBy::Origin).unwrap();
        let by_key = |k: &str| rows.iter().find(|r| r.key == k).unwrap().clone();
        assert_eq!(by_key("memory").unpriced_calls, 1);
        assert_eq!(by_key("chat").cache_hit_rate(), Some(0.8));
        assert_eq!(by_key("memory").cache_hit_rate(), Some(0.0));
    }

    #[test]
    fn grouped_usage_separates_estimated_dollars_from_billed_ones() {
        let conn = db();
        put(&conn, NOW - 10, "table", "chat", 0.5, 0);
        put(&conn, NOW - 20, "estimate", "chat", 2.0, 0);
        put(&conn, NOW - 30, "flat", "chat", 0.0, 0);
        let rows = grouped_usage(&conn, NOW - 100, GroupBy::Origin).unwrap();
        let chat = rows.iter().find(|r| r.key == "chat").unwrap();
        assert_eq!((chat.cost_usd, chat.estimated_usd), (2.5, 2.0));
        assert_eq!(sum_rows(&rows).estimated_usd, 2.0);
    }

    #[test]
    fn cache_writes_are_counted_before_and_after_the_rollup() {
        let conn = db();
        let mut o = TaskOutcome::now("s", 0, "m", "claude", "harness");
        o.cache_write_tokens = 700;
        for at in [NOW - (RETAIN_DAYS + 5) * SECS_PER_DAY, NOW - 60] {
            o.recorded_at = at;
            insert(&conn, &o).unwrap();
        }
        let written = |c: &Connection| {
            sum_rows(&grouped_usage(c, 0, GroupBy::Origin).unwrap()).cache_write_tokens
        };
        assert_eq!(written(&conn), 1400);
        assert_eq!(rollup_and_prune(&conn, NOW, RETAIN_DAYS).unwrap(), 1);
        assert_eq!(written(&conn), 1400);
    }

    #[test]
    fn rollup_keeps_totals_and_removes_only_old_raw_rows() {
        let conn = db();
        let old = NOW - (RETAIN_DAYS + 5) * SECS_PER_DAY;
        put(&conn, old, "table", "chat", 1.0, 0);
        put(&conn, old + 60, "table", "chat", 2.0, 0);
        put(&conn, NOW - 60, "table", "chat", 4.0, 0);

        assert_eq!(rollup_and_prune(&conn, NOW, RETAIN_DAYS).unwrap(), 2);
        assert_eq!(rollup_and_prune(&conn, NOW, RETAIN_DAYS).unwrap(), 0);

        let rolled: (i64, f64) = conn
            .query_row(
                "SELECT SUM(calls), SUM(cost_usd) FROM usage_daily",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(rolled, (2, 3.0));
        // The report still counts the folded spend: raw 4.0 plus the 3.0 now in `usage_daily`.
        let all = grouped_usage(&conn, 0, GroupBy::Origin).unwrap();
        assert_eq!(sum_rows(&all).cost_usd, 7.0);
        assert_eq!(sum_rows(&all).calls, 3);
        // A report that starts inside the retention window does not reach into the folded days.
        let recent = grouped_usage(&conn, NOW - 30 * SECS_PER_DAY, GroupBy::Day).unwrap();
        assert_eq!(sum_rows(&recent).cost_usd, 4.0);
    }

    #[test]
    fn ledger_windows_split_one_provider_into_utc_periods() {
        let conn = db();
        // NOW is Sunday 2026-09-20 12:00 UTC: the week began Monday the 14th, the month on the 1st.
        put(&conn, NOW - 60, "table", "chat", 1.0, 0);
        put(&conn, NOW - 2 * SECS_PER_DAY, "unpriced", "chat", 0.0, 0);
        put(&conn, NOW - 10 * SECS_PER_DAY, "table", "chat", 4.0, 0);
        put(&conn, NOW - 30 * SECS_PER_DAY, "table", "chat", 8.0, 0);
        let w = ledger_windows(&conn, "openrouter", NOW).unwrap();
        assert_eq!(
            (w.today, w.week, w.month, w.unpriced_calls),
            (1.0, 1.0, 5.0, 1)
        );
        assert_eq!(
            ledger_windows(&conn, "nobody", NOW).unwrap(),
            LedgerWindows::default()
        );
    }

    #[test]
    fn a_budget_is_measured_over_its_own_scope_and_period() {
        let conn = db();
        put(&conn, NOW - 60, "table", "chat", 3.0, 0);
        put(&conn, NOW - 120, "table", "memory", 2.0, 0);
        put(&conn, NOW - 40 * SECS_PER_DAY, "table", "chat", 50.0, 0);
        let mk = |scope: &str, limit: f64| Budget {
            name: "b".into(),
            scope: scope.parse().unwrap(),
            period: BudgetPeriod::Month,
            limit_usd: limit,
            soft_pct: vec![50],
            action: BudgetAction::Block,
            downgrade_model: None,
        };
        let global = budget_status(&conn, &mk("global", 10.0), NOW).unwrap();
        assert_eq!(
            (global.spent_usd, global.state),
            (5.0, BudgetState::Warning)
        );
        let memory = budget_status(&conn, &mk("origin:memory", 2.0), NOW).unwrap();
        assert_eq!(
            (memory.spent_usd, memory.state),
            (2.0, BudgetState::Exceeded)
        );
        let none = budget_status(&conn, &mk("model:other", 1.0), NOW).unwrap();
        assert_eq!((none.spent_usd, none.state), (0.0, BudgetState::Ok));
    }

    #[test]
    fn periods_end_where_the_next_one_starts() {
        let (start, end) = period_bounds(BudgetPeriod::Month, NOW);
        assert_eq!(end - start, 30 * SECS_PER_DAY);
        assert_eq!(
            period_bounds(BudgetPeriod::Week, NOW).1 - period_bounds(BudgetPeriod::Week, NOW).0,
            7 * SECS_PER_DAY
        );
        // December rolls into January of the next year.
        let dec = 1_798_761_600 + 5 * SECS_PER_DAY; // 2027-01-01 + 5d is January; use a December ts below.
        let dec_ts = dec - 20 * SECS_PER_DAY;
        let (s, e) = period_bounds(BudgetPeriod::Month, dec_ts);
        assert_eq!(e - s, 31 * SECS_PER_DAY);
    }

    #[test]
    fn provider_spend_is_bounded_by_the_window() {
        let conn = db();
        put(&conn, NOW - 10, "table", "chat", 0.25, 0);
        put(&conn, NOW - 5 * SECS_PER_DAY, "table", "chat", 9.0, 0);
        let (usd, unpriced) = provider_spend(&conn, "openrouter", NOW - SECS_PER_DAY, NOW).unwrap();
        assert_eq!((usd, unpriced), (0.25, 0));
    }
}
