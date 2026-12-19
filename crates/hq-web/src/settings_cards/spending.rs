//! The spending card: lower a spending limit from chat, and nothing more.
//!
//! Raising a limit spends more of the owner's money, so it is done on the Spending page, which
//! asks for the screen lock. The stepper here therefore tops out at the limit it was read with, and
//! the engine refuses anything above it. A lowered limit has no Undo for the same reason: Undo
//! would be a raise. Limits are shown in whole dollars, rounded up, and only ever set to a whole
//! number below the real limit.

use hq_core::config::{BudgetPeriod, HqConfig};
use hq_core::settings_cards::{Card, CardView, Row};
use serde_json::Value;

use super::rows;
use crate::WsState;

const LIMIT: &str = "limit.";
const BACKGROUND: &str = "background_run";
/// A card with more budgets than this shows the first ones; the page has the rest.
const MAX_ROWS: usize = 4;
const NOTE: &str = "Lower only. To raise a limit, open Spending: it asks for your screen lock.";
/// With no limit set there is nothing to lower: the card says so and points at the page that sets one.
const NOTE_NONE: &str =
    "No spending limit is set. To set one, open Spending: it asks for your screen lock.";

fn period(p: BudgetPeriod) -> &'static str {
    match p {
        BudgetPeriod::Day => "day",
        BudgetPeriod::Week => "week",
        BudgetPeriod::Month => "month",
    }
}

/// A limit as the stepper shows it: whole dollars, rounded up, never below one.
fn dollars(limit: f64) -> i64 {
    (limit.ceil() as i64).max(1)
}

fn limit_row(key: String, label: &str, detail: String, limit: f64) -> Row {
    let top = dollars(limit);
    rows::stepper(
        &key,
        label,
        Some(detail),
        (1, top, (top / 10).max(1)),
        "USD",
        top,
    )
}

pub(super) fn view(_state: &WsState) -> CardView {
    let config = HqConfig::load_cached()
        .map(|c| c.budgets)
        .unwrap_or_default();
    let mut list: Vec<Row> = config
        .budgets
        .iter()
        .filter(|b| b.limit_usd.is_finite() && b.limit_usd > 0.0)
        .take(MAX_ROWS)
        .map(|b| {
            limit_row(
                format!("{LIMIT}{}", b.name),
                &b.name,
                format!(
                    "${:.2} a {} for {}.",
                    b.limit_usd,
                    period(b.period),
                    b.scope
                ),
                b.limit_usd,
            )
        })
        .collect();
    if let Some(cap) = config
        .background_run_usd
        .filter(|c| c.is_finite() && *c > 0.0)
    {
        list.push(limit_row(
            BACKGROUND.into(),
            "One background run",
            format!("${cap:.2} for a single background or watch run."),
            cap,
        ));
    }
    let note = if list.is_empty() { NOTE_NONE } else { NOTE };
    CardView {
        id: Card::Spending.id().into(),
        title: Card::Spending.title().into(),
        rows: list,
        note: Some(note.into()),
        more: Card::Spending.more_link().into(),
    }
}

/// Sets one limit to a whole number of dollars at or below the one it has now.
pub(super) fn write(_state: &WsState, key: &str, value: &Value) -> Result<(), String> {
    let wanted = value
        .as_i64()
        .filter(|v| *v >= 1)
        .ok_or("that is not an amount")? as f64;
    let name = key.strip_prefix(LIMIT);
    if name.is_none() && key != BACKGROUND {
        return Err("that is not a row of this card".into());
    }
    let mut refused = None;
    HqConfig::save_patch(|c| {
        let slot: Option<&mut f64> = match name {
            Some(n) => c
                .budgets
                .budgets
                .iter_mut()
                .find(|b| b.name == n)
                .map(|b| &mut b.limit_usd),
            None => c.budgets.background_run_usd.as_mut(),
        };
        match slot {
            Some(limit) if wanted <= *limit => *limit = wanted,
            Some(_) => refused = Some("raising a limit is done on the Spending page"),
            None => refused = Some("that limit is gone"),
        }
    })
    .map_err(|e| e.to_string())?;
    refused.map_or(Ok(()), |why| Err(why.into()))
}
