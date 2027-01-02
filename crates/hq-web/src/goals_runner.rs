//! Runs the goal loop (`hq_tools::goals::pass`) from the server: its helpers are ordinary
//! harness sessions, its checks and planning are one-shot model calls with no tools. One pass runs
//! at a time, off the driver's tick, since a check can take minutes.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::config::HqConfig;
use hq_core::goal::Evidence;
use hq_core::types::{ChatMessage, MessageRole};
use hq_db::harness_sessions_registry as registry;
use hq_llm::provider::{ChatRequest, LlmProvider};
use hq_tools::goals::checks::{HqProbe, Probe, github_api_path};
use hq_tools::goals::crew::{CheckJob, Crew, Job, NotStarted, Planner, Reviewed};
use hq_tools::goals::pass;
use hq_tools::goals::reach::{self, Brought};
use hq_tools::harness_session::{Purpose, failover};
use hq_tools::tasks::verify::reviewer::family_of;
use serde_json::{Value, json};

use crate::WsState;

mod quiet;

const SPAWN_TOOL: &str = "harness_session_spawn";
const NOTICE_KIND: &str = "goal";
/// How much of one page or file the checker reads.
const EVIDENCE_CHARS: usize = 4_000;
const MAX_EVIDENCE: usize = 6;
/// How much of a helper's prompt goes on its step for the next one.
const ASKED_CHARS: usize = 200;
const PASS_LIMIT: Duration = Duration::from_secs(45 * 60);

static RUNNING: AtomicBool = AtomicBool::new(false);

pub(crate) struct Model<'a> {
    pub(crate) router: &'a hq_llm::router::LlmRouter,
    pub(crate) model: String,
}

#[async_trait]
impl Planner for Model<'_> {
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
    config: &'a HqConfig,
    router: &'a hq_llm::router::LlmRouter,
    /// The models that may check a step, the default one first.
    checkers: Vec<String>,
}

/// The first model that is not of the family that did the work; the default when there is none.
fn checker(models: &[String], worker: &str) -> String {
    models
        .iter()
        .find(|m| worker.is_empty() || family_of(m) != worker)
        .or(models.first())
        .cloned()
        .unwrap_or_default()
}

/// The API path of `url` when it is a pull request in one of the goal's repositories.
fn pull_request(check: &CheckJob, url: &str) -> Option<String> {
    github_api_path(url, &check.repos).filter(|api| api.contains("/pulls/"))
}

/// What GitHub says about a pull request, asked through the goal's computers, which hold the
/// sign-in a private repository needs.
async fn read_pull(hosts: &[String], api: &str) -> Option<String> {
    let jq =
        "{title, state, merged, merged_at, merge_commit_sha, head: .head.sha, base: .base.ref}";
    let argv: Vec<String> = ["gh", "api", api, "--jq", jq].map(String::from).to_vec();
    for host in hosts {
        if let Ok((0, out)) = HqProbe.run(Some(host), "/", &argv).await {
            return Some(out.chars().take(EVIDENCE_CHARS).collect());
        }
    }
    None
}

/// The command or question of a recorded dialog, on one short line.
fn asked(detail: &str) -> Option<String> {
    let detail: Value = serde_json::from_str(detail).ok()?;
    let dialog = &detail["dialog"];
    let words = dialog["command"]
        .as_str()
        .or_else(|| dialog["question"].as_str())?;
    let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
    (!line.is_empty()).then(|| line.chars().take(ASKED_CHARS).collect())
}

