//! The `harness_session_handover` tool: the owner (or a lead) moves a task's work to another
//! helper by hand. The automatic triggers call [`super::live::supervisor_command`].

use super::decide::Cause;
use super::engine::{Request, handover};
use super::live::Live;
use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;
use serde_json::{Value, json};
use std::sync::Arc;

pub struct HarnessSessionHandoverTool {
    pub(in crate::harness_session) db: Arc<Database>,
}

#[async_trait]
impl HqTool for HarnessSessionHandoverTool {
    fn name(&self) -> &str {
        "harness_session_handover"
    }
    fn description(&self) -> &str {
        "Hand a task's work from one helper session to another without losing it: saves a handover packet on the task, commits uncommitted files as a safety commit, pushes the branch when the next helper runs elsewhere, stops the outgoing session, starts the next one on the same branch (same pull request), and moves the watching chat to it. `to` is any helper lane or hq-edge; omit it and HQ picks the first lane that is not resting. A computer that dropped off with unpushed work is waited for, never forked. Automatic hand-overs are capped at two per task per hour, and the same error on two different helpers stops the task for review."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "session_id": { "type": "string", "description": "The session whose work moves" },
                "to": { "type": "string", "description": "Harness to hand to (a helper lane, or hq-edge). Default: the first usable lane." },
                "reason": { "type": "string", "enum": ["manual", "quota", "auth", "stalled"], "description": "Why. Default manual." },
                "error": { "type": "string", "description": "The error the outgoing helper hit, if any. Only a hash is kept; it is how HQ notices two helpers failing the same way." },
                "repo": { "type": "string", "description": "owner/name, when the task does not name it" },
                "folder": { "type": "string", "description": "Only when handing hq-edge work back to a helper: the repository folder on the owner's computer the helper starts in (absolute path). Required then; never guessed." },
                "to_host": { "type": "string", "description": "Only when handing hq-edge work back to a helper: the host (a paired computer) it runs on. Default: the configured default host." },
                "do_not_repeat": { "type": "array", "items": { "type": "string" }, "description": "Things the next helper must not try again" }
            },
            "required": ["session_id"]
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        crate::harness_session::refuse_if_spawned(&args)?;
        let id = arg_str(&args, "session_id");
        crate::harness_session::connector_may_drive(&self.db, &args, &id)?;
        let reason = match arg_str(&args, "reason").as_str() {
            "" | "manual" => "manual".to_string(),
            r @ ("quota" | "auth" | "stalled") => r.to_string(),
            other => bail!("`reason` must be manual, quota, auth or stalled, not '{other}'"),
        };
        let error = arg_str(&args, "error");
        // A hand-run handover is the owner's decision: whatever reason or error it names, it is
        // never counted toward the automatic cap or stopped by it. Naming an error still lets
        // the same-error rule see it. Only the supervisor builds `Cause::LaneFailure`.
        let sig = Some(error.trim())
            .filter(|e| !e.is_empty())
            .map(hq_db::tasks::error_signature);
        let cause = match (reason.as_str(), &sig) {
            ("manual", None) => Cause::Manual,
            (r, _) => Cause::Requested {
                kind: r.to_string(),
                sig: sig.clone(),
            },
        };
        let cfg = hq_core::config::HqConfig::load()?;
        let key = id.clone();
        let Some(row) = self
            .db
            .with_conn(move |c| hq_db::harness_sessions_registry::get(c, &key))?
        else {
            bail!("no harness session '{id}'");
        };
        // An `hq-edge` row has no computer of its own: the helper that takes the work back runs on
        // the host the caller named (or the default), never on a placeholder.
        let to_host = Some(arg_str(&args, "to_host")).filter(|h| !h.trim().is_empty());
        let host = match crate::harness_session::edge::is_edge(&row) {
            true => crate::agent_host::host(to_host.as_deref()),
            false => crate::agent_host::host(Some(row.host.as_str())),
        }?;
        let world = Live {
            db: self.db.clone(),
            cfg,
            host,
        };
        let list = |k: &str| -> Vec<String> {
            args.get(k)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        handover(
            &self.db,
            &world,
            Request {
                session_id: id,
                to: Some(arg_str(&args, "to")).filter(|t| !t.trim().is_empty()),
                cause,
                repo: Some(arg_str(&args, "repo")).filter(|t| !t.trim().is_empty()),
                do_not_repeat: list("do_not_repeat"),
                grace_secs: super::decide::DEFAULT_GRACE_SECS,
                now: chrono::Utc::now().timestamp(),
                target_folder: Some(arg_str(&args, "folder")).filter(|f| !f.trim().is_empty()),
                untrusted_turn: args
                    .get(crate::harness_session::UNTRUSTED_TURN_ARG)
                    .and_then(Value::as_bool)
                    == Some(true),
            },
        )
        .await
    }
}
