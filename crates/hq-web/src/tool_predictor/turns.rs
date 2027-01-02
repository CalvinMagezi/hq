//! Read the runtime's existing message links and tool telemetry in a single snapshot.

use std::collections::BTreeMap;

use rusqlite::{Connection, params};

use super::routes::{self, Calls};

const MAX_TURNS: i64 = 1_000;
const MAX_TEXT_CHARS: i64 = 8_192;

const ELIGIBLE: &str = "
    SELECT m.message_id, m.rowid AS position, unixepoch(m.created_at) AS at
      FROM chat_messages m JOIN chat_threads t ON m.thread_id = t.thread_id
     WHERE m.role = 'user' AND unixepoch(m.created_at) BETWEEN ?1 AND ?2
       AND m.off_record = 0 AND t.private = 0 AND t.thread_type <> 'machine'
       AND COALESCE(m.recorded_via, t.platform) IN ('web', 'android', 'desktop', 'cli')
       AND COALESCE(CASE WHEN json_valid(m.meta)
                THEN json_extract(m.meta, '$.source.kind') END, '') <> 'mcp'";

pub(super) struct Turn {
    pub text: String,
    pub at: i64,
    pub searched: bool,
    // A name becomes available as a label only once both the call and activation are recorded.
    pub deferred: BTreeMap<String, i64>,
    /// The tools that were not in the model's list and did the work, by any route, and when.
    pub attributed: BTreeMap<String, i64>,
}

pub(super) struct History {
    pub turns: Vec<Turn>,
    pub tool_rows_not_attributable: u64,
    pub turns_without_session_link: u64,
    pub calls: Calls,
}

pub(super) fn read(conn: &Connection, since: i64, until: i64) -> anyhow::Result<History> {
    let tx = conn.unchecked_transaction()?;
    let (tool_rows_not_attributable, turns_without_session_link) = tx.query_row(
        &format!(
            "WITH eligible AS ({ELIGIBLE}), linked AS (
                SELECT s.session_id FROM turn_sessions s JOIN eligible m USING (message_id)
             )
             SELECT (SELECT COUNT(*) FROM tool_usage u
                       WHERE u.timestamp BETWEEN ?1 AND ?2
                         AND u.session_id NOT IN (SELECT session_id FROM linked)),
                    (SELECT COUNT(*) FROM eligible m
                       WHERE NOT EXISTS (SELECT 1 FROM turn_sessions s
                                          WHERE s.message_id = m.message_id))"
        ),
        [since, until],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut turns = read_linked(&tx, since, until)?;
    let calls = routes::read(&tx, &links(), [since, until, MAX_TURNS], &mut turns)?;
    Ok(History {
        turns: turns.into_iter().map(|(_, turn)| turn).collect(),
        tool_rows_not_attributable,
        turns_without_session_link,
        calls,
    })
}

/// The report's turns (`recent`) and the sessions that ran them (`links`), as the start of a query
/// over `?1..?2` that keeps the latest `?3` turns.
fn links() -> String {
    format!(
        "WITH eligible AS ({ELIGIBLE}), recent AS (
            SELECT * FROM eligible m WHERE EXISTS (
                SELECT 1 FROM turn_sessions s WHERE s.message_id = m.message_id
            ) ORDER BY at DESC, position DESC LIMIT ?3
         ), links AS (
            SELECT s.session_id, s.message_id FROM turn_sessions s JOIN recent m USING (message_id)
         )"
    )
}

/// Each turn with its row position, oldest first.
fn read_linked(conn: &Connection, since: i64, until: i64) -> anyhow::Result<Vec<(i64, Turn)>> {
    // Topics reference these same messages. The message id, via turn_sessions, is the only
    // recorded link. Activation confirms deferral for that specific run even after config changes.
    let mut stmt = conn.prepare(&format!(
        "{}, routing AS (
            SELECT l.message_id, r.session_id, r.kind, r.tool_name, r.timestamp
              FROM tool_routing_events r JOIN links l USING (session_id)
             WHERE r.timestamp BETWEEN ?1 AND ?2
               AND r.kind IN ('search_hit', 'search_miss', 'activation')
         ), searches AS (
            SELECT DISTINCT message_id FROM routing WHERE kind IN ('search_hit', 'search_miss')
         ), deferred AS (
            SELECT r.message_id, r.tool_name, MIN(MAX(u.timestamp, r.timestamp)) AS known_at
              FROM tool_usage u JOIN routing r USING (session_id, tool_name)
             WHERE u.timestamp BETWEEN ?1 AND ?2 AND r.kind = 'activation'
             GROUP BY r.message_id, r.tool_name
         )
         SELECT m.position, m.at, searches.message_id IS NOT NULL, d.tool_name, d.known_at
           FROM recent m LEFT JOIN searches USING (message_id)
                LEFT JOIN deferred d USING (message_id)
          ORDER BY m.at, m.position",
        links()
    ))?;
    // Read text by rowid so the attribution query never sorts or materializes chat content.
    let mut text =
        conn.prepare("SELECT substr(content, 1, ?2) FROM chat_messages WHERE rowid = ?1")?;
    let mut rows = stmt.query([since, until, MAX_TURNS])?;
    let mut turns: Vec<(i64, Turn)> = Vec::new();
    let mut last_position = None;
    while let Some(row) = rows.next()? {
        let position = row.get::<_, i64>(0)?;
        if last_position != Some(position) {
            let turn = Turn {
                at: row.get(1)?,
                text: text.query_row(params![position, MAX_TEXT_CHARS], |r| r.get(0))?,
                searched: row.get(2)?,
                deferred: BTreeMap::new(),
                attributed: BTreeMap::new(),
            };
            turns.push((position, turn));
            last_position = Some(position);
        }
        if let Some(name) = row.get::<_, Option<String>>(3)?
            && let Some((_, turn)) = turns.last_mut()
        {
            turn.deferred.insert(name, row.get(4)?);
        }
    }
    Ok(turns)
}
