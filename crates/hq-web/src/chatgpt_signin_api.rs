//! Connecting a ChatGPT plan from the web app or the phone, with OpenAI's "Sign in with ChatGPT".
//!
//! The page asks for a sign-in (`POST /api/chatgpt/signin`) and opens the address in the answer.
//! The browser comes back to `127.0.0.1` on the device that shows it, so there are three ways the
//! answer reaches HQ:
//!
//! - the browser is on HQ's own computer: HQ listens there and finishes by itself;
//! - the phone app drives a HQ somewhere else: it listens on the phone, passes the port it took,
//!   and hands the address on (`POST /api/chatgpt/signin/callback`);
//! - anything else: the browser shows a page that does not load, and the owner pastes its address,
//!   through the same route.
//!
//! The address carries a one-use code that is worthless without the secret kept here. Tokens are
//! stored in a file only the owner can read and are never returned by any route. These routes sit
//! behind the owner's web token and refuse to run on a server with none, as the Copilot ones do.

use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::State;
use axum::response::IntoResponse;
use hq_core::config::HqConfig;
use hq_llm::chatgpt::{self, Callback, Failure, Listener, Pending, Plan};
use hq_tools::model_control::chatgpt as model;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use crate::WsState;
use crate::error::ApiError;

/// How long a sign-in may take in the browser.
const WAIT: Duration = Duration::from_secs(600);

/// Where the sign-in stands, as the page reads it.
enum Phase {
    Idle,
    Waiting {
        pending: Box<Pending>,
        answer: bool,
        background: bool,
        ends_at: Instant,
    },
    Checking,
    Done,
    Failed(Failure),
}

struct Flow {
    phase: Phase,
    /// Which attempt this is, so a late answer never lands on a newer one.
    attempt: u64,
    listener: Option<JoinHandle<()>>,
}

static FLOW: LazyLock<Mutex<Flow>> = LazyLock::new(|| {
    Mutex::new(Flow {
        phase: Phase::Idle,
        attempt: 0,
        listener: None,
    })
});

/// Tests stand in for OpenAI through this; production leaves it empty.
#[cfg(test)]
pub(crate) static TEST_PLAN: Mutex<Option<(Plan, std::path::PathBuf)>> = Mutex::new(None);

/// The plan's addresses and file, and the config file it is written into.
fn places() -> (Plan, std::path::PathBuf) {
    #[cfg(test)]
    if let Some(found) = TEST_PLAN.lock().unwrap().clone() {
        return found;
    }
    (Plan::default(), HqConfig::config_file_path())
}

fn flow() -> MutexGuard<'static, Flow> {
    FLOW.lock().unwrap_or_else(|e| e.into_inner())
}

fn require_token(state: &WsState) -> Result<(), ApiError> {
    if state.web_auth_enabled() {
        return Ok(());
    }
    Err(ApiError::Forbidden(
        "connecting ChatGPT needs a web token (web_auth_token); run `hq chatgpt signin` on the server instead"
            .into(),
    ))
}

fn view(flow: &Flow) -> Value {
    match &flow.phase {
        Phase::Idle => json!({"phase": "idle"}),
        Phase::Waiting {
            pending, ends_at, ..
        } => {
            let left = ends_at.saturating_duration_since(Instant::now()).as_secs();
            if left == 0 {
                return failed(&Failure::Expired);
            }
            json!({"phase": "waiting", "authorize_url": pending.authorize_url, "expires_in": left})
        }
        Phase::Checking => json!({"phase": "checking"}),
        Phase::Done => json!({"phase": "done"}),
        Phase::Failed(f) => failed(f),
    }
}

fn failed(f: &Failure) -> Value {
    json!({"phase": "failed", "reason": f.word(), "message": f.to_string(), "next": f.next()})
}

