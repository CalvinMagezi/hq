//! Spend forecasts from the ledger, for the CLI, the web API and later the agent itself.

use anyhow::Result;
use chrono::{DateTime, TimeZone, Utc};
use hq_core::config::{BudgetPeriod, BudgetScope, BudgetsConfig};
use hq_db::Database;
use hq_db::usage_ledger::{
    GroupBy, UsageRow, period_bounds, scope_spend, spend_by_hour, top_drivers,
};
use hq_llm::forecast::{Forecast, SpendEvent, forecast};
use serde::Serialize;

/// Enough history to learn a weekly pattern (it needs 14 days) with room to spare.
const HISTORY_DAYS: i64 = 28;
const SECS_PER_DAY: i64 = 86_400;
const SECS_PER_HOUR: i64 = 3_600;
/// What explains the burn: the last week, top few.
const DRIVER_WINDOW_DAYS: i64 = 7;
const DRIVER_COUNT: usize = 3;

fn utc(ts: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(ts, 0).single().unwrap_or_default()
}

/// Forecast one scope over one period. `limit_usd` is the budget the spend is counting against.
pub fn forecast_scope(
    db: &Database,
    scope: &BudgetScope,
    period: BudgetPeriod,
    limit_usd: Option<f64>,
    now: i64,
) -> Result<Forecast> {
    let (start, end) = period_bounds(period, now);
    let (spent, hourly) = db.with_conn(|conn| {
        let spent = scope_spend(conn, scope, start, end)?;
        let hourly = spend_by_hour(conn, scope, now - HISTORY_DAYS * SECS_PER_DAY, now + 1)?;
        Ok((spent, hourly))
    })?;
    // A bucket is dated at its end, clipped to now, so the current hour counts in the last hour.
    let events: Vec<SpendEvent> = hourly
        .into_iter()
        .map(|(hour, usd)| SpendEvent {
            ts: utc((hour + SECS_PER_HOUR).min(now)),
            usd,
        })
        .collect();
    Ok(forecast(&events, spent, utc(end), limit_usd, utc(now)))
}

