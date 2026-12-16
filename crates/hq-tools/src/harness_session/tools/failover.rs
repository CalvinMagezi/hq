//! The narrow Drive exception to the normal rule against starting sessions.

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use serde_json::{Value, json};
use std::sync::Arc;

use crate::agent_host;
use crate::harness_session::{WatchingChat, failover};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub struct HarnessSessionFailoverTool {
    pub(super) db: Arc<Database>,
    pub(super) chat: Option<WatchingChat>,
}

#[async_trait]
impl HqTool for HarnessSessionFailoverTool {
    fn name(&self) -> &str {
        "harness_session_failover"
    }

    fn description(&self) -> &str {
        "Move the session this Drive turn controls to the next healthy harness only when its live screen shows an authentication, quota or sandbox startup failure and it has done no work. This is bounded by agent_host.failover.max_moves (default 2). General starts remain unavailable during Drive."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "session_id": { "type": "string", "description": "The session currently driven by this chat" },
                "exclude": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Lanes to leave out of the choice. This only narrows: HQ still picks the lane from the routing order, and a lane named here is never a preferred target."
                }
            },
            "required": ["session_id"]
        })
    }

    fn category(&self) -> &str {
        "harness"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let chat = self
            .chat
            .as_ref()
            .context("failover is available only during a Drive turn")?;
        if !chat.driver_turn || chat.from_ask {
            bail!("failover is permitted only during a Drive turn");
        }
        let session_id = arg_str(&args, "session_id");
        let db = self.db.clone();
        let row = db
            .with_conn(|c| hq_db::harness_sessions_registry::get(c, &session_id))?
            .context("the session does not exist")?;
        let exclude: Vec<String> = args["exclude"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if row.owner_thread.as_deref() == Some(chat.thread.as_str())
            && let Some(moved) = failover::already_moved(&db, &row)
        {
            return Ok(already_json(&moved));
        }
        if row.owner_thread.as_deref() != Some(chat.thread.as_str())
            || !row.drive
            || row.status != hq_db::harness_sessions_registry::STATUS_RUNNING
        {
            bail!("the session is not the running session this Drive turn controls");
        }
        let host = agent_host::host(Some(&row.host))?;
        let screen_host = host.clone();
        let target = row.agent_name.clone();
        let screen = agent_host::blocking(move || screen_host.read(&target, 40)).await??;
        let cfg = hq_core::config::HqConfig::load()?;
        let outcome =
            failover::attempt_from_driver(&db, &cfg, &row, &screen, chat, host, &exclude).await;
        match outcome {
            failover::Outcome::Moved(moved) => Ok(json!({
                "status": "failed_over",
                "session_id": moved.session,
                "harness": moved.harness,
                "failed_harness": moved.from_harness,
                "routing": moved.routing
            })),
            failover::Outcome::AlreadyMoved(moved) => Ok(already_json(&moved)),
            failover::Outcome::NoLane { why, routing } => {
                record_decline(&db, &row.id, &why, Some(&routing));
                bail!("{why}. Routing: {routing}")
            }
            failover::Outcome::Declined(why) => {
                record_decline(&db, &row.id, &why, None);
                bail!(why)
            }
            failover::Outcome::Worked(why) | failover::Outcome::Pending(why) => bail!(why),
        }
    }
}

fn already_json(moved: &failover::Moved) -> Value {
    json!({
        "status": "already_failed_over",
        "session_id": moved.session,
        "harness": moved.harness,
        "failed_harness": moved.from_harness,
        "routing": moved.routing
    })
}

/// A decline on the tool path is a session event too, with every lane routing rejected.
fn record_decline(db: &Arc<Database>, id: &str, why: &str, routing: Option<&Value>) {
    let detail = json!({ "why": why, "routing": routing, "via": "drive_tool" }).to_string();
    let id = id.to_string();
    if let Err(e) = db.with_conn(move |c| {
        hq_db::harness_sessions_registry::record_event(
            c,
            &id,
            "failover_declined",
            "hq",
            Some(&detail),
        )
    }) {
        tracing::warn!(error = %e, "failover: could not record the decline");
    }
}
