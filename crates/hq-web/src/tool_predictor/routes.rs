//! Every tool call of the report's turns, by how the model came to the tool and how the call ended.
//! This sits beside the older activation-only series, which is left as it was.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, params};
use serde::Serialize;

use super::turns::Turn;

/// Calls of one route, by how they ended.
#[derive(Default, Debug, Clone, Serialize)]
pub(super) struct Outcomes {
    ok: u64,
    failed: u64,
    refused: u64,
    not_done: u64,
    cancelled: u64,
}

impl Outcomes {
    fn add(&mut self, outcome: &str) {
        match outcome {
            "ok" => self.ok += 1,
            "refused" => self.refused += 1,
            "not_done" => self.not_done += 1,
            "cancelled" => self.cancelled += 1,
            _ => self.failed += 1,
        }
    }
}

#[derive(Default, Debug, Clone, Serialize)]
pub(super) struct Calls {
    ready: Outcomes,
    searched: Outcomes,
    loaded: Outcomes,
    unknown: Outcomes,
    /// Calls made before routes were recorded, worked out from the search and hint counters. Their
    /// `ok` can include a call an owner card held, which was not told apart then.
    calls_from_older_records: u64,
    /// Calls whose route nothing says. They are in no count above.
    calls_without_route: u64,
    /// Turns where a tool sent ahead ran without an error, so no search was made for it.
    searches_avoided: u64,
    ready_schemas_sent: u64,
    /// Sent ahead, and the turn never called the tool that way.
    ready_schemas_unused: u64,
    ready_schema_bytes: u64,
}

/// `links` opens each query with the report's turns (`recent`) and their sessions (`links`), as
/// [`super::turns`] builds them.
pub(super) fn read(
    conn: &Connection,
    links: &str,
    window: [i64; 3],
    turns: &mut [(i64, Turn)],
) -> anyhow::Result<Calls> {
    let mut out = Calls::default();
    // Recorded calls, then the calls of sessions from before routes were recorded.
    let mut calls = conn.prepare(&format!(
        "{links}, events AS (
            SELECT e.session_id, e.tool_name, MAX(e.kind = 'activation') AS searched,
                   MIN(e.timestamp) AS at
              FROM tool_routing_events e JOIN links l USING (session_id)
             WHERE e.timestamp BETWEEN ?1 AND ?2 AND e.kind IN ('activation', 'hint_followed')
             GROUP BY e.session_id, e.tool_name
         )
         SELECT m.position, r.tool_name, r.route, r.outcome, r.timestamp, 0
           FROM tool_call_routes r JOIN links l USING (session_id)
                JOIN recent m USING (message_id)
          WHERE r.timestamp BETWEEN ?1 AND ?2
         UNION ALL
         SELECT m.position, u.tool_name,
                CASE e.searched WHEN 1 THEN 'searched' WHEN 0 THEN 'ready' END,
                CASE WHEN u.success = 1 THEN 'ok' ELSE COALESCE(u.error_class, 'failed') END,
                MAX(u.timestamp, COALESCE(e.at, u.timestamp)), 1
           FROM tool_usage u JOIN links l USING (session_id)
                JOIN recent m USING (message_id)
                LEFT JOIN events e USING (session_id, tool_name)
          WHERE u.timestamp BETWEEN ?1 AND ?2
            AND NOT EXISTS (SELECT 1 FROM tool_call_routes r WHERE r.session_id = u.session_id)"
    ))?;
    let mut sent = conn.prepare(&format!(
        "{links}
         SELECT m.position, e.tool_name, e.bytes
           FROM tool_routing_events e JOIN links l USING (session_id)
                JOIN recent m USING (message_id)
          WHERE e.timestamp BETWEEN ?1 AND ?2 AND e.kind = 'schema_sent'"
    ))?;

    let index: HashMap<i64, usize> = turns
        .iter()
        .enumerate()
        .map(|(i, (position, _))| (*position, i))
        .collect();
    let mut called_ready = HashSet::new();
    let mut avoided = HashSet::new();
    let mut rows = calls.query(params![window[0], window[1], window[2]])?;
    while let Some(row) = rows.next()? {
        let message: i64 = row.get(0)?;
        let tool: String = row.get(1)?;
        let route: Option<String> = row.get(2)?;
        let outcome: String = row.get(3)?;
        let older: bool = row.get(5)?;
        let bucket = match route.as_deref() {
            Some("ready") => &mut out.ready,
            Some("searched") => &mut out.searched,
            Some("loaded") => &mut out.loaded,
            Some("unknown") => &mut out.unknown,
            _ => {
                out.calls_without_route += 1;
                continue;
            }
        };
        bucket.add(&outcome);
        out.calls_from_older_records += u64::from(older);
        if route.as_deref() == Some("ready") {
            called_ready.insert((message, tool.clone()));
            if outcome == "ok" {
                avoided.insert(message);
            }
        }
        // A tool the model did not have in its list, that did the work: what a prediction is for.
        if route.as_deref() != Some("loaded")
            && outcome == "ok"
            && let Some((_, turn)) = index.get(&message).and_then(|&i| turns.get_mut(i))
        {
            let known_at: i64 = row.get(4)?;
            turn.attributed
                .entry(tool)
                .and_modify(|at| *at = (*at).min(known_at))
                .or_insert(known_at);
        }
    }
    out.searches_avoided = avoided.len() as u64;

    let mut rows = sent.query(params![window[0], window[1], window[2]])?;
    while let Some(row) = rows.next()? {
        out.ready_schemas_sent += 1;
        out.ready_schema_bytes += row.get::<_, i64>(2)?.max(0) as u64;
        if !called_ready.contains(&(row.get(0)?, row.get(1)?)) {
            out.ready_schemas_unused += 1;
        }
    }
    Ok(out)
}
