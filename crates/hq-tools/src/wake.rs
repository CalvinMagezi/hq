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

pub fn create_wake_tools(db: Arc<Database>, chat: Option<String>) -> Vec<Box<dyn HqTool>> {
    vec![Box::new(WaitForHostTool { db, chat })]
}

pub struct WaitForHostTool {
    db: Arc<Database>,
    /// The web chat this session answers, where parked work is carried on.
    chat: Option<String>,
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Whether HQ may carry this wait on by itself. Only HQ's own chat leaves such work, which the
/// session marker only its runtime can set shows. A call from any other client, such as an agent
/// over MCP with or without a key, only reminds the owner.
fn may_resume(args: &Value) -> bool {
    // The native session marker of the provenance module, which this layer may not import.
    args.get("_hq_native_session").is_some()
        && args.get(hq_db::actors::ACTOR_ARG).is_none()
        && !args
            .get("remind_only")
            .and_then(Value::as_bool)
            .unwrap_or(false)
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
         action add: name the host, say what to do in purpose, and keep what is needed to do it in \
         payload (JSON, such as a task id). If the host answers now it says so and nothing is \
         parked: start the work. Otherwise, the moment the host connects, you get a turn in this \
         chat to do it yourself and the owner a short note. Set remind_only when the owner wants \
         to start it by hand. action list shows parked waits; action cancel drops one by id."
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
                "id": { "type": "string", "description": "Wait id, for cancel." },
                "remind_only": { "type": "boolean", "description": "Only remind the owner; do not do it by yourself." }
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
        let chat = self.chat.clone();
        let action = str_arg(&args, "action").unwrap_or("add").to_string();
        let host = str_arg(&args, "host").unwrap_or("").to_string();
        let purpose = str_arg(&args, "purpose").unwrap_or("").to_string();
        let payload = str_arg(&args, "payload").unwrap_or("{}").to_string();
        let id = str_arg(&args, "id").unwrap_or("").to_string();
        let resume = may_resume(&args);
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
                resume,
                chat.as_deref(),
            ),
            other => bail!("action must be add, list or cancel, not '{other}'"),
        })
        .await?
    }
}

fn add(
    db: &Database,
    host: &str,
    purpose: &str,
    payload: &str,
    resume: bool,
    chat: Option<&str>,
) -> Result<Value> {
    if !host.is_empty() && host_answers(host) {
        return Ok(
            json!({ "parked": false, "host_up": true, "note": "the host answers now: start the work, nothing was parked" }),
        );
    }
    let kind = wake_waits::HOST_UP;
    let wait = wake_waits::add_from(db, kind, host, purpose, payload, resume, chat)?;
    // The host may have come back between the check and the insert; asking again closes that gap.
    if host_answers(host) {
        wake_waits::fire_host_up(db, host)?;
        return Ok(
            json!({ "parked": false, "host_up": true, "id": wait.id, "note": "the host came back as this was parked; the owner was reminded" }),
        );
    }
    let note = if resume {
        "tell the owner this needs a connected computer, not just the phone, and that you will pick it up yourself in this chat the moment it connects"
    } else {
        "tell the owner this needs a connected computer, not just the phone, and that HQ will remind them once, the moment it connects"
    };
    Ok(json!({ "parked": true, "id": wait.id, "picks_up_by_itself": resume, "note": note }))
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
        let tool = WaitForHostTool {
            db: db.clone(),
            chat: None,
        };
        let out = add(
            &db,
            "ghost",
            "make the video",
            "{\"task_id\":\"t1\"}",
            false,
            None,
        )
        .unwrap();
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

    #[test]
    fn only_hqs_own_chat_leaves_work_that_starts_by_itself() {
        let session = "_hq_native_session";
        assert!(may_resume(&json!({ session: "s1" })));
        assert!(!may_resume(&json!({})), "a local MCP client has no marker");
        assert!(!may_resume(&json!({ session: "s1", "remind_only": true })));
        assert!(!may_resume(
            &json!({ session: "s1", "_hq_actor": "grant:abc" })
        ));
    }
}
