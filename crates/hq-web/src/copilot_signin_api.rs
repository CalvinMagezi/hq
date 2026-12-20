//! Connecting a Copilot seat from the web app: the same one-tap sign-in as the phone and
//! `hq copilot signin`. The page asks for it (`POST`), shows the code and the GitHub page from
//! the answer to `GET`, and the server waits for GitHub in the background, so closing the tab does
//! not lose the sign-in. The token is stored in a file only the owner can read, next to
//! `config.yaml`, and never returned by any route.
//!
//! These routes sit behind the owner's web token, like the model picker. They refuse to run on a
//! server with no web token, because behind a proxy every request looks local.

use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::State;
use axum::response::IntoResponse;
use hq_core::config::{HqConfig, copilot_active};
use hq_llm::copilot_signin::{self, Endpoints, Event, Failure, POLL_FLOOR, store};
use hq_tools::model_control::{prepare_copilot_link, store_and_commit_copilot_link};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::task::JoinHandle;

use crate::WsState;
use crate::error::ApiError;

/// Where the sign-in stands, as the page reads it.
#[derive(Clone)]
enum Phase {
    Idle,
    Code {
        user_code: String,
        verification_uri: String,
        ends_at: Instant,
    },
    Checking,
    Done {
        line: String,
        model: String,
    },
    Failed(Failure),
}

struct Flow {
    phase: Phase,
    task: Option<JoinHandle<()>>,
}

static FLOW: LazyLock<Mutex<Flow>> = LazyLock::new(|| {
    Mutex::new(Flow {
        phase: Phase::Idle,
        task: None,
    })
});

/// Tests stand in for GitHub through this; production leaves it empty.
#[cfg(test)]
pub(crate) static TEST_ENDPOINTS: Mutex<Option<(Endpoints, Duration)>> = Mutex::new(None);

fn endpoints(host: Option<&str>) -> Result<(Endpoints, Duration), Failure> {
    #[cfg(test)]
    if let Some(found) = TEST_ENDPOINTS.lock().unwrap().clone() {
        return Ok(found);
    }
    Ok((Endpoints::for_host(host)?, POLL_FLOOR))
}

fn require_token(state: &WsState) -> Result<(), ApiError> {
    if state.web_auth_enabled() {
        return Ok(());
    }
    Err(ApiError::Forbidden(
        "connecting Copilot needs a web token (web_auth_token); run `hq copilot signin` on the server instead"
            .into(),
    ))
}

fn set(phase: Phase) {
    FLOW.lock().unwrap_or_else(|e| e.into_inner()).phase = phase;
}

async fn run(ep: Endpoints, floor: Duration) {
    let outcome = async {
        let linked = copilot_signin::sign_in(&ep, floor, |e| {
            set(match e {
                Event::Code {
                    user_code,
                    verification_uri,
                    expires_in,
                } => Phase::Code {
                    user_code,
                    verification_uri,
                    ends_at: Instant::now() + Duration::from_secs(expires_in),
                },
                Event::Checking => Phase::Checking,
            });
        })
        .await?;
        let preference = tokio::task::spawn_blocking(|| {
            HqConfig::load_cached()
                .map(|c| c.github_copilot.model_preference)
                .unwrap_or_else(|_| hq_core::config::default_copilot_model_preference())
        })
        .await
        .unwrap_or_default();
        let prepared = prepare_copilot_link(&linked, &preference).await?;
        let (token, line) = (linked.token.clone(), linked.seat.line());
        let done = tokio::task::spawn_blocking(move || {
            store_and_commit_copilot_link(&HqConfig::config_file_path(), &token, &prepared)
        })
        .await
        .map_err(|e| Failure::with(copilot_signin::Reason::NotSaved, e.to_string()))??;
        Ok::<_, Failure>((line, done.model))
    }
    .await;
    set(match outcome {
        Ok((line, model)) => Phase::Done { line, model },
        Err(f) => Phase::Failed(f),
    });
}

fn view(phase: &Phase) -> Value {
    match phase {
        Phase::Idle => json!({"phase": "idle"}),
        Phase::Code {
            user_code,
            verification_uri,
            ends_at,
        } => json!({
            "phase": "code", "user_code": user_code, "verification_uri": verification_uri,
            "expires_in": ends_at.saturating_duration_since(Instant::now()).as_secs(),
        }),
        Phase::Checking => json!({"phase": "checking"}),
        Phase::Done { line, model } => json!({"phase": "done", "line": line, "model": model}),
        Phase::Failed(f) => json!({
            "phase": "failed", "reason": f.word(), "message": f.message(), "next": f.next(),
        }),
    }
}

