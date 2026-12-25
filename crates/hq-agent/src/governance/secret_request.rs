//! `secret_request`: zero-knowledge intake tool for requesting secrets from the owner.
//!
//! Creates a metadata-only pending request in `SecretRequestStore` and emits an Inbox/Web card
//! alongside `owner_ask` cards. Raw secret values are never seen by this tool, never stored in
//! SQLite, and never returned in the tool result — only metadata (`status`, `request_id`,
//! `vars_delivered`, `target_summary`).

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::{ToolResult, ValueItem, ValueKind};
use hq_db::value_items;
use hq_tools::secret_intake::{
    DEFAULT_ENV_FILE, DEFAULT_TTL_SECS, LockboxTarget, PendingSecretView, SECRET_REQUEST_SOURCE,
    SecretRequestCreate, SecretRequestStore, SecretResolution, SecretStatus, SecretVarSpec,
    TARGET_KINDS, TARGET_LOCKBOX, dedup_key, target_summary,
};
use serde_json::{Value, json};

use super::TaintTracker;
use super::owner_approval::OwnerApproval;
use crate::tools::AgentTool;

pub const SECRET_REQUEST_TOOL: &str = "secret_request";

const DESCRIPTION: &str = "Request secret environment variables from the owner via a masked \
zero-knowledge card in Web chat and Inbox. The owner enters the values directly and HQ delivers \
them straight to the chosen target (the Lockbox, where HQ keeps the keys it uses itself, a git-ignored env file, the host Keychain, a helper session's environment, or Convex or Vercel) without the model ever seeing the values. \
Returns metadata only: { status: \"delivered\" | \"cancelled\" | \"expired\", request_id, \
vars_delivered, target_summary }.";

/// Optional callback invoked when a pending secret request is created (e.g. WS broadcast).
pub type SecretCreatedCallback = Arc<dyn Fn(&PendingSecretView) + Send + Sync>;

pub struct SecretRequestTool {
    store: Arc<SecretRequestStore>,
    approval: Arc<OwnerApproval>,
    taint: TaintTracker,
    on_created: Option<SecretCreatedCallback>,
}

impl SecretRequestTool {
    pub fn new(
        store: Arc<SecretRequestStore>,
        approval: Arc<OwnerApproval>,
        taint: TaintTracker,
        on_created: Option<SecretCreatedCallback>,
    ) -> Self {
        Self {
            store,
            approval,
            taint,
            on_created,
        }
    }

    fn thread_id(&self) -> Option<String> {
        self.approval
            .scope
            .strip_prefix("web:")
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    fn parse_args(&self, args: &Value) -> Result<SecretRequestCreate, String> {
        let str_field = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let target_kind = str_field("target_kind")
            .ok_or_else(|| {
                format!(
                    "`target_kind` is required (one of {})",
                    TARGET_KINDS.join(", ")
                )
            })?
            .to_string();
        if !TARGET_KINDS.contains(&target_kind.as_str()) {
            return Err(format!(
                "unsupported `target_kind` {target_kind:?}; use one of {}",
                TARGET_KINDS.join(", ")
            ));
        }
        if target_kind == TARGET_LOCKBOX {
            return self.lockbox_args(args);
        }
        let host = str_field("host").ok_or("`host` is required")?.to_string();
        // The store checks which kinds need a folder; the keychain and a helper's environment do not.
        let cwd = str_field("cwd").unwrap_or_default().to_string();
        let env_file = str_field("env_file")
            .unwrap_or(DEFAULT_ENV_FILE)
            .to_string();
        let reason = str_field("reason")
            .ok_or("`reason` is required")?
            .to_string();
        let ttl_secs = args
            .get("ttl_secs")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_TTL_SECS);

        let raw_vars = args
            .get("vars")
            .and_then(Value::as_array)
            .ok_or("`vars` must be a non-empty array of { name, label?, optional? }")?;
        if raw_vars.is_empty() {
            return Err("`vars` must contain at least one variable".into());
        }
        let mut vars = Vec::with_capacity(raw_vars.len());
        for entry in raw_vars {
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("each item in `vars` requires a non-empty `name`")?
                .to_string();
            let label = entry
                .get("label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let optional = entry
                .get("optional")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            vars.push(SecretVarSpec {
                name,
                label,
                optional,
            });
        }

        Ok(SecretRequestCreate {
            thread_id: self.thread_id(),
            host,
            target_kind,
            cwd,
            env_file,
            vars,
            reason,
            ttl_secs,
            environment: str_field("environment").map(str::to_string),
            session_id: str_field("session_id").map(str::to_string),
            service_name: str_field("service_name").map(str::to_string),
            lockbox: None,
        })
    }

    /// A key for the Lockbox: the owner types it once and HQ uses it by name from then on.
    fn lockbox_args(&self, args: &Value) -> Result<SecretRequestCreate, String> {
        let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim();
        let lockbox = hq_lockbox::installed().map_err(|e| e.to_string())?;
        let name = text("item").to_string();
        // Said now, before the owner types a key that could not be kept.
        if let Some(why) = lockbox.trouble() {
            return Err(why);
        }
        let sites = args
            .get("sites")
            .and_then(Value::as_array)
            .ok_or("`sites` lists where the key may be sent, like https://api.example.com")?
            .iter()
            .filter_map(|s| s.as_str().map(str::to_string))
            .collect();
        Ok(SecretRequestCreate {
            thread_id: self.thread_id(),
            host: "HQ".into(),
            target_kind: TARGET_LOCKBOX.into(),
            reason: text("reason").to_string(),
            ttl_secs: args
                .get("ttl_secs")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_TTL_SECS),
            lockbox: Some(LockboxTarget {
                replaces: lockbox.meta(&name).is_ok(),
                name,
                label: text("label").to_string(),
                sites,
                send_as: hq_lockbox::SendAs::parse(text("send_as")).map_err(|e| e.to_string())?,
                account: None,
                more: Vec::new(),
            }),
            ..Default::default()
        })
    }

