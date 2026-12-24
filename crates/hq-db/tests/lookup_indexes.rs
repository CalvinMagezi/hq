//! Lookups on tables that only grow must use an index. A query here that starts to read the whole
//! table gets slower every week, and nothing else would say so.

use hq_db::Database;

fn plan(db: &Database, sql: &str) -> String {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&["EXPLAIN QUERY PLAN ", sql].concat())?;
        let args = vec![rusqlite::types::Null; stmt.parameter_count()];
        let steps = stmt
            .query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(steps.join("; "))
    })
    .unwrap()
}

#[test]
fn lookups_on_growing_tables_use_an_index() {
    let db = Database::open_memory().unwrap();
    for (sql, index) in [
        // `value_items::is_signed_approval`, run on every call an approval guards.
        (
            "SELECT id, state, engagement_mac FROM value_items WHERE dedup_key = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1",
            "idx_value_items_dedup_key",
        ),
        // `harness_sessions_registry::events_of_kind_since`.
        (
            "SELECT session_id, detail FROM harness_session_events WHERE kind = ?1 AND created_at >= ?2 ORDER BY id LIMIT 500",
            "idx_harness_session_events_kind",
        ),
        // The session driver's look at what the chat said last about a session.
        (
            "SELECT 1 FROM chat_messages WHERE role = 'assistant' AND created_at > ?1 AND json_extract(meta, '$.driver.session_id') = ?2 ORDER BY created_at DESC, rowid DESC LIMIT 1",
            "idx_chat_messages_role_created",
        ),
        // `session_search::find_message`, from the short ref a chat shows.
        (
            "SELECT message_id FROM chat_messages WHERE message_id >= ?1 AND message_id < ?1 || 'g'",
            "sqlite_autoindex_chat_messages_1",
        ),
    ] {
        let plan = plan(&db, sql);
        assert!(plan.contains(index), "{sql}\n  {plan}");
        assert!(
            !plan.contains("TEMP B-TREE") || sql.contains("ORDER BY id"),
            "{sql}\n  {plan}"
        );
    }
}
