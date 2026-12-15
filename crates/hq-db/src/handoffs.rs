//! Handoffs (`sql/212_handoffs.sql`, `docs/HANDOFFS.md`): this module stores and reads rows. What a
//! kind's tap does lives with the kind (`hq_tools::handoff`); the words and limits are
//! `hq_core::handoff`.

use anyhow::Result;
use hq_core::handoff::{Kind, State};
use rusqlite::{Connection, OptionalExtension, Row, params};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handoff {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub summary: String,
    pub assumptions: Vec<String>,
    pub staged_path: Option<String>,
    pub target_path: Option<String>,
    pub replace_target: bool,
    pub payload: serde_json::Value,
    pub project: Option<String>,
    pub stage_key: Option<String>,
    pub staged_by: String,
    pub tainted: bool,
    pub state: State,
    pub item_id: Option<String>,
    pub created_at: i64,
    pub decided_at: Option<i64>,
    pub result: Option<String>,
}

/// What a staging call supplies. The runtime fills `staged_by` and `tainted`, never the model.
#[derive(Debug, Clone)]
pub struct NewHandoff {
    pub kind: Kind,
    pub title: String,
    pub summary: String,
    pub assumptions: Vec<String>,
    pub staged_path: Option<String>,
    pub target_path: Option<String>,
    pub replace_target: bool,
    pub payload: serde_json::Value,
    pub project: Option<String>,
    pub stage_key: Option<String>,
    pub staged_by: String,
    pub tainted: bool,
}

const COLS: &str = "id, kind, title, summary, assumptions, staged_path, target_path, \
    replace_target, payload, project, stage_key, staged_by, tainted, state, item_id, \
    created_at, decided_at, result";

fn read(r: &Row<'_>) -> rusqlite::Result<Handoff> {
    let kind: String = r.get(1)?;
    let assumptions: String = r.get(4)?;
    let payload: String = r.get(8)?;
    let state: String = r.get(13)?;
    Ok(Handoff {
        id: r.get(0)?,
        kind: Kind::parse(&kind).unwrap_or(Kind::Document),
        title: r.get(2)?,
        summary: r.get(3)?,
        assumptions: serde_json::from_str(&assumptions).unwrap_or_default(),
        staged_path: r.get(5)?,
        target_path: r.get(6)?,
        replace_target: r.get::<_, i64>(7)? != 0,
        payload: serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null),
        project: r.get(9)?,
        stage_key: r.get(10)?,
        staged_by: r.get(11)?,
        tainted: r.get::<_, i64>(12)? != 0,
        state: State::parse(&state).unwrap_or(State::Staged),
        item_id: r.get(14)?,
        created_at: r.get(15)?,
        decided_at: r.get(16)?,
        result: r.get(17)?,
    })
}

/// Stores a new staged handoff and returns it. A staged handoff with the same `stage_key` is
/// superseded in the same transaction, and its id is returned so the caller can retire its inbox
/// item.
pub fn stage(c: &Connection, new: &NewHandoff, now: i64) -> Result<(Handoff, Vec<Handoff>)> {
    let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
    let mut superseded = Vec::new();
    if let Some(key) = &new.stage_key {
        let old: Vec<Handoff> = {
            let mut st = tx.prepare(&format!(
                "SELECT {COLS} FROM handoffs WHERE stage_key = ?1 AND state = 'staged'"
            ))?;
            st.query_map(params![key], read)?
                .collect::<Result<_, _>>()?
        };
        for h in old {
            tx.execute(
                "UPDATE handoffs SET state = 'superseded', decided_at = ?2, \
                 result = 'a newer version was staged' WHERE id = ?1 AND state = 'staged'",
                params![h.id, now],
            )?;
            superseded.push(Handoff {
                state: State::Superseded,
                ..h
            });
        }
    }
    let id = format!("ho_{}", uuid::Uuid::new_v4().simple());
    tx.execute(
        "INSERT INTO handoffs (id, kind, title, summary, assumptions, staged_path, target_path, \
         replace_target, payload, project, stage_key, staged_by, tainted, state, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,'staged',?14)",
        params![
            id,
            new.kind.as_str(),
            new.title,
            new.summary,
            serde_json::to_string(&new.assumptions)?,
            new.staged_path,
            new.target_path,
            new.replace_target,
            serde_json::to_string(&new.payload)?,
            new.project,
            new.stage_key,
            new.staged_by,
            new.tainted,
            now,
        ],
    )?;
    tx.commit()?;
    let made = get(c, &id)?.ok_or_else(|| anyhow::anyhow!("handoff vanished after insert"))?;
    Ok((made, superseded))
}

pub fn get(c: &Connection, id: &str) -> Result<Option<Handoff>> {
    Ok(c.query_row(
        &format!("SELECT {COLS} FROM handoffs WHERE id = ?1"),
        params![id],
        read,
    )
    .optional()?)
}

/// The handoff an inbox item belongs to.
pub fn by_item(c: &Connection, item_id: &str) -> Result<Option<Handoff>> {
    Ok(c.query_row(
        &format!("SELECT {COLS} FROM handoffs WHERE item_id = ?1 ORDER BY created_at DESC LIMIT 1"),
        params![item_id],
        read,
    )
    .optional()?)
}

