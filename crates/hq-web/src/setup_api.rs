//! First-run setup: lets a fresh install (typically a server nobody has a shell on yet)
//! take its first model key from the web UI.
//!
//! These routes write a credential to disk, so they refuse to run unless the instance has
//! a web token. There is deliberately no loopback exception: behind `tailscale serve` or a
//! reverse proxy every request arrives from 127.0.0.1. They also refuse once a key exists,
//! so setup cannot be used to swap keys later; that is `provider_keys` (Settings) or `hq env`.
//!
//! The key lands in the config field the chat router reads for that provider, so whichever of
//! OpenRouter, Anthropic or Google is chosen is the one that answers the next turn.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::response::IntoResponse;
use hq_core::config::HqConfig;
use hq_core::setup_provider::SetupProvider;
pub(crate) use hq_core::setup_provider::first_key_patch;
pub(crate) use hq_llm::key_check::{scrub_key, try_key};
use serde::Deserialize;
use serde_json::json;

use crate::WsState;
use crate::error::ApiError;

/// Serializes the "no key yet" check with the config write, so two setups cannot both pass it.
/// Settings' key replacement takes it too.
pub(crate) static SAVE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Tests that set `HQ_CONFIG_PATH` hold this for their whole run. `cargo test` runs a binary's
/// tests as threads of one process, so two of them setting the variable would overwrite each other.
#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Deserialize)]
pub(crate) struct KeyBody {
    /// Absent from older clients, which only ever offered OpenRouter.
    #[serde(default)]
    provider: SetupProvider,
    api_key: String,
}

fn require_token(state: &WsState) -> Result<(), ApiError> {
    if state.web_auth_enabled() {
        return Ok(());
    }
    Err(ApiError::Forbidden(
        "first-run setup needs a web token (web_auth_token); use `hq env` on the server instead"
            .into(),
    ))
}

async fn load_config() -> Result<HqConfig, ApiError> {
    tokio::task::spawn_blocking(HqConfig::load)
        .await
        .map_err(ApiError::internal)?
        .map_err(|e| ApiError::internal(format!("could not read the HQ config: {e}")))
}

pub(crate) fn clean_key(raw: &str) -> Result<String, ApiError> {
    hq_core::setup_provider::clean_key(raw)
        .ok_or_else(|| ApiError::bad_request("that does not look like an API key"))
}

/// Whether the app should send the owner to the key screen. A model reached through a `backends:`
/// chain (Ollama on this machine, a model a paired computer lends, an OpenAI-compatible server)
/// needs no key typed here, so `has_model` counts that chain like a key. Without it a machine whose
/// only model was a chain entry opened on "Set up HQ" although it could already answer.
fn needs_setup(config: &HqConfig, copilot: bool) -> bool {
    !config.has_model() && !copilot
}

pub(crate) async fn status_handler(
    State(state): State<Arc<WsState>>,
) -> Result<impl IntoResponse, ApiError> {
    let config = load_config().await?;
    // A connected Copilot seat is a model too: the setup page must not ask for a key it does not need.
    let copilot = crate::copilot_signin_api::connection(&config).0;
    Ok(Json(json!({
        "needs_setup": needs_setup(&config, copilot),
        "available": state.web_auth_enabled(),
    })))
}

pub(crate) async fn test_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<KeyBody>,
) -> Result<impl IntoResponse, ApiError> {
    require_token(&state)?;
    let key = clean_key(&body.api_key)?;
    Ok(Json(match try_key(body.provider, &key).await {
        Ok(()) => json!({"ok": true}),
        Err(error) => json!({"ok": false, "error": scrub_key(&error, &key)}),
    }))
}

