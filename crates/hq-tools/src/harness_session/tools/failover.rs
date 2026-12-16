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
                    "description": "Lanes to leave out of the choice (case-insensitive). This only narrows and cannot pin a single remaining lane when multiple healthy lanes exist: HQ still picks from the routing order."
                }
            },
            "required": ["session_id"]
        })
    }

    fn category(&self) -> &str {
        "harness"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        self.execute_with(
            args,
            |name| agent_host::host(Some(name)),
            hq_core::config::HqConfig::load,
        )
        .await
    }
}

impl HarnessSessionFailoverTool {
    async fn execute_with(
        &self,
        args: Value,
        resolve_host: impl FnOnce(&str) -> Result<agent_host::Host>,
        load_cfg: impl FnOnce() -> Result<hq_core::config::HqConfig>,
    ) -> Result<Value> {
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
        let host = resolve_host(&row.host)?;
        let screen_host = host.clone();
        let target = row.agent_name.clone();
        let screen = agent_host::blocking(move || screen_host.read(&target, 40)).await??;
        let cfg = load_cfg()?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_host::scripted::ScriptedHost;
    use hq_core::config::HqConfig;
    use hq_db::harness_sessions_registry::{self as registry, NewSession, Placement};
    use std::os::unix::fs::PermissionsExt;

    fn driver_chat() -> WatchingChat {
        WatchingChat {
            thread: "th-1".into(),
            driver_turn: true,
            drive_new: false,
            drive_after_untrusted: false,
            from_ask: false,
        }
    }

    fn seed_driven(db: &Arc<Database>, id: &str) {
        db.with_conn(|c| {
            registry::insert(
                c,
                &NewSession {
                    id,
                    harness: "claude-code",
                    label: "test",
                    cwd: "/t",
                    mission_id: None,
                    placement: Placement {
                        host: "local",
                        agent_name: id,
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: None,
                },
            )?;
            registry::watch_from_chat(c, id, "th-1", true)?;
            hq_db::session_briefs::record(c, id, "fix the bug")?;
            hq_db::session_checkouts::record(
                c,
                &hq_db::session_checkouts::NewCheckout {
                    session_id: id,
                    folder: "/t",
                    worktree: None,
                    repo: None,
                    branch: None,
                    detached: None,
                    owns: &[],
                    head: Some("abc"),
                },
            )?;
            Ok(())
        })
        .unwrap();
    }

    fn screen_host(screen: &str) -> (tempfile::TempDir, agent_host::Host) {
        let dir = tempfile::tempdir().unwrap();
        let tree =
            r#"{"id":"x","result":{"branch":null,"head":"abc","changed":0,"ahead":0,"behind":0}}"#;
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in\n  *\"agent read\"*) printf '%s' '{}' ;;\n  *\"worktree status\"*) printf '%s' '{tree}' ;;\n  *) exit 2 ;;\nesac\n",
            screen.replace('\'', "")
        );
        let path = dir.path().join("scripted-host");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        (
            dir,
            Arc::new(ScriptedHost::new(path).without_binary_preflight()),
        )
    }

    fn declined_details(db: &Arc<Database>, id: &str) -> Vec<Value> {
        let id = id.to_string();
        db.with_conn(move |c| registry::list_events(c, &id, 50))
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "failover_declined")
            .filter_map(|e| e.detail.and_then(|d| serde_json::from_str(&d).ok()))
            .collect()
    }

    #[tokio::test]
    async fn tool_path_records_failover_declined_on_no_lane() {
        let db = Arc::new(Database::open_memory().unwrap());
        seed_driven(&db, "hs-tool-nl");
        let (_dir, host) = screen_host("Invalid API key · Please run /login\n");
        let mut cfg = HqConfig::default();
        cfg.agent_host.routing.code = vec!["claude-code".into(), "codex".into(), "cursor".into()];
        let tool = HarnessSessionFailoverTool {
            db: db.clone(),
            chat: Some(driver_chat()),
        };
        let err = tool
            .execute_with(
                json!({"session_id": "hs-tool-nl", "exclude": ["codex", "cursor"]}),
                |_| Ok(host),
                || Ok(cfg),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("Routing:"), "{err}");

        let declined = declined_details(&db, "hs-tool-nl");
        assert_eq!(declined.len(), 1, "{declined:?}");
        assert_eq!(declined[0]["via"], "drive_tool");
        assert!(declined[0]["why"].as_str().is_some_and(|w| !w.is_empty()));
        let skipped = declined[0]["routing"]["skipped"].as_array().unwrap();
        assert!(
            skipped.iter().any(|s| s["harness"] == "codex"),
            "{skipped:?}"
        );
    }

    #[tokio::test]
    async fn tool_path_records_failover_declined_on_declined_outcome() {
        let db = Arc::new(Database::open_memory().unwrap());
        seed_driven(&db, "hs-tool-dec");
        let (_dir, host) = screen_host("working normally...\n> ");
        let cfg = HqConfig::default();
        let tool = HarnessSessionFailoverTool {
            db: db.clone(),
            chat: Some(driver_chat()),
        };
        let err = tool
            .execute_with(
                json!({"session_id": "hs-tool-dec"}),
                |_| Ok(host),
                || Ok(cfg),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("does not show"), "{err}");

        let declined = declined_details(&db, "hs-tool-dec");
        assert_eq!(declined.len(), 1, "{declined:?}");
        assert_eq!(declined[0]["via"], "drive_tool");
        assert!(declined[0]["routing"].is_null(), "{declined:?}");
    }
}
