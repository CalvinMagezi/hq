//! Folding one list into another, and finding a list by what somebody calls it.
//!
//! A merge moves every task, keeps each display id (it is stored on the task), and leaves the
//! emptied list shelved and pointing at the target, so its name, id and prefix keep resolving and
//! its prefix is never given out again. `tasks.merged_from` remembers where each task came from,
//! so a merge can be taken back.

use super::shelf::list_holder_of;
use super::*;

/// What a merge or its undo did, or would do.
#[derive(Debug, Clone, Serialize)]
pub struct MergeOutcome {
    pub from: Initiative,
    pub into: Initiative,
    /// Every task that moves, archived and finished ones included.
    pub tasks: usize,
    /// Of those, the ones still open.
    pub open: usize,
    pub dry_run: bool,
}

/// The list a merged list ended up in, or the list itself. A merge never chains: folding a
/// list away repoints the ones already folded into it.
pub fn current_initiative(conn: &Connection, initiative: Initiative) -> Result<Initiative> {
    match initiative.merged_into.as_deref() {
        Some(id) => get_initiative(conn, id)?
            .ok_or_else(|| anyhow::anyhow!("list {id} that {} merged into is gone", initiative.id)),
        None => Ok(initiative),
    }
}

/// The list an id or a display-id prefix names, following a merge. `None` for anything else,
/// so a caller can go on to read it as a name.
pub fn initiative_by_id_or_prefix(
    conn: &Connection,
    reference: &str,
) -> Result<Option<Initiative>> {
    let reference = reference.trim();
    let found = match get_initiative(conn, reference)? {
        Some(initiative) => Some(initiative),
        None => list_initiatives(conn, None, None)?
            .into_iter()
            .find(|i| i.id_prefix.eq_ignore_ascii_case(reference)),
    };
    found.map(|i| current_initiative(conn, i)).transpose()
}

fn require(conn: &Connection, id: &str) -> Result<Initiative> {
    get_initiative(conn, id)?.ok_or_else(|| anyhow::anyhow!("list {id} not found"))
}

fn counts(conn: &Connection, column: &str, list: &str) -> Result<(usize, usize)> {
    let sql = match column {
        "merged_from" => {
            "SELECT COUNT(*), COALESCE(SUM(status <> 'complete' AND archived_at IS NULL), 0) \
             FROM tasks WHERE merged_from = ?1"
        }
        _ => {
            "SELECT COUNT(*), COALESCE(SUM(status <> 'complete' AND archived_at IS NULL), 0) \
             FROM tasks WHERE initiative_id = ?1"
        }
    };
    let (all, open): (i64, i64) =
        conn.query_row(sql, params![list], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok((
        usize::try_from(all).unwrap_or(0),
        usize::try_from(open).unwrap_or(0),
    ))
}

/// Moves every task of `from` into `into`. With `dry_run` it only counts.
pub fn merge_initiatives(
    conn: &Connection,
    from: &str,
    into: &str,
    dry_run: bool,
) -> Result<MergeOutcome> {
    in_write_tx(conn, |conn| {
        let (source, target) = (require(conn, from)?, require(conn, into)?);
        if source.id == target.id {
            anyhow::bail!("a list cannot be merged into itself");
        }
        if source.merged_into.is_some() {
            anyhow::bail!("{} is already merged away", source.name);
        }
        if target.merged_into.is_some() {
            anyhow::bail!(
                "{} is itself merged away; name the list it went into",
                target.name
            );
        }
        if let Some(holder) = list_holder_of(conn, &source.id)? {
            anyhow::bail!(
                "{holder} is working on a task in {}; merge when they are done",
                source.name
            );
        }
        let clash: Option<String> = conn
            .query_row(
                "SELECT a.display_id FROM tasks a JOIN tasks b \
                   ON b.external_id = a.external_id AND b.external_space_id = ?2 AND b.id <> a.id \
                 WHERE a.initiative_id = ?1 LIMIT 1",
                params![source.id, target.space_id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(task) = clash {
            anyhow::bail!(
                "{task} has an external_id another task in the target space already has; \
                 archive one of the two first"
            );
        }
        let (tasks, open) = counts(conn, "initiative_id", &source.id)?;
        if !dry_run {
            conn.execute(
                "UPDATE tasks SET merged_from = initiative_id, initiative_id = ?2, \
                        external_space_id = CASE WHEN external_id IS NULL THEN external_space_id ELSE ?3 END \
                 WHERE initiative_id = ?1",
                params![source.id, target.id, target.space_id],
            )?;
            conn.execute(
                "UPDATE initiatives SET merged_into = ?2, \
                        shelved_at = COALESCE(shelved_at, datetime('now')) \
                 WHERE id = ?1 OR merged_into = ?1",
                params![source.id, target.id],
            )?;
            changed_outside_tx(conn);
        }
        Ok(MergeOutcome {
            from: require(conn, &source.id)?,
            into: target,
            tasks,
            open,
            dry_run,
        })
    })
}

/// Takes a merge back: the tasks that came from `from` return to it and the list is shown
/// again. Tasks filed since the merge stay where they are.
pub fn unmerge_initiative(conn: &Connection, from: &str, dry_run: bool) -> Result<MergeOutcome> {
    in_write_tx(conn, |conn| {
        let source = require(conn, from)?;
        let Some(into) = source.merged_into.clone() else {
            anyhow::bail!("{} was not merged into another list", source.name);
        };
        let target = require(conn, &into)?;
        let (tasks, open) = counts(conn, "merged_from", &source.id)?;
        if !dry_run {
            conn.execute(
                "UPDATE tasks SET initiative_id = merged_from, merged_from = NULL, \
                        external_space_id = CASE WHEN external_id IS NULL THEN external_space_id ELSE ?2 END \
                 WHERE merged_from = ?1",
                params![source.id, source.space_id],
            )?;
            conn.execute(
                "UPDATE initiatives SET merged_into = NULL, shelved_at = NULL WHERE id = ?1",
                params![source.id],
            )?;
            changed_outside_tx(conn);
        }
        Ok(MergeOutcome {
            from: require(conn, &source.id)?,
            into: target,
            tasks,
            open,
            dry_run,
        })
    })
}
