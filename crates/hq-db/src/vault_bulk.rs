//! Stored plans of the `vault_bulk` tool (`sql/251_vault_bulk_plans.sql`). The tool decides what a
//! plan does; this keeps it, lets it run once and keeps what it did for the undo.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// How long a previewed plan can still be applied.
pub const PLAN_TTL_MINUTES: i64 = 30;
/// How long a plan is kept, and so can be undone: as long as a trashed note.
pub const PLAN_KEEP_DAYS: i64 = 30;

#[derive(Debug, Clone)]
pub struct VaultPlan {
    pub id: String,
    pub action: String,
    pub actor: String,
    /// JSON.
    pub change: String,
    pub plan_hash: String,
    /// JSON.
    pub items: String,
    pub state: String,
    /// Still unapplied past `PLAN_TTL_MINUTES`.
    pub expired: bool,
    /// JSON, once applied.
    pub results: Option<String>,
}

/// Stores a new plan and drops the ones past their keep time.
pub fn insert_plan(
    conn: &Connection,
    id: &str,
    action: &str,
    actor: &str,
    change: &str,
    plan_hash: &str,
    items: &str,
) -> Result<()> {
    conn.execute(
        "DELETE FROM vault_bulk_plans WHERE created_at < datetime('now', ?1)",
        params![format!("-{PLAN_KEEP_DAYS} days")],
    )?;
    conn.execute(
        "INSERT INTO vault_bulk_plans (id, action, actor, change, plan_hash, items) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, action, actor, change, plan_hash, items],
    )?;
    Ok(())
}

pub fn get_plan(conn: &Connection, id: &str) -> Result<Option<VaultPlan>> {
    Ok(conn
        .query_row(
            "SELECT id, action, actor, change, plan_hash, items, state, \
                    created_at < datetime('now', ?2), results \
               FROM vault_bulk_plans WHERE id = ?1",
            params![id, format!("-{PLAN_TTL_MINUTES} minutes")],
            |r| {
                Ok(VaultPlan {
                    id: r.get(0)?,
                    action: r.get(1)?,
                    actor: r.get(2)?,
                    change: r.get(3)?,
                    plan_hash: r.get(4)?,
                    items: r.get(5)?,
                    state: r.get(6)?,
                    expired: r.get(7)?,
                    results: r.get(8)?,
                })
            },
        )
        .optional()?)
}

/// Moves a plan from `from` to `to`. False when it was not in `from`, so two callers can never
/// both run or both undo one plan.
pub fn move_state(conn: &Connection, id: &str, from: &str, to: &str) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE vault_bulk_plans SET state = ?3, \
         applied_at = COALESCE(applied_at, datetime('now')) WHERE id = ?1 AND state = ?2",
        params![id, from, to],
    )? == 1)
}

/// What the apply did so far. Written as it goes, so a batch cut short can still be undone.
pub fn set_results(conn: &Connection, id: &str, results: &str) -> Result<()> {
    conn.execute(
        "UPDATE vault_bulk_plans SET results = ?2 WHERE id = ?1",
        params![id, results],
    )?;
    Ok(())
}