    fn emit_inbox_item(&self, view: &PendingSecretView) -> Result<String, String> {
        let summary = target_summary(&view.host, &view.cwd, &view.env_file);
        let var_names: Vec<&str> = view.vars.iter().map(|v| v.name.as_str()).collect();
        let title = format!("Secrets requested for {summary}");
        let body = format!("{}\n\nVariables: {}", view.reason, var_names.join(", "));
        let key = dedup_key(view.thread_id.as_deref(), &view.request_id);
        let mut item = ValueItem::new(SECRET_REQUEST_SOURCE, ValueKind::ActionNeeded, title, body)
            .with_dedup_key(key)
            .owner_only(true);
        item.expires_at = Some(view.expires_at);
        let id = item.id.clone();
        value_items::insert(&self.approval.db, &item)
            .map_err(|_| "Could not record secret request in inbox.".to_string())?;
        Ok(id)
    }

    /// Executes the tool and returns metadata-only JSON.
    pub async fn call(&self, args: &Value) -> Result<Value, String> {
        if self.taint.is_unattended() {
            return Err(
                "Nobody is here to enter secrets: this turn runs without the owner. Ask the owner \
                 in a live chat instead."
                    .into(),
            );
        }
        let req = self.parse_args(args)?;
        let (view, mut rx) = self.store.create(req).map_err(|e| e.to_string())?;
        let item_id = self.emit_inbox_item(&view)?;
        if let Some(cb) = &self.on_created {
            cb(&view);
        }

        let wait_dur = wait_duration(&view);
        let resolution = match tokio::time::timeout(wait_dur, async {
            loop {
                if let Some(res) = rx.borrow().clone() {
                    return res;
                }
                if rx.changed().await.is_err() {
                    return SecretResolution {
                        status: SecretStatus::Expired,
                        request_id: view.request_id.clone(),
                        vars_delivered: Vec::new(),
                        target_summary: target_summary(&view.host, &view.cwd, &view.env_file),
                    };
                }
            }
        })
        .await
        {
            Ok(res) => res,
            Err(_) => {
                let _ = value_items::dismiss_by_id(&self.approval.db, &item_id);
                self.store
                    .expire_if_pending(&view.request_id)
                    .unwrap_or_else(|| SecretResolution {
                        status: SecretStatus::Expired,
                        request_id: view.request_id.clone(),
                        vars_delivered: Vec::new(),
                        target_summary: target_summary(&view.host, &view.cwd, &view.env_file),
                    })
            }
        };

        serde_json::to_value(&resolution).map_err(|e| e.to_string())
    }
}

fn wait_duration(view: &PendingSecretView) -> Duration {
    let secs = (view.expires_at - view.created_at).num_seconds().max(1) as u64;
    Duration::from_secs(secs)
}

#[async_trait]
impl AgentTool for SecretRequestTool {
    fn name(&self) -> &str {
        SECRET_REQUEST_TOOL
    }

