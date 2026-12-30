//! Runs the goal loop (`hq_tools::goals::pass`) from the server: its helpers are ordinary
//! harness sessions, its checks and planning are one-shot model calls with no tools. One pass runs
//! at a time, off the driver's tick, since a check can take minutes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use async_trait::async_trait;
use hq_core::config::HqConfig;
use hq_core::goal::Evidence;
use hq_core::types::{ChatMessage, MessageRole};
use hq_db::harness_sessions_registry as registry;
use hq_llm::provider::{ChatRequest, LlmProvider};
use hq_tools::goals::checks::HqProbe;
use hq_tools::goals::crew::{CheckJob, Crew, Job, NotStarted, Planner, Reviewed};
use hq_tools::goals::pass;
use serde_json::{Value, json};

use crate::WsState;

const SPAWN_TOOL: &str = "harness_session_spawn";
/// How much of one page or file the checker reads.
const EVIDENCE_CHARS: usize = 4_000;
const MAX_EVIDENCE: usize = 6;

static RUNNING: AtomicBool = AtomicBool::new(false);

struct Model {
    router: hq_llm::router::LlmRouter,
    model: String,
}

#[async_trait]
impl Planner for Model {
    async fn ask(&self, rules: &str, input: &str) -> Result<String> {
        let msg = |role, content: &str| ChatMessage {
            image_parts: Vec::new(),
            role,
            content: content.to_string(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            reasoning_content: None,
        };
        let request = ChatRequest {
            model: self.model.clone(),
            messages: vec![
                msg(MessageRole::System, rules),
                msg(MessageRole::User, input),
            ],
            tools: Vec::new(),
            temperature: Some(0.0),
            max_tokens: Some(3_000),
        };
        let reply =
            hq_llm::with_origin(hq_llm::origin::SUPERVISOR, self.router.chat(&request)).await?;
        anyhow::ensure!(
            !reply.message.content.trim().is_empty(),
            "the model's answer came back empty"
        );
        Ok(reply.message.content)
    }
}

struct Helpers<'a> {
    state: &'a WsState,
    model: &'a Model,
}

async fn observe(state: &WsState, check: &CheckJob) -> Value {
    let mut out = Vec::new();
    for (i, ev) in check.evidence.iter().take(MAX_EVIDENCE).enumerate() {
        let id = format!("o{}", i + 1);
        out.push(match ev {
            Evidence::Link { url } => {
                match hq_tools_web::web::web_fetch_direct(url, EVIDENCE_CHARS).await {
                    Ok(page) => {
                        json!({ "id": id, "kind": "page", "url": url, "text": page.content })
                    }
                    Err(e) => {
                        json!({ "id": id, "kind": "page", "url": url, "unreadable": e.to_string() })
                    }
                }
            }
            Evidence::File { path, .. } => {
                let text = tokio::fs::read_to_string(state.vault_path.join(path))
                    .await
                    .map(|t| t.chars().take(EVIDENCE_CHARS).collect::<String>());
                match text {
                    Ok(text) => json!({ "id": id, "kind": "file", "path": path, "text": text }),
                    // A file on another computer: HQ saw that it exists, not what it says.
                    Err(_) => json!({ "id": id, "kind": "file", "path": path, "exists": true }),
                }
            }
            other => json!({ "id": id, "kind": "reported_by_worker", "text": other.words() }),
        });
    }
    let base = out.len();
    for (i, claim) in check.claims.iter().take(MAX_EVIDENCE).enumerate() {
        out.push(
            json!({ "id": format!("o{}", base + i + 1), "kind": "worker_claim", "text": claim }),
        );
    }
    Value::Array(out)
}

#[async_trait]
impl Crew for Helpers<'_> {
    async fn start(&self, job: &Job) -> Result<String, NotStarted> {
        let registry = self.state.registry();
        let Some(tool) = registry.as_ref().and_then(|r| r.get(SPAWN_TOOL)) else {
            return Err(NotStarted::Failed("no helpers are set up".into()));
        };
        let purpose = match job.skill.as_str() {
            "code" => "code",
            _ => "research",
        };
        let mut args = json!({
            "harness": "auto",
            "purpose": purpose,
            "task_id": job.display_id,
            "label": format!("{} {}", job.goal_id, job.display_id),
            "prompt": job.prompt,
        });
        if let Some(host) = &job.host {
            args["host"] = json!(host);
        }
        if let Some(cwd) = &job.cwd {
            args["cwd"] = json!(cwd);
            if let Some(branch) = &job.branch {
                args["worktree"] = json!({ "branch": branch });
            }
        }
        match tool.execute(args).await {
            Ok(v) => v["session_id"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| NotStarted::Failed("it started without a session id".into())),
            Err(e) => {
                let why = format!("{e:#}");
                Err(if hq_tools::harness_session::choose::is_lane_wait(&why) {
                    NotStarted::Wait(why)
                } else {
                    NotStarted::Failed(why)
                })
            }
        }
    }

    async fn stop(&self, session: &str) {
        let (db, id) = (Arc::new(self.state.db.clone()), session.to_string());
        let out =
            tokio::task::spawn_blocking(move || hq_tools::harness_session::stop(&db, &id)).await;
        if let Ok(Err(e)) = out {
            tracing::debug!(session, error = %e, "goals: could not stop a helper");
        }
    }

    async fn alive(&self, session: &str) -> bool {
        self.state
            .db
            .with_conn(|c| registry::get(c, session))
            // Unknown is not gone: the step's claim expires by itself.
            .map(|row| row.is_some_and(|r| r.status == registry::STATUS_RUNNING))
            .unwrap_or(true)
    }

    async fn review(&self, check: &CheckJob) -> Reviewed {
        let observations = observe(self.state, check).await;
        hq_tools::goals::review::by_model(self.model, &self.model.model, check, observations).await
    }
}

/// Starts one pass unless one is still running.
pub(crate) fn tick(state: &Arc<WsState>) {
    let open = state
        .db
        .with_conn(|c| hq_db::goals::list(c, false))
        .map(|all| {
            all.iter()
                .any(|g| g.state.is_running() || !g.state.takes_work())
        })
        .unwrap_or(false);
    if !open || RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        struct Done;
        impl Drop for Done {
            fn drop(&mut self) {
                RUNNING.store(false, Ordering::SeqCst);
            }
        }
        let _done = Done;
        let config = HqConfig::load().unwrap_or_default();
        let model = Model {
            router: hq_llm::router::LlmRouter::from_env(),
            model: config.default_model.clone(),
        };
        let crew = Helpers {
            state: &state,
            model: &model,
        };
        let env = pass::Env {
            db: &state.db,
            vault: &state.vault_path,
            probe: &HqProbe,
            planner: Some(&model),
            crew: &crew,
            now: chrono::Utc::now().timestamp(),
        };
        if let Err(e) = pass::run(&env).await {
            tracing::warn!(error = %format!("{e:#}"), "goals: pass failed");
        }
    });
}