async fn observe(state: &WsState, check: &CheckJob) -> Value {
    let mut out = Vec::new();
    for (i, ev) in check.evidence.iter().take(MAX_EVIDENCE).enumerate() {
        let id = format!("o{}", i + 1);
        out.push(match ev {
            Evidence::Link { url } if pull_request(check, url).is_some() => {
                let api = pull_request(check, url).unwrap_or_default();
                match read_pull(&check.hosts, &api).await {
                    Some(text) => {
                        json!({ "id": id, "kind": "pull_request", "url": url, "text": text })
                    }
                    None => json!({ "id": id, "kind": "page", "url": url, "exists": true }),
                }
            }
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
    if !check.record.is_empty() {
        out.push(json!({
            "id": format!("o{}", out.len() + 1),
            "kind": "hq_record",
            "text": format!(
                "HQ's own record, not a claim by any worker:\n{}",
                check.record.join("\n")
            ),
        }));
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
            "label": format!("{} {}", job.goal_id, job.title),
            "prompt": job.prompt,
        });
        if let Some(host) = &job.host {
            args["host"] = json!(host);
        }
        if !job.avoid.is_empty() {
            args["_hq_avoid"] = json!(job.avoid);
        }
        if !job.needs.is_empty() {
            args["needs"] = json!(job.needs);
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
        // Between the failed session and its replacement there is nothing to show, and dropping
        // the helper there would put a second one on the step.
        if failover::in_flight(session) {
            return true;
        }
        self.state
            .db
            .with_conn(|c| registry::get(c, session))
            // Unknown is not gone: the step's claim expires by itself.
            .map(|row| row.is_some_and(|r| r.status == registry::STATUS_RUNNING))
            .unwrap_or(true)
    }

    async fn waiting_since(&self, session: &str) -> Option<i64> {
        self.state
            .db
            .with_conn(|c| {
                let waiting = registry::get(c, session)?.is_some_and(|r| {
                    r.status == registry::STATUS_RUNNING
                        && r.last_agent_status.as_deref() == Some("blocked")
                });
                Ok(match waiting {
                    true => registry::latest_event_of(c, session, &["blocked"])?.map(|e| e.1),
                    false => None,
                })
            })
            .ok()
            .flatten()
    }

    async fn quiet_since(&self, session: &str) -> Option<i64> {
        let (row, screen) = self
            .state
            .db
            .with_conn(|c| {
                Ok((
                    registry::get(c, session)?,
                    registry::last_snapshot(c, session)?,
                ))
            })
            .ok()?;
        let row = row?;
        if row.status != registry::STATUS_RUNNING {
            return None;
        }
        let now = chrono::Utc::now().timestamp();
        quiet::since(session, row.last_seen_at.as_deref(), &screen?, now)
    }

    async fn lane_failure(&self, session: &str) -> Option<&'static str> {
        if failover::in_flight(session) {
            return None;
        }
        let screen = self
            .state
            .db
            .with_conn(|c| registry::last_snapshot(c, session))
            .ok()
            .flatten()?;
        // A broad phrase is ordinary output of a helper that is working.
        failover::classify(&screen)
            .filter(|f| !f.broad)
            .map(|f| f.words())
    }

    async fn untouched(&self, session: &str) -> bool {
        let (db, id) = (Arc::new(self.state.db.clone()), session.to_string());
        tokio::task::spawn_blocking(move || {
            let row = db.with_conn(|c| registry::get(c, &id)).ok().flatten()?;
            let host = hq_tools::agent_host::host(Some(&row.host)).ok()?;
            Some(failover::work_done(&db, &*host, &row) == failover::Work::Nothing)
        })
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
    }

    async fn asking(&self, session: &str) -> Option<String> {
        let (event, _) = self
            .state
            .db
            .with_conn(|c| registry::latest_event_of(c, session, &["blocked"]))
            .ok()
            .flatten()?;
        asked(event.detail.as_deref()?)
    }

    async fn computers(&self, skill: &str, repo: Option<&str>) -> Vec<String> {
        let purpose = match skill {
            "code" => Purpose::Code,
            _ => Purpose::Research,
        };
        let db = Arc::new(self.state.db.clone());
        let (config, repo) = (self.config.clone(), repo.map(str::to_string));
        tokio::task::spawn_blocking(move || {
            let hosts = hq_tools::agent_host::all_hosts().ok()?;
            let now = chrono::Utc::now().timestamp();
            Some(reach::ready_computers(
                &db,
                &config,
                &hosts,
                purpose,
                repo.as_deref(),
                now,
            ))
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
    }

    async fn bring(&self, host: &str, folder: &str, repo: &str) -> Result<Brought, String> {
        let (host, folder, repo) = (host.to_string(), folder.to_string(), repo.to_string());
        tokio::task::spawn_blocking(move || {
            let host = hq_tools::agent_host::host(Some(&host)).map_err(|e| e.to_string())?;
            reach::bring(&*host, &folder, &repo)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
    }

    async fn review(&self, check: &CheckJob) -> Reviewed {
        let observations = observe(self.state, check).await;
        let model = Model {
            router: self.router,
            model: checker(&self.checkers, &check.worker),
        };
        hq_tools::goals::review::by_model(&model, &model.model, check, observations).await
    }
}

/// The spot check and the goal idea are weekly, so looking once an hour is plenty.
fn weekly(state: &WsState) {
    static LOOKED: AtomicI64 = AtomicI64::new(0);
    let now = chrono::Utc::now().timestamp();
    if state.profile().is_lite() || now - LOOKED.load(Ordering::SeqCst) < 3600 {
        return;
    }
    LOOKED.store(now, Ordering::SeqCst);
    if let Err(e) = hq_tools::goals::weekly::run(&state.db, now) {
        tracing::warn!(error = %format!("{e:#}"), "goals: weekly look failed");
    }
}

/// Says in chat what is new about the goals (`ws/goal_job.rs`).
pub(crate) fn report(state: &WsState) {
    // Composed, posted and marked as one, so two callers cannot say the same thing.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let now = chrono::Utc::now().timestamp();
    let updates = match hq_tools::goals::report::pending(&state.db, now) {
        Ok(updates) => updates,
        Err(e) => {
            tracing::warn!(error = %format!("{e:#}"), "goals: could not read what to report");
            return;
        }
    };
    for update in updates {
        // A notice: the owner reads it, and no model is shown it as something HQ said in a turn.
        let meta = json!({
            (hq_db::chat::NOTICE_KEY): {
                "kind": NOTICE_KIND,
                "subject": format!("{}:{}", update.goal_id, update.upto),
                "goal": update.goal_id,
            }
        });
        if crate::ws::post_goal_update(state, &update, &meta)
            && let Err(e) = hq_tools::goals::report::said(&state.db, &update, now)
        {
            tracing::warn!(error = %format!("{e:#}"), "goals: could not mark a report as said");
        }
    }
}

/// Starts one pass unless one is still running.
pub(crate) fn tick(state: &Arc<WsState>) {
    weekly(state);
    report(state);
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
        let router = hq_llm::router::LlmRouter::from_env();
        let model = Model {
            router: &router,
            model: config.default_model.clone(),
        };
        let mut checkers = vec![config.default_model.clone()];
        checkers.extend(config.tasks.verification.reviewers());
        let crew = Helpers {
            state: &state,
            config: &config,
            router: &router,
            checkers,
        };
        let env = pass::Env {
            db: &state.db,
            vault: &state.vault_path,
            config: &config,
            probe: &HqProbe,
            planner: Some(&model),
            crew: &crew,
            now: chrono::Utc::now().timestamp(),
        };
        // One pass runs at a time, so one that hangs would stop every goal until a restart.
        match tokio::time::timeout(PASS_LIMIT, pass::run(&env)).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!(error = %format!("{e:#}"), "goals: pass failed"),
            Err(_) => tracing::warn!("goals: pass took too long and was dropped"),
        }
        report(&state);
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{checker, report};
    use crate::WsState;
    use hq_core::goal::{Spec, State};

    #[test]
    fn a_started_goal_is_said_once_as_a_notice_in_the_main_chat() {
        let vault = std::env::temp_dir().join(format!("hq-goals-test-{}", uuid::Uuid::new_v4()));
        let state = Arc::new(WsState::new(vault, None));
        let now = chrono::Utc::now().timestamp();
        let main = state
            .db
            .with_conn(|c| {
                let spec: Spec = serde_json::from_value(serde_json::json!({
                    "title": "A list of guests worth inviting",
                    "why": "Better guests",
                    "area": "experiment",
                    "done": [{"text": "they pass", "check": {"kind": "count"}, "target": 2}],
                    "first_steps": [],
                    "ends_in_days": 30,
                    "review_every_days": 14,
                    "helpers_at_once": 2,
                    "owner_reserve_percent": 30.0,
                }))?;
                let goal = hq_db::goals::insert(c, &spec, State::Ready, None, now)?;
                hq_db::goals::transition(c, &goal.id, &[State::Ready], State::Active, None, now)?;
                hq_db::goals::log(c, &goal.id, "started", "Started.", now)?;
                Ok(hq_db::chat::main_thread(c)?.thread_id)
            })
            .unwrap();
        report(&state);
        report(&state);
        let said = state
            .db
            .with_conn(|c| hq_db::chat::get_messages(c, &main, 10))
            .unwrap();
        assert_eq!(said.len(), 1);
        assert!(said[0].content.starts_with("I've started the goal"));
        assert!(
            state
                .db
                .with_conn(|c| hq_db::chat::notice_exists(
                    c,
                    &main,
                    "goal",
                    &format!("goal-1:{}", 1)
                ))
                .unwrap()
        );
    }

    #[test]
    fn a_goal_reports_into_its_own_job_and_the_main_chat_hears_what_needs_the_owner() {
        let vault = std::env::temp_dir().join(format!("hq-goals-test-{}", uuid::Uuid::new_v4()));
        let state = Arc::new(WsState::new(vault, None));
        let now = chrono::Utc::now().timestamp();
        let log = |kind: &str, text: &str| {
            state
                .db
                .with_conn(|c| hq_db::goals::log(c, "goal-1", kind, text, now))
                .unwrap();
            report(&state);
        };
        let said = |thread: &str| {
            state
                .db
                .with_conn(|c| hq_db::chat::get_messages(c, thread, 50))
                .unwrap()
        };
        let main = state
            .db
            .with_conn(|c| {
                let spec: Spec = serde_json::from_value(serde_json::json!({
                    "title": "A list of guests worth inviting",
                    "why": "Better guests",
                    "area": "experiment",
                    "done": [{"text": "they pass", "check": {"kind": "count"}, "target": 2}],
                    "first_steps": [],
                    "ends_in_days": 30,
                    "review_every_days": 14,
                    "helpers_at_once": 2,
                    "owner_reserve_percent": 30.0,
                }))?;
                let goal = hq_db::goals::insert(c, &spec, State::Ready, None, now)?;
                hq_db::goals::transition(c, &goal.id, &[State::Ready], State::Active, None, now)?;
                Ok(hq_db::chat::main_thread(c)?.thread_id)
            })
            .unwrap();
        log("started", "Started.");
        let job = state
            .db
            .with_conn(hq_db::streams::unfinished)
            .unwrap()
            .remove(0);
        assert_eq!(said(&main).len(), 1);
        assert_eq!(said(&job.thread_id).len(), 1);
        assert!(
            state
                .db
                .with_conn(|c| hq_db::goals::running_in(c, &job.thread_id))
                .unwrap()
        );

        log("passed", "A step passed its check.");
        assert_eq!(said(&main).len(), 1, "progress stays in the job");
        assert_eq!(said(&job.thread_id).len(), 2);

        log("stuck", "the sign-in has ended");
        assert_eq!(said(&main).len(), 2, "what needs the owner comes out");
        assert!(said(&main)[1].content.contains("I need you"));

        state
            .db
            .with_conn(|c| {
                hq_db::goals::transition(c, "goal-1", &[State::Active], State::Met, None, now)
            })
            .unwrap();
        log("met", "Every part passed.");
        assert_eq!(said(&main).len(), 3);
        let ended = state
            .db
            .with_conn(|c| hq_db::streams::of(c, &job.thread_id))
            .unwrap()
            .unwrap();
        assert_eq!(ended.status, hq_db::streams::DONE);
    }

    #[test]
    fn a_step_is_checked_by_another_family_where_one_is_set_up() {
        let models = ["openai/gpt-x".to_string(), "claude-x".to_string()];
        assert_eq!(checker(&models, "openai"), "claude-x");
        assert_eq!(checker(&models, "anthropic"), "openai/gpt-x");
        assert_eq!(checker(&models, ""), "openai/gpt-x");
        assert_eq!(checker(&models[..1], "openai"), "openai/gpt-x");
    }
}