    fn description(&self) -> &str {
        DESCRIPTION
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["target_kind", "reason"],
            "properties": {
                "host": {
                    "type": "string",
                    "description": "Target host name (e.g. 'local' or paired host name). Required for every kind but lockbox"
                },
                "target_kind": {
                    "type": "string",
                    "enum": ["lockbox", "repo_env", "host_keychain", "helper_env", "convex_env", "vercel_env"],
                    "description": "Where the values go: 'lockbox' (a tool's API key HQ will use itself, through the `lockbox` tool: give `item`, `sites` and `send_as`, nothing else is needed), 'repo_env' (git-ignored env file), 'host_keychain' (OS Keychain, or an owner-only file on Linux), 'helper_env' (a named helper session's environment at spawn), 'convex_env' or 'vercel_env' (set through that CLI, value on stdin)"
                },
                "cwd": {
                    "type": "string",
                    "description": "Absolute path to the project directory on the target host. Required for repo_env, convex_env and vercel_env"
                },
                "environment": {
                    "type": "string",
                    "enum": ["development", "preview", "production"],
                    "description": "Deployment environment. Required for vercel_env; optional for convex_env (production uses --prod) and host_keychain"
                },
                "session_id": {
                    "type": "string",
                    "description": "Name of the helper session that will receive the values. Required for helper_env, which must be delivered before that helper starts"
                },
                "service_name": {
                    "type": "string",
                    "description": "Scope name of the keychain entry for host_keychain (default 'default')"
                },
                "env_file": {
                    "type": "string",
                    "description": "Relative git-ignored env file path inside cwd (default: '.env.local')"
                },
                "item": {
                    "type": "string",
                    "description": "lockbox: short name for the key, lowercase, such as 'notion'"
                },
                "label": { "type": "string", "description": "lockbox: what the owner calls it, such as 'Notion, work'" },
                "sites": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "lockbox: every site the key may be sent to, whole, such as https://api.notion.com. The owner sees them on the card and it is never sent anywhere else"
                },
                "send_as": {
                    "type": "string",
                    "description": "lockbox: 'bearer' (default), 'basic' (account name and password), 'header:X-Api-Key', or 'typed' for a website login HQ signs in with through `browser`"
                },
                "vars": {
                    "type": "array",
                    "description": "Required for every kind but lockbox",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "required": ["name"],
                        "properties": {
                            "name": { "type": "string", "description": "POSIX environment variable name" },
                            "label": { "type": "string", "description": "Optional human-readable label" },
                            "optional": { "type": "boolean", "description": "Whether this variable may be left blank" }
                        }
                    }
                },
                "reason": {
                    "type": "string",
                    "description": "Short explanation of why these secrets are needed"
                },
                "ttl_secs": {
                    "type": "integer",
                    "description": "How long the request stays open in seconds (default: 900)"
                }
            }
        })
    }

    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        let text = match self.call(&args).await {
            Ok(v) => v.to_string(),
            Err(e) => e,
        };
        Ok(crate::coding::text_result(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn secret_request_resolves_with_metadata_only_and_never_stores_raw_secret() {
        let db = Arc::new(hq_db::Database::open_memory().unwrap());
        let store = Arc::new(SecretRequestStore::default());
        let approval = OwnerApproval::new(db.clone(), "web:t1");
        let tool = SecretRequestTool::new(store.clone(), approval, TaintTracker::new(), None);

        let store_for_fulfill = store.clone();
        let handle = tokio::spawn(async move {
            // Wait briefly for request to appear, then fulfill with metadata only.
            for _ in 0..50 {
                let pending = store_for_fulfill.list_pending();
                if let Some(req) = pending.first() {
                    store_for_fulfill
                        .begin_fulfill(&req.request_id, &["API_KEY".into()])
                        .unwrap();
                    store_for_fulfill.complete_fulfill(
                        &req.request_id,
                        vec!["API_KEY".into()],
                        "laptop:my-app/.env.local".into(),
                    );
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("pending request never appeared");
        });

        let result = tool
            .call(&json!({
                "host": "laptop",
                "target_kind": "repo_env",
                "cwd": "/srv/work/app",
                "vars": [{ "name": "API_KEY", "label": "API Key" }],
                "reason": "Run integration tests"
            }))
            .await
            .unwrap();
        handle.await.unwrap();

        assert_eq!(result["status"], "delivered");
        assert_eq!(result["vars_delivered"], json!(["API_KEY"]));
        assert_eq!(result["target_summary"], "laptop:my-app/.env.local");
        assert!(result["request_id"].as_str().is_some());

        // Inbox ValueItem exists with metadata only.
        let items = value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].source_task, SECRET_REQUEST_SOURCE);
    }

    #[tokio::test]
    async fn unattended_turn_refuses_secret_request() {
        let db = Arc::new(hq_db::Database::open_memory().unwrap());
        let store = Arc::new(SecretRequestStore::default());
        let approval = OwnerApproval::new(db, "web:t1");
        let taint = TaintTracker::new();
        taint.set_unattended();
        let tool = SecretRequestTool::new(store, approval, taint, None);

        let err = tool
            .call(&json!({
                "host": "laptop",
                "target_kind": "repo_env",
                "cwd": "/srv/work/app",
                "vars": [{ "name": "API_KEY" }],
                "reason": "Need key"
            }))
            .await
            .unwrap_err();
        assert!(err.contains("Nobody is here"), "{err}");
    }
}