/// The sign-in's phase and where the plan stands. The phase is read first: the flow writes the
/// config before it says "done", so a "done" always comes with a config that has the plan.
async fn answer_now() -> Result<Value, ApiError> {
    let mut out = view(&flow());
    let (plan, config_path) = places();
    let status = tokio::task::spawn_blocking(move || {
        HqConfig::load_from_path(&config_path).map(|c| model::status(&c, &plan))
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(|e| ApiError::internal(format!("could not read the HQ config: {e}")))?;
    let fields = serde_json::to_value(status).map_err(ApiError::internal)?;
    for (key, value) in fields.as_object().into_iter().flatten() {
        out[key] = value.clone();
    }
    out["usage_url"] = json!(chatgpt::USAGE_URL);
    Ok(out)
}

/// Trade the browser's answer for tokens and write the plan into the config. An answer that is
/// not for this attempt leaves it waiting.
async fn complete(attempt: u64, callback: Callback) -> Result<(), Failure> {
    let (pending, answer, background, ends_at) = {
        let mut flow = flow();
        if flow.attempt != attempt {
            return Err(Failure::NotOurs);
        }
        match std::mem::replace(&mut flow.phase, Phase::Checking) {
            Phase::Waiting {
                pending,
                answer,
                background,
                ends_at,
            } if ends_at > Instant::now() => (pending, answer, background, ends_at),
            Phase::Waiting { .. } => {
                flow.phase = Phase::Failed(Failure::Expired);
                return Err(Failure::Expired);
            }
            other => {
                flow.phase = other;
                return Err(Failure::NotOurs);
            }
        }
    };
    let (plan, config_path) = places();
    let outcome = match plan.finish(&pending, &callback).await {
        Ok(_) => model::commit(&config_path, &plan, answer, background)
            .await
            .map(|_| ()),
        Err(e) => Err(e),
    };
    let mut flow = flow();
    if flow.attempt == attempt {
        flow.phase = match &outcome {
            Ok(()) => Phase::Done,
            Err(Failure::NotOurs) => Phase::Waiting {
                pending,
                answer,
                background,
                ends_at,
            },
            Err(e) => Phase::Failed(e.clone()),
        };
    }
    outcome
}

/// Wait on this computer for the browser, for when it runs here.
async fn listen(attempt: u64, listener: Listener, pending: Pending) {
    let outcome = match tokio::time::timeout(WAIT, listener.callback(&pending)).await {
        Ok(Ok(callback)) => {
            // The phase carries the result.
            let _ = complete(attempt, callback).await;
            return;
        }
        Ok(Err(e)) => e,
        Err(_) => Failure::Expired,
    };
    let mut flow = flow();
    if flow.attempt == attempt && matches!(flow.phase, Phase::Waiting { .. }) {
        flow.phase = Phase::Failed(outcome);
    }
}

pub(crate) async fn status_handler() -> Result<impl IntoResponse, ApiError> {
    Ok(Json(answer_now().await?))
}

#[derive(Deserialize)]
pub(crate) struct StartBody {
    /// Answer the owner's messages with the plan.
    #[serde(default = "yes")]
    answer: bool,
    /// Also use it for work HQ does on its own.
    #[serde(default = "yes")]
    background: bool,
    /// The port the asking app itself listens on, on the device that shows the browser. Without
    /// one, HQ listens here.
    #[serde(default)]
    port: Option<u16>,
}

fn yes() -> bool {
    true
}

pub(crate) async fn start_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<StartBody>,
) -> Result<impl IntoResponse, ApiError> {
    require_token(&state)?;
    let listener = match body.port {
        Some(0) => return Err(ApiError::BadRequest("port cannot be 0".into())),
        Some(_) => None,
        None => Some(Listener::open().await),
    };
    let port = match (&listener, body.port) {
        (Some(Ok(l)), _) => l.port,
        (_, Some(port)) => port,
        // Nothing to listen on: the owner can still paste the address.
        _ => 1455,
    };
    let (plan, _) = places();
    let begun = tokio::task::spawn_blocking(move || plan.begin(port))
        .await
        .map_err(ApiError::internal)?;
    let mut flow = flow();
    if let Some(old) = flow.listener.take() {
        old.abort();
    }
    flow.attempt += 1;
    match begun {
        Ok(pending) => {
            if let Some(Ok(listener)) = listener {
                let task = listen(flow.attempt, listener, pending.clone());
                flow.listener = Some(tokio::spawn(task));
            }
            flow.phase = Phase::Waiting {
                pending: Box::new(pending),
                answer: body.answer,
                background: body.background,
                ends_at: Instant::now() + WAIT,
            };
        }
        Err(e) => flow.phase = Phase::Failed(e),
    }
    Ok(Json(view(&flow)))
}

#[derive(Deserialize)]
pub(crate) struct CallbackBody {
    /// The address the browser landed on, or its query.
    url: String,
}

pub(crate) async fn callback_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<CallbackBody>,
) -> Result<impl IntoResponse, ApiError> {
    require_token(&state)?;
    let attempt = flow().attempt;
    let not_ours = match chatgpt::parse_callback(&body.url) {
        Ok(callback) => match complete(attempt, callback).await {
            Err(Failure::NotOurs) => Some(Failure::NotOurs),
            _ => None,
        },
        Err(e) => Some(e),
    };
    let mut out = answer_now().await?;
    // The attempt is still waiting; say why this paste did not count.
    if let Some(e) = not_ours {
        out["rejected"] = json!({"message": e.to_string(), "next": e.next()});
    }
    Ok(Json(out))
}

pub(crate) async fn cancel_handler(
    State(state): State<Arc<WsState>>,
) -> Result<impl IntoResponse, ApiError> {
    require_token(&state)?;
    {
        let mut flow = flow();
        if let Some(task) = flow.listener.take() {
            task.abort();
        }
        flow.attempt += 1;
        flow.phase = Phase::Idle;
    }
    Ok(Json(answer_now().await?))
}

pub(crate) async fn signout_handler(
    State(state): State<Arc<WsState>>,
) -> Result<impl IntoResponse, ApiError> {
    require_token(&state)?;
    let (plan, config_path) = places();
    let withdrawn = model::sign_out(&config_path, &plan)
        .await
        .map_err(|e| ApiError::internal(format!("could not sign out: {e:#}")))?;
    flow().phase = Phase::Idle;
    let mut out = answer_now().await?;
    out["withdrawn"] = json!(withdrawn);
    Ok(Json(out))
}

#[derive(Deserialize, Default)]
pub(crate) struct SettingsBody {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    answer: Option<bool>,
    #[serde(default)]
    background: Option<bool>,
}

pub(crate) async fn settings_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<SettingsBody>,
) -> Result<impl IntoResponse, ApiError> {
    require_token(&state)?;
    let (plan, config_path) = places();
    model::update(
        &config_path,
        &plan,
        body.model.as_deref(),
        body.answer,
        body.background,
    )
    .await
    .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(Json(answer_now().await?))
}

/// The models the signed-in account offers.
pub(crate) async fn models_handler(
    State(state): State<Arc<WsState>>,
) -> Result<impl IntoResponse, ApiError> {
    require_token(&state)?;
    let (plan, _) = places();
    let models = chatgpt::list_models(&plan)
        .await
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let models: Vec<Value> = models
        .into_iter()
        .map(|m| json!({"id": m.id, "name": m.name}))
        .collect();
    Ok(Json(json!({ "models": models })))
}

#[cfg(test)]
mod tests;