pub fn set_item(c: &Connection, id: &str, item_id: &str) -> Result<()> {
    c.execute(
        "UPDATE handoffs SET item_id = ?2 WHERE id = ?1",
        params![id, item_id],
    )?;
    Ok(())
}

/// Staged handoffs, oldest first, so the Desk shows what has waited longest first.
pub fn staged(c: &Connection, limit: usize) -> Result<Vec<Handoff>> {
    let mut st = c.prepare(&format!(
        "SELECT {COLS} FROM handoffs WHERE state = 'staged' ORDER BY created_at ASC LIMIT ?1"
    ))?;
    Ok(st
        .query_map(params![limit as i64], read)?
        .collect::<Result<_, _>>()?)
}

pub fn count_staged(c: &Connection) -> Result<i64> {
    Ok(c.query_row(
        "SELECT COUNT(*) FROM handoffs WHERE state = 'staged'",
        [],
        |r| r.get(0),
    )?)
}

/// Moves a staged handoff to `to` and records the line of what happened. Only a handoff still
/// staged moves, so two taps cannot both win; false means it had already been decided.
pub fn settle(c: &Connection, id: &str, to: State, result: &str, now: i64) -> Result<bool> {
    let n = c.execute(
        "UPDATE handoffs SET state = ?2, decided_at = ?3, result = ?4 \
         WHERE id = ?1 AND state = 'staged'",
        params![id, to.as_str(), now, result],
    )?;
    Ok(n > 0)
}

/// Puts a handoff whose tap failed back to staged, with the reason, so the owner can try again or
/// discard it. Only one that was settled as applied a moment ago goes back.
pub fn reopen(c: &Connection, id: &str, why: &str) -> Result<bool> {
    let n = c.execute(
        "UPDATE handoffs SET state = 'staged', decided_at = NULL, result = ?2 \
         WHERE id = ?1 AND state = 'applied'",
        params![id, why],
    )?;
    Ok(n > 0)
}

/// Replaces the line of what a settled handoff did.
pub fn set_result(c: &Connection, id: &str, result: &str) -> Result<()> {
    c.execute(
        "UPDATE handoffs SET result = ?2 WHERE id = ?1",
        params![id, result],
    )?;
    Ok(())
}

/// Staged handoffs older than `before` (unix seconds), for the daily tidy to lapse.
pub fn staged_before(c: &Connection, before: i64) -> Result<Vec<Handoff>> {
    let mut st = c.prepare(&format!(
        "SELECT {COLS} FROM handoffs WHERE state = 'staged' AND created_at < ?1"
    ))?;
    Ok(st
        .query_map(params![before], read)?
        .collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use serde_json::json;

    fn new(key: Option<&str>) -> NewHandoff {
        NewHandoff {
            kind: Kind::Document,
            title: "Q4 plan".into(),
            summary: "Draft is ready".into(),
            assumptions: vec!["Used UGX".into()],
            staged_path: Some("Notebooks/Staging/q4.md".into()),
            target_path: Some("Notebooks/Plans/q4.md".into()),
            replace_target: false,
            payload: json!({}),
            project: Some("kitende".into()),
            stage_key: key.map(str::to_string),
            staged_by: "chat".into(),
            tainted: false,
        }
    }

    #[test]
    fn a_staged_handoff_reads_back_whole() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let (h, old) = stage(c, &new(None), 100)?;
            assert!(old.is_empty());
            assert!(h.id.starts_with("ho_"));
            let got = get(c, &h.id)?.unwrap();
            assert_eq!(got, h);
            assert_eq!(got.assumptions, vec!["Used UGX".to_string()]);
            assert_eq!(got.state, State::Staged);
            assert_eq!(count_staged(c)?, 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn staging_again_under_a_key_supersedes_the_older_one() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let (first, _) = stage(c, &new(Some("q4")), 100)?;
            let (second, old) = stage(c, &new(Some("q4")), 200)?;
            assert_eq!(old.len(), 1);
            assert_eq!(old[0].id, first.id);
            assert_eq!(get(c, &first.id)?.unwrap().state, State::Superseded);
            assert_eq!(get(c, &second.id)?.unwrap().state, State::Staged);
            assert_eq!(count_staged(c)?, 1);
            // A different key is a different piece of work.
            stage(c, &new(Some("other")), 300)?;
            assert_eq!(count_staged(c)?, 2);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn only_one_tap_can_settle_a_handoff() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let (h, _) = stage(c, &new(None), 100)?;
            assert!(settle(c, &h.id, State::Applied, "filed", 150)?);
            assert!(!settle(c, &h.id, State::Discarded, "no", 160)?);
            let got = get(c, &h.id)?.unwrap();
            assert_eq!(got.state, State::Applied);
            assert_eq!(got.result.as_deref(), Some("filed"));
            assert_eq!(got.decided_at, Some(150));
            assert_eq!(count_staged(c)?, 0);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_item_finds_its_handoff() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let (h, _) = stage(c, &new(None), 100)?;
            set_item(c, &h.id, "item-1")?;
            assert_eq!(by_item(c, "item-1")?.unwrap().id, h.id);
            assert!(by_item(c, "nope")?.is_none());
            Ok(())
        })
        .unwrap();
    }
}
