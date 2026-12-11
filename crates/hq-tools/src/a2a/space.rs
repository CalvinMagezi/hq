//! `space_status`: who else is in the caller's space. Read-only, and answered for the session the
//! gateway attested; nothing a caller writes chooses whose space is described.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

use crate::harness_session::caller_session;
use hq_tool_api::registry::HqTool;

/// Recent join and leave events returned with the roster, matching `hq space`.
const RECENT_EVENTS: usize = 5;

pub struct SpaceStatusTool {
    pub db: Arc<Database>,
}

/// Where the desktop app writes its space notes (`HQ_PRESENCE_DIR` overrides it, as for `hq space`).
pub(super) fn notes_dir() -> PathBuf {
    match std::env::var_os("HQ_PRESENCE_DIR") {
        Some(dir) if !dir.is_empty() => dir.into(),
        _ => hq_core::config::HqConfig::hq_dir()
            .join("desktop")
            .join("presence"),
    }
}

#[async_trait]
impl HqTool for SpaceStatusTool {
    fn name(&self) -> &str {
        "space_status"
    }
    fn description(&self) -> &str {
        "Who else is working in your space (the desktop app's folder group, or the same git repository, your terminal pane belongs to): each other pane with an agent, its kind, folder, state and title, plus the latest join and leave events. Read-only. For a session HQ proved is a desktop pane."
    }
    fn parameters(&self) -> Value {
        json!({ "type": "object", "properties": {} })
    }
    fn category(&self) -> &str {
        "agent-comm"
    }
    fn is_read_only(&self) -> bool {
        true
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let Some(me) = caller_session(&args).map(str::to_string) else {
            bail!(
                "space_status answers for a session HQ identified: connect with the pane's own session token"
            );
        };
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let row = db
                .with_conn(|c| registry::get(c, &me))?
                .filter(|r| r.status == registry::STATUS_RUNNING)
                .ok_or_else(|| anyhow::anyhow!("the calling session is not running"))?;
            Ok(status_for(&row, &notes_dir()))
        })
        .await?
    }
}

/// The space of `row`'s pane, read from the notes in `dir`. A session with no pane in any space
/// gets the empty answer, not an error.
pub(super) fn status_for(row: &registry::HarnessSessionRow, dir: &std::path::Path) -> Value {
    use hq_host::presence;
    let all = presence::read_all(dir);
    let you = json!({ "session_id": row.id, "pane": row.agent_name, "agent": row.harness });
    let Some(space) = presence::find(&all, Some(row.agent_name.as_str()), None) else {
        return json!({ "you": you, "space": null, "others": [] });
    };
    let others: Vec<Value> = presence::others(&space, Some(row.agent_name.as_str()))
        .into_iter()
        .map(|p| {
            json!({
                "pane": presence::plain(&p.pane),
                "agent": p.agent,
                "state": p.state,
                "cwd": presence::plain(&p.cwd),
                "title": presence::plain(&p.title),
            })
        })
        .collect();
    let events =
        hq_host::space_events::read_recent(dir, &presence::scope_key(&space), RECENT_EVENTS);
    json!({
        "you": you,
        "events": events,
        "space": { "name": presence::plain(&space.name), "folder": presence::plain(&space.folder), "updated": space.updated },
        "others": others,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_host::presence::{PanePresence, Presence};

    fn pane(id: &str, agent: Option<&str>) -> PanePresence {
        PanePresence {
            pane: id.into(),
            tab: "t".into(),
            cwd: "/work/example-app".into(),
            agent: agent.map(str::to_string),
            state: "working".into(),
            since_secs: 5,
            title: "a title".into(),
            asks: None,
        }
    }

    fn row(db: &Database, pane: &str) -> registry::HarnessSessionRow {
        db.with_conn(|c| {
            let id = match registry::adopt(c, "native:desk", pane, "claude", "/work/example-app")? {
                registry::Adopted::Created(id) | registry::Adopted::Existing(id) => id,
                other => panic!("{other:?}"),
            };
            Ok(registry::get(c, &id)?.unwrap())
        })
        .unwrap()
    }

    #[test]
    fn the_answer_is_the_callers_own_space_and_leaves_itself_out() {
        let dir = tempfile::tempdir().unwrap();
        hq_host::presence::write(
            dir.path(),
            &Presence {
                repo: None,
                space: "s1".into(),
                name: "example-app".into(),
                folder: "/work/example-app".into(),
                updated: 1,
                panes: vec![
                    pane("t1", Some("claude")),
                    pane("t2", Some("codex")),
                    pane("t3", None),
                ],
            },
        )
        .unwrap();
        let db = Database::open_memory().unwrap();
        let me = row(&db, "t1");
        let answer = status_for(&me, dir.path());
        assert_eq!(answer["you"]["pane"], "t1");
        let others = answer["others"].as_array().unwrap();
        assert_eq!(others.len(), 1, "a plain shell is not an agent: {answer}");
        assert_eq!(others[0]["pane"], "t2");
    }

    #[test]
    fn a_desktop_row_appears_in_its_own_roster_as_you() {
        let db = Database::open_memory().unwrap();
        let me = row(&db, "t1");
        let roster = db.with_conn(|c| super::super::roster(c, &me.id)).unwrap();
        assert_eq!(roster["members"][0]["session_id"], me.id);
        assert_eq!(roster["members"][0]["you"], true);
        assert_eq!(roster["members"][0]["harness"], "claude");
    }

    #[tokio::test]
    async fn it_answers_only_for_the_session_the_gateway_set_and_refuses_without_one() {
        let db = Arc::new(Database::open_memory().unwrap());
        let a = row(&db, "t1");
        let _b = row(&db, "t2");
        let tool = SpaceStatusTool { db };
        assert!(tool.execute(json!({})).await.is_err());
        // The model names pane t2 in an argument; the answer is still about the attested caller.
        let answer = tool
            .execute(json!({ "pane": "t2", "session_id": "hs-other", "_hq_caller_session": a.id }))
            .await
            .unwrap();
        assert_eq!(answer["you"]["session_id"], a.id);
        assert_eq!(answer["you"]["pane"], "t1");
    }
}
