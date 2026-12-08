//! `wait_for_host`: when work needs a computer that is not connected (a phone cannot run a
//! browser or a local voice model), HQ registers a one-shot wait and tells the owner once the
//! computer is back. The wake comes from events, never a timer: a paired machine connecting
//! (`hq-bridge`) or a host answering the session sweep, both of which call
//! `hq_db::wake_waits::fire_host_up`. See `docs/architecture/wake-waits.md`.

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::{Database, wake_waits};
use serde_json::{Value, json};

use hq_tool_api::registry::{HqTool, ToolPolicy};

pub fn create_wake_tools(db: Arc<Database>) -> Vec<Box<dyn HqTool>> {
    vec![Box::new(WaitForHostTool { db })]
}

pub struct WaitForHostTool {
    db: Arc<Database>,
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// The paired computers that can wake a wait: the machines `host_list` shows because pairing set
/// up their gate. A host configured by hand has no event that says it came back.
fn paired_hosts() -> Vec<String> {
    crate::agent_host::bridge_hosts::load()
        .into_iter()
        .map(|h| h.name)
        .collect()
}

/// The paired host `name` stands for, whatever its case, or why there is none.
fn known_host(name: &str, hosts: &[String]) -> Result<String> {
    if name.is_empty() {
        bail!(
            "name the host to wait for; paired computers: {}",
            hosts.join(", ")
        );
    }
    hosts
        .iter()
        .find(|h| h.eq_ignore_ascii_case(name))
        .cloned()
        .ok_or_else(|| {
            anyhow::anyhow!(
                "'{name}' is not a paired computer HQ can be woken by. Paired computers: {}",
                if hosts.is_empty() {
                    "none".to_string()
                } else {
                    hosts.join(", ")
                }
            )
        })
}

/// Whether the named host answers right now. A host that cannot be resolved or asked is down.
fn host_answers(host: &str) -> bool {
    crate::agent_host::host(Some(host))
        .and_then(|h| h.agents().map_err(Into::into))
        .is_ok()
}

fn view(w: &wake_waits::Wait) -> Value {
    json!({ "id": w.id, "host": w.subject, "purpose": w.purpose, "payload": w.payload, "since": w.created_at })
}

#[async_trait]
impl HqTool for WaitForHostTool {
    fn name(&self) -> &str {
        "wait_for_host"
    }

    fn description(&self) -> &str {
        "Park work that needs a connected computer (not just this phone) until that computer is back. \
         action add: name the host , say what to start in purpose, and keep \
         what is needed to restart in payload (JSON, such as a task id). If the host answers now it \
         says so and nothing is parked: start the work. Otherwise the owner gets ONE reminder the \
         moment the host connects, driven by events, not polling. action list shows parked waits; \
         action cancel drops one by id."
    }

    fn category(&self) -> &str {
        "harness"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("remind me when the laptop is back, needs a host, host offline, wait for computer")
    }

    fn is_destructive(&self) -> bool {
        false
    }

    fn tool_policy(&self) -> ToolPolicy {
        ToolPolicy::Weak
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["add", "list", "cancel"], "default": "add" },
                "host": { "type": "string", "description": "Host name as host_list shows it. Required for add: a paired computer." },
                "purpose": { "type": "string", "description": "What will start, in one line the owner will read." },
                "payload": { "type": "string", "description": "JSON text kept for the restart, such as {\"task_id\":\"...\"}." },
                "id": { "type": "string", "description": "Wait id, for cancel." }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        // A helper session is not the owner's chat: it may not queue reminders to the owner.
        if args
            .get("_hq_caller_session")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
        {
            bail!("wait_for_host is for HQ's own chat; a helper session cannot park work");
        }
        let db = self.db.clone();
        let action = str_arg(&args, "action").unwrap_or("add").to_string();
        let host = str_arg(&args, "host").unwrap_or("").to_string();
        let purpose = str_arg(&args, "purpose").unwrap_or("").to_string();
        let payload = str_arg(&args, "payload").unwrap_or("{}").to_string();
        let id = str_arg(&args, "id").unwrap_or("").to_string();
        tokio::task::spawn_blocking(move || match action.as_str() {
            "list" => Ok(
                json!({ "waits": wake_waits::pending(&db)?.iter().map(view).collect::<Vec<_>>() }),
            ),
            "cancel" => Ok(json!({ "cancelled": wake_waits::cancel(&db, &id)? })),
            "add" => add(
                &db,
                &known_host(&host, &paired_hosts())?,
                &purpose,
                &payload,
            ),
            other => bail!("action must be add, list or cancel, not '{other}'"),
        })
        .await?
    }
}

fn add(db: &Database, host: &str, purpose: &str, payload: &str) -> Result<Value> {
    if !host.is_empty() && host_answers(host) {
        return Ok(
            json!({ "parked": false, "host_up": true, "note": "the host answers now: start the work, nothing was parked" }),
        );
    }
    let wait = wake_waits::add(db, wake_waits::HOST_UP, host, purpose, payload)?;
    // The host may have come back between the check and the insert; asking again closes that gap.
    if host_answers(host) {
        wake_waits::fire_host_up(db, host)?;
        return Ok(
            json!({ "parked": false, "host_up": true, "id": wait.id, "note": "the host came back as this was parked; the owner was reminded" }),
        );
    }
    Ok(json!({
        "parked": true,
        "id": wait.id,
        "note": "tell the owner this needs a connected computer, not just the phone, and that HQ will remind them once, the moment it connects"
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_paired_computer_can_be_waited_for_and_case_does_not_matter() {
        let hosts = vec!["laptop".to_string()];
        assert_eq!(known_host("LapTop", &hosts).unwrap(), "laptop");
        assert!(known_host("", &hosts).is_err());
        let err = known_host("desk", &hosts).unwrap_err().to_string();
        assert!(err.contains("laptop"), "{err}");
    }

    #[tokio::test]
    async fn parking_listing_and_cancelling_work_and_a_helper_is_refused() {
        let db = Arc::new(Database::open_memory().unwrap());
        let tool = WaitForHostTool { db: db.clone() };
        let out = add(&db, "ghost", "make the video", "{\"task_id\":\"t1\"}").unwrap();
        assert_eq!(out["parked"], true);
        let listed = tool.execute(json!({"action": "list"})).await.unwrap();
        assert_eq!(listed["waits"].as_array().unwrap().len(), 1);
        let id = out["id"].as_str().unwrap();
        let gone = tool
            .execute(json!({"action": "cancel", "id": id}))
            .await
            .unwrap();
        assert_eq!(gone["cancelled"], true);
        assert!(tool.execute(json!({"action": "nope"})).await.is_err());
        let helper = tool
            .execute(json!({"purpose": "x", "host": "ghost", "_hq_caller_session": "hs-1"}))
            .await;
        assert!(helper.unwrap_err().to_string().contains("helper"));
    }
}