#[derive(Debug, Clone, Serialize)]
pub struct Driver {
    pub name: String,
    /// Dollars, with `usd_estimated` included.
    pub usd: f64,
    /// The part of `usd` that is an estimate at list price for Copilot calls (Copilot bills
    /// credits, not dollars), so a Copilot model no longer reads as free.
    pub usd_estimated: f64,
    pub calls: i64,
    /// Average prompt size: a rising figure means context is growing.
    pub avg_input_tokens: f64,
    /// Share of prompt tokens served from the provider's cache; low means the prefix keeps changing.
    pub cache_hit_rate: Option<f64>,
    /// Prompt tokens the provider did not have cached, which are the dear ones.
    pub uncached_input_tokens: i64,
    /// Tokens stored in the provider's cache. A coding agent's input leaves them out.
    pub cache_write_tokens: i64,
    pub output_tokens: i64,
    /// Thinking, already counted inside `output_tokens`.
    pub reasoning_tokens: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Drivers {
    pub models: Vec<Driver>,
    pub origins: Vec<Driver>,
}

fn drivers_of(rows: Vec<UsageRow>) -> Vec<Driver> {
    rows.into_iter()
        .map(|r| Driver {
            avg_input_tokens: if r.calls > 0 {
                r.input_tokens as f64 / r.calls as f64
            } else {
                0.0
            },
            cache_hit_rate: r.cache_hit_rate(),
            uncached_input_tokens: (r.input_tokens - r.cache_read_tokens).max(0),
            cache_write_tokens: r.cache_write_tokens,
            output_tokens: r.output_tokens,
            reasoning_tokens: r.reasoning_tokens,
            name: r.key,
            usd: r.cost_usd,
            usd_estimated: r.estimated_usd,
            calls: r.calls,
        })
        .collect()
}

pub fn drivers(db: &Database, now: i64) -> Result<Drivers> {
    breakdown(db, now, DRIVER_WINDOW_DAYS, DRIVER_COUNT)
}

/// Spend by model and by origin over the last `days`, biggest first, at most `limit` of each.
pub fn breakdown(db: &Database, now: i64, days: i64, limit: usize) -> Result<Drivers> {
    let since = now - days * SECS_PER_DAY;
    db.with_conn(|conn| {
        Ok(Drivers {
            models: drivers_of(top_drivers(conn, GroupBy::Model, since, limit)?),
            origins: drivers_of(top_drivers(conn, GroupBy::Origin, since, limit)?),
        })
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct NamedForecast {
    pub budget: String,
    pub scope: String,
    pub forecast: Forecast,
}

#[derive(Debug, Clone, Serialize)]
pub struct ForecastReport {
    /// All spend this UTC month, against the tightest global monthly budget if there is one.
    pub month: Forecast,
    pub budgets: Vec<NamedForecast>,
    pub drivers: Drivers,
}

pub fn forecast_report(db: &Database, budgets: &BudgetsConfig, now: i64) -> Result<ForecastReport> {
    let enforceable = budgets.enforceable();
    let month_limit = enforceable
        .iter()
        .filter(|b| b.scope == BudgetScope::Global && b.period == BudgetPeriod::Month)
        .map(|b| b.limit_usd)
        .min_by(f64::total_cmp);
    let month = forecast_scope(
        db,
        &BudgetScope::Global,
        BudgetPeriod::Month,
        month_limit,
        now,
    )?;
    let per_budget = enforceable
        .into_iter()
        .map(|b| {
            Ok(NamedForecast {
                budget: b.name.clone(),
                scope: b.scope.to_string(),
                forecast: forecast_scope(db, &b.scope, b.period, Some(b.limit_usd), now)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(ForecastReport {
        month,
        budgets: per_budget,
        drivers: drivers(db, now)?,
    })
}

/// Percent of a budget at which the prompt note starts.
const GUIDANCE_PCT: f64 = 80.0;
const SECS_PER_DAY_F: f64 = 86_400.0;

/// One short sentence for the system prompt when a budget is nearly used up, or `None` when
/// guidance is off, nothing is close, or the ledger cannot be read.
pub fn budget_note(db: &Database, budgets: &BudgetsConfig, now: i64) -> Option<String> {
    if !budgets.guidance {
        return None;
    }
    let tightest = budgets
        .enforceable()
        .into_iter()
        .filter_map(|b| {
            db.with_conn(|c| hq_db::usage_ledger::budget_status(c, b, now))
                .ok()
        })
        .filter(|s| s.pct >= GUIDANCE_PCT)
        .max_by(|a, b| a.pct.total_cmp(&b.pct))?;
    let days = (tightest.resets_at - now) as f64 / SECS_PER_DAY_F;
    Some(format!(
        "\n\nBudget note: '{}' ({}) is at {:.0}% (${:.2} of ${:.2}) and resets in {:.0} days. Prefer cheaper \
         models for delegated sub-tasks, do not re-read what is already in context, and stop once the goal is met.",
        tightest.name,
        tightest.scope,
        tightest.pct,
        tightest.spent_usd,
        tightest.limit_usd,
        days.max(0.0)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::task_outcomes::{TaskOutcome, insert};

    // 2026-09-20 12:00:00 UTC, a Sunday.
    const NOW: i64 = 1_789_905_600;

    fn spend(db: &Database, at: i64, model: &str, origin: &str, usd: f64) {
        let mut o = TaskOutcome::now("s", 0, model, "haiku", "chat");
        o.recorded_at = at;
        o.cost_usd = usd;
        o.origin = origin.into();
        db.with_conn(|c| insert(c, &o)).unwrap();
    }

    #[test]
    fn a_steady_burn_projects_the_month_and_the_day_a_budget_runs_out() {
        let db = Database::open_memory().unwrap();
        for h in 0..48 {
            spend(&db, NOW - h * SECS_PER_HOUR - 60, "m", "chat", 0.5);
        }
        let cfg: BudgetsConfig = serde_yaml::from_str(
            "budgets:\n  - {name: month, scope: global, period: month, limit_usd: 40}\n",
        )
        .unwrap();
        let report = forecast_report(&db, &cfg, NOW).unwrap();
        assert!(
            (report.month.rate_per_hour.unwrap() - 0.5).abs() < 0.05,
            "{:?}",
            report.month.rate_per_hour
        );
        assert!(report.month.exhausts_before_reset);
        assert_eq!(report.budgets[0].budget, "month");
        assert_eq!(report.month.limit_usd, Some(40.0));
    }

    #[test]
    fn drivers_name_the_biggest_spenders_first() {
        let db = Database::open_memory().unwrap();
        spend(&db, NOW - 60, "cheap", "memory", 0.1);
        spend(&db, NOW - 120, "pricey", "chat", 5.0);
        spend(&db, NOW - 180, "pricey", "chat", 3.0);
        let d = drivers(&db, NOW).unwrap();
        assert_eq!(
            (d.models[0].name.as_str(), d.models[0].calls),
            ("pricey", 2)
        );
        assert_eq!(d.origins[0].name, "chat");
        assert!((d.origins[0].usd - 8.0).abs() < 1e-9);
    }

    #[test]
    fn copilot_estimates_show_in_a_driver_and_are_named_as_estimates() {
        let db = Database::open_memory().unwrap();
        let mut o = TaskOutcome::now("s", 0, "gemini-4-neon", "neon", "chat");
        o.recorded_at = NOW - 60;
        o.cost_usd = 0.07;
        o.cost_source = "estimate".into();
        o.origin = "chat".into();
        db.with_conn(|c| insert(c, &o)).unwrap();
        spend(&db, NOW - 120, "billed", "chat", 1.0);
        let d = drivers(&db, NOW).unwrap();
        let by = |name: &str| d.models.iter().find(|m| m.name == name).unwrap();
        assert_eq!(
            (by("gemini-4-neon").usd, by("gemini-4-neon").usd_estimated),
            (0.07, 0.07)
        );
        assert_eq!(by("billed").usd_estimated, 0.0);
        assert!((d.origins[0].usd_estimated - 0.07).abs() < 1e-9);
        assert!((d.origins[0].usd - 1.07).abs() < 1e-9);
    }

    #[test]
    fn a_breakdown_reaches_past_the_driver_window_and_count() {
        let db = Database::open_memory().unwrap();
        for (i, origin) in ["chat", "memory", "supervisor", "verification"]
            .iter()
            .enumerate()
        {
            spend(&db, NOW - 60, "m", origin, 1.0 + i as f64);
        }
        spend(&db, NOW - 20 * SECS_PER_DAY, "m", "skill_review", 9.0);
        assert_eq!(drivers(&db, NOW).unwrap().origins.len(), DRIVER_COUNT);
        let wide = breakdown(&db, NOW, 30, 10).unwrap();
        assert_eq!(wide.origins.len(), 5);
        assert_eq!(wide.origins[0].name, "skill_review");
    }

    #[test]
    fn efficiency_shows_prompt_size_and_cache_hits_per_driver() {
        let db = Database::open_memory().unwrap();
        let mut o = TaskOutcome::now("s", 0, "m", "haiku", "chat");
        o.recorded_at = NOW - 60;
        (o.input_tokens, o.cache_read_tokens, o.cost_usd) = (Some(1000), 800, 1.0);
        db.with_conn(|c| insert(c, &o)).unwrap();
        let d = drivers(&db, NOW).unwrap();
        assert_eq!(d.models[0].avg_input_tokens, 1000.0);
        assert_eq!(d.models[0].cache_hit_rate, Some(0.8));
    }

    #[test]
    fn the_prompt_note_is_off_by_default_and_names_the_tightest_budget_when_on() {
        let db = Database::open_memory().unwrap();
        spend(&db, NOW - 60, "m", "chat", 9.0);
        let yaml = |guidance: bool| -> BudgetsConfig {
            serde_yaml::from_str(&format!(
                "guidance: {guidance}\nbudgets:\n  - {{name: month, scope: global, period: month, limit_usd: 10}}\n"
            ))
            .unwrap()
        };
        assert!(budget_note(&db, &yaml(false), NOW).is_none());
        let note = budget_note(&db, &yaml(true), NOW).unwrap();
        assert!(note.contains("'month'") && note.contains("90%"), "{note}");
        let roomy = Database::open_memory().unwrap();
        assert!(budget_note(&roomy, &yaml(true), NOW).is_none());
    }

    #[test]
    fn an_empty_ledger_forecasts_nothing_rather_than_zero() {
        let db = Database::open_memory().unwrap();
        let r = forecast_report(&db, &BudgetsConfig::default(), NOW).unwrap();
        assert!(r.month.rate_per_hour.is_none() && r.month.projected_period_total.is_none());
        assert!(r.budgets.is_empty() && r.drivers.models.is_empty());
    }
}
