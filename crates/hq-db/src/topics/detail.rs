//! A topic's page: the tasks, helpers and pull requests it links to.

use std::collections::BTreeSet;

use anyhow::Result;
use rusqlite::{Connection, params};

use super::store::{self, TopicRow};
use super::wire::{LinkedSession, LinkedTask, TopicDetail};

/// Most tasks, helpers and pull requests listed.
const MAX_LINKS: usize = 50;
/// Messages looked at for pull request links.
const PR_SCAN_MESSAGES: i64 = 200;

fn pull_requests(conn: &Connection, topic_id: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT m.content FROM topic_messages tm JOIN chat_messages m ON m.message_id = tm.message_id
          WHERE tm.topic_id = ?1 AND m.content LIKE '%github.com/%/pull/%'
          ORDER BY m.created_at DESC, m.rowid DESC LIMIT ?2",
    )?;
    let mut found: BTreeSet<String> = BTreeSet::new();
    for content in stmt.query_map(params![topic_id, PR_SCAN_MESSAGES], |r| {
        r.get::<_, String>(0)
    })? {
        for word in content?.split(|c: char| {
            c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>' | '"' | '\'' | '[' | ']')
        }) {
            let Some(rest) = word.strip_prefix("https://github.com/") else {
                continue;
            };
            let url = word.trim_end_matches(['.', ',', ';']);
            let parts: Vec<&str> = rest.split('/').collect();
            if parts.len() >= 4
                && parts[2] == "pull"
                && parts[3]
                    .trim_end_matches(['.', ',', ';'])
                    .chars()
                    .all(|c| c.is_ascii_digit())
                && !parts[3].is_empty()
            {
                found.insert(url.to_string());
            }
        }
    }
    Ok(found.into_iter().take(MAX_LINKS).collect())
}

fn tasks(conn: &Connection, topic: &TopicRow) -> Result<Vec<LinkedTask>> {
    let waiting = super::open_work::owner_waits(conn)?;
    let mut out = Vec::new();
    for id in store::task_ids(conn, topic)? {
        let row: Option<LinkedTask> = conn
            .query_row(
                "SELECT id, display_id, title, status, waiting_on FROM tasks WHERE id = ?1",
                params![id],
                |r| {
                    Ok(LinkedTask {
                        id: r.get(0)?,
                        display_id: r.get(1)?,
                        title: r.get(2)?,
                        status: r.get(3)?,
                        needs_owner: false,
                        waiting_on: r.get(4)?,
                    })
                },
            )
            .ok();
        out.extend(row.map(|mut t| {
            t.needs_owner = waiting.contains(&t.id);
            t.waiting_on = t.waiting_on.filter(|_| t.status == "blocked");
            t
        }));
    }
    // What the owner can act on is what a list cut short must still hold.
    out.sort_by_key(|t| {
        (
            !t.needs_owner,
            match t.status.as_str() {
                "ready_for_review" => 0,
                "blocked" => 1,
                "in_progress" => 2,
                "to_do" => 3,
                _ => 4,
            },
        )
    });
    out.truncate(MAX_LINKS);
    Ok(out)
}

fn sessions(
    conn: &Connection,
    topic: &TopicRow,
    task_ids: &[String],
) -> Result<Vec<LinkedSession>> {
    let mut ids: BTreeSet<String> = BTreeSet::new();
    let mut stmt = conn.prepare(
        "SELECT DISTINCT json_extract(m.meta, '$.work.session_id')
           FROM topic_messages tm JOIN chat_messages m ON m.message_id = tm.message_id
          WHERE tm.topic_id = ?1 AND json_valid(m.meta)
            AND json_extract(m.meta, '$.work.session_id') IS NOT NULL",
    )?;
    for id in stmt.query_map(params![topic.id], |r| r.get::<_, String>(0))? {
        ids.insert(id?);
    }
    for task in task_ids {
        let mut stmt = conn.prepare("SELECT id FROM harness_sessions WHERE mission_id = ?1")?;
        for id in stmt.query_map(params![task], |r| r.get::<_, String>(0))? {
            ids.insert(id?);
        }
    }
    let mut out = Vec::new();
    for id in ids.into_iter().take(MAX_LINKS) {
        let row: Option<LinkedSession> = conn
            .query_row(
                "SELECT id, label, status FROM harness_sessions WHERE id = ?1",
                params![id],
                |r| {
                    Ok(LinkedSession {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        state: r.get(2)?,
                    })
                },
            )
            .ok();
        out.extend(row);
    }
    Ok(out)
}

/// `GET /api/topics/{id}`.
pub fn detail(conn: &Connection, topic: &TopicRow) -> Result<TopicDetail> {
    let tasks = tasks(conn, topic)?;
    let task_ids: Vec<String> = tasks.iter().map(|t| t.id.clone()).collect();
    let stretches: i64 = conn.query_row(
        "SELECT COUNT(*) FROM topic_folds WHERE topic_id = ?1 AND undone_at IS NULL",
        params![topic.id],
        |r| r.get(0),
    )?;
    Ok(TopicDetail {
        topic: store::to_wire(conn, topic)?,
        stretches,
        sessions: sessions(conn, topic, &task_ids)?,
        tasks,
        pull_requests: pull_requests(conn, &topic.id)?,
        related: super::read::related(conn, &topic.id)?,
        summary: super::summary::valid(conn, &topic.id)?.map(|s| s.summary),
        // The notes depend on what the caller may see, so the route adds them (`notes::list`).
        notes: None,
        folders: Vec::new(),
        // Whether a reply is running is the server's to know, so the route adds this too.
        chat: None,
        recent: super::starters::recent(conn, topic)?,
        starters: super::starters::for_topic(conn, topic, chrono::Utc::now())?,
    })
}

#[cfg(test)]
mod tests {
    use super::super::testkit::{main_with_messages, migrated};
    use super::super::wire::Target;
    use super::super::{actions, store};
    use super::*;

    #[test]
    fn a_topic_page_lists_pull_requests_once_and_the_helpers_stamped_on_its_messages() {
        let conn = migrated();
        let (thread, m) = main_with_messages(&conn, 3);
        let pr = crate::chat::add_message(
            &conn,
            &thread,
            "assistant",
            "Opened https://github.com/acme/site/pull/12. See (https://github.com/acme/site/pull/12) and https://github.com/acme/site/issues/3.",
        )
        .unwrap();
        let helper = crate::chat::add_message_with_meta(
            &conn,
            &thread,
            "assistant",
            "update",
            Some(&serde_json::json!({"driver": {"session_id": "ses1", "mode": "update"}})),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO harness_sessions (id, harness, label, host, agent_name, workspace_id, pane_id, cwd, logfile, purpose, status)
             VALUES ('ses1', 'claude', 'auth fix', 'h', 'a', 'w', 'p', '/', '/l', 'code', 'running')",
            [],
        )
        .unwrap();
        let out = actions::fold(
            &conn,
            &[m[0].clone(), pr.message_id, helper.message_id],
            &Target::New {
                name: "Site".into(),
            },
            actions::Ctx::owner(None),
        )
        .unwrap();
        let topic = store::get(&conn, &out.topics[0].id).unwrap().unwrap();
        let d = detail(&conn, &topic).unwrap();
        assert_eq!(d.pull_requests, ["https://github.com/acme/site/pull/12"]);
        assert_eq!(d.sessions.len(), 1);
        assert_eq!(d.sessions[0].name, "auth fix");
        assert_eq!(d.stretches, 1);
        assert_eq!(d.topic.message_count, 3);
        assert!(d.related.is_empty() && d.summary.is_none());
    }
}