/// Whether HQ has a Copilot backend and a sign-in to use it with, and which sign-in.
pub(crate) fn connection(config: &HqConfig) -> (bool, &'static str) {
    let source = if hq_llm::copilot::env_token_source().is_some() {
        "environment"
    } else if store::read_stored().is_some() {
        "signin"
    } else {
        "none"
    };
    (copilot_active(config) && source != "none", source)
}

pub(crate) async fn status_handler() -> Result<impl IntoResponse, ApiError> {
    // The phase first, then the config: the flow commits the config before it says "done", so a
    // "done" read here is always matched by a config that has the seat. Read the other way round,
    // a config read just before the commit pairs with "done" and says "not connected".
    let mut out = view(&FLOW.lock().unwrap_or_else(|e| e.into_inner()).phase);
    let config = tokio::task::spawn_blocking(HqConfig::load)
        .await
        .map_err(ApiError::internal)?
        .map_err(|e| ApiError::internal(format!("could not read the HQ config: {e}")))?;
    let (connected, source) = connection(&config);
    out["connected"] = json!(connected);
    out["source"] = json!(source);
    out["host"] = json!(config.github_copilot.host);
    Ok(Json(out))
}

#[derive(Deserialize, Default)]
pub(crate) struct StartBody {
    /// `name.ghe.com`, for an organization on GitHub Enterprise Cloud with data residency.
    #[serde(default)]
    host: Option<String>,
}

/// Start the sign-in unless one is already running. Not async, so the lock is never held across
/// an await.
fn begin(host: Option<&str>) {
    let mut flow = FLOW.lock().unwrap_or_else(|e| e.into_inner());
    if flow.task.as_ref().is_some_and(|t| !t.is_finished()) {
        return;
    }
    match endpoints(host) {
        Ok((ep, floor)) => {
            flow.phase = Phase::Checking;
            flow.task = Some(tokio::spawn(run(ep, floor)));
        }
        Err(f) => flow.phase = Phase::Failed(f),
    }
}

pub(crate) async fn start_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<StartBody>,
) -> Result<impl IntoResponse, ApiError> {
    require_token(&state)?;
    let host = body.host;
    let config = HqConfig::load_cached().ok();
    if let Some(c) = &config
        && c.profile.is_lite()
        && !c.lite.allow_unofficial_copilot
    {
        return Err(ApiError::Forbidden(
            "this HQ runs the lite profile, which uses only GitHub's documented route; use `gh auth login` and `hq copilot link`".into(),
        ));
    }
    begin(host.as_deref());
    // The code is asked for in the task: give it a moment so the first answer already has it.
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if !matches!(
            FLOW.lock().unwrap_or_else(|e| e.into_inner()).phase,
            Phase::Checking
        ) {
            break;
        }
    }
    Ok(Json(view(
        &FLOW.lock().unwrap_or_else(|e| e.into_inner()).phase,
    )))
}

pub(crate) async fn cancel_handler(
    State(state): State<Arc<WsState>>,
) -> Result<impl IntoResponse, ApiError> {
    require_token(&state)?;
    let mut flow = FLOW.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(task) = flow.task.take() {
        task.abort();
    }
    flow.phase = Phase::Idle;
    Ok(Json(json!({"phase": "idle"})))
}

/// Forget the stored sign-in. A token HQ was given through the environment or `gh` is not its to
/// remove, and the answer says so.
pub(crate) async fn signout_handler(
    State(state): State<Arc<WsState>>,
) -> Result<impl IntoResponse, ApiError> {
    require_token(&state)?;
    let removed = tokio::task::spawn_blocking(store::clear_stored)
        .await
        .map_err(ApiError::internal)?
        .map_err(|e| ApiError::internal(format!("could not remove the sign-in: {e}")))?;
    set(Phase::Idle);
    Ok(Json(json!({
        "ok": true, "removed": removed,
        "still_set_by_environment": hq_llm::copilot::env_token_source().is_some(),
    })))
}

#[cfg(test)]
mod tests;