pub(crate) async fn provider_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<KeyBody>,
) -> Result<impl IntoResponse, ApiError> {
    require_token(&state)?;
    let key = clean_key(&body.api_key)?;
    let _saving = SAVE_LOCK.lock().await;
    if load_config().await?.has_llm_key() {
        return Err(ApiError::Conflict(
            "a model key is already configured".into(),
        ));
    }
    let provider = body.provider;
    tokio::task::spawn_blocking(move || {
        HqConfig::save_patch(|c| first_key_patch(c, provider, key))
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(|e| ApiError::internal(format!("could not save the config: {e}")))?;
    Ok(Json(json!({"ok": true})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    const PROVIDER_ENV: [&str; 4] = [
        "OPENROUTER_API_KEY",
        "ANTHROPIC_API_KEY",
        "GOOGLE_AI_API_KEY",
        "GEMINI_API_KEY",
    ];

    fn router(token: Option<&str>, vault: &std::path::Path) -> axum::Router {
        let mut state = WsState::new(vault.to_path_buf(), None);
        state.web_auth_token = token.map(str::to_string);
        crate::create_router(Arc::new(state))
    }

    fn post(path: &str, body: &str) -> Request<Body> {
        Request::post(path)
            .header("content-type", "application/json")
            .header("authorization", "Bearer s3cret")
            .header("x-hq-client", "web")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    async fn status_of(app: &axum::Router, req: Request<Body>) -> StatusCode {
        app.clone().oneshot(req).await.unwrap().status()
    }

    #[test]
    fn junk_keys_are_a_bad_request() {
        assert_eq!(clean_key("  sk-abc \n").unwrap(), "sk-abc");
        assert!(clean_key("two words").is_err());
    }

    /// This test owns the process env (HQ_CONFIG_PATH and the provider key variables) while it holds
    /// `TEST_ENV_LOCK`, so nothing else in the crate can race it.
    #[tokio::test]
    async fn setup_needs_a_token_writes_once_and_never_touches_the_real_config() {
        let _env = TEST_ENV_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.yaml");
        unsafe {
            std::env::set_var("HQ_CONFIG_PATH", &config_path);
            for name in PROVIDER_ENV {
                std::env::remove_var(name);
            }
        }
        let body = r#"{"api_key":"sk-test-123"}"#;

        let no_token = router(None, dir.path());
        assert_eq!(
            status_of(&no_token, post("/api/setup/provider", body)).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status_of(&no_token, post("/api/setup/test", body)).await,
            StatusCode::FORBIDDEN
        );
        assert!(!config_path.exists());

        let app = router(Some("s3cret"), dir.path());
        assert_eq!(
            status_of(&app, post("/api/setup/provider", r#"{"api_key":"a b"}"#)).await,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status_of(&app, post("/api/setup/provider", body)).await,
            StatusCode::OK
        );

        let saved = HqConfig::load_from_path(&config_path).unwrap();
        assert_eq!(saved.openrouter_api_key.as_deref(), Some("sk-test-123"));
        assert_eq!(saved.default_model, SetupProvider::OpenRouter.cheap_model());
        assert!(!saved.local_only);

        assert_eq!(
            status_of(&app, post("/api/setup/provider", body)).await,
            StatusCode::CONFLICT
        );

        let status = app
            .clone()
            .oneshot(
                Request::get("/api/setup/status")
                    .header("authorization", "Bearer s3cret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(status.into_body(), 4096)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v, json!({"needs_setup": false, "available": true}));

        // A model somebody chose on purpose survives setup.
        std::fs::write(&config_path, "default_model: my/custom-model\n").unwrap();
        assert_eq!(
            status_of(&app, post("/api/setup/provider", body)).await,
            StatusCode::OK
        );
        let kept = HqConfig::load_from_path(&config_path).unwrap();
        assert_eq!(kept.default_model, "my/custom-model");

        // Each provider's key lands in the field the router reads for it, with its own cheap model.
        for (provider, field, model) in [
            (
                "anthropic",
                "anthropic_api_key",
                "anthropic/claude-haiku-5.5",
            ),
            ("google", "google_ai_api_key", "google/gemini-2.5-flash"),
        ] {
            std::fs::remove_file(&config_path).unwrap();
            let body = format!(r#"{{"provider":"{provider}","api_key":"sk-test-456"}}"#);
            assert_eq!(
                status_of(&app, post("/api/setup/provider", &body)).await,
                StatusCode::OK
            );
            let saved = HqConfig::load_from_path(&config_path).unwrap();
            let stored = match field {
                "anthropic_api_key" => saved.anthropic_api_key.as_deref(),
                _ => saved.google_ai_api_key.as_deref(),
            };
            assert_eq!(stored, Some("sk-test-456"), "{provider}");
            assert_eq!(saved.default_model, model, "{provider}");
            assert!(saved.openrouter_api_key.is_none(), "{provider}");
        }

        unsafe { std::env::remove_var("HQ_CONFIG_PATH") };
    }

    #[test]
    fn a_configured_backend_chain_is_a_model_so_the_key_screen_is_not_asked_for() {
        let _env = TEST_ENV_LOCK.blocking_lock();
        for name in PROVIDER_ENV {
            // SAFETY: this test holds `TEST_ENV_LOCK`, which every test touching the env holds.
            unsafe { std::env::remove_var(name) };
        }
        let mut config = HqConfig::default();
        assert!(needs_setup(&config, false), "nothing configured");
        assert!(!needs_setup(&config, true), "a Copilot seat is a model");

        let chain: hq_core::config::BackendsConfig = serde_yaml::from_str(
            "primary: local\nbackends:\n  - name: local\n    kind: openai-compatible\n    endpoint: http://127.0.0.1:11434/v1\n    model: gemma\n",
        )
        .unwrap();
        config.backends = chain;
        assert!(!needs_setup(&config, false), "an enabled chain answers");

        config.backends.backends[0].enabled = false;
        assert!(
            needs_setup(&config, false),
            "a chain that is switched off does not"
        );
    }
}
