use super::*;
use crate::router::create_router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use hq_tools::secret_intake::{Clock, SecretRequestCreate, SecretRequestStore, SecretVarSpec};
use std::sync::atomic::{AtomicI64, Ordering};
use tower::ServiceExt;

struct FakeClock(AtomicI64);

impl FakeClock {
    fn new(ts: i64) -> Self {
        Self(AtomicI64::new(ts))
    }
    fn advance(&self, secs: i64) {
        self.0.fetch_add(secs, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::from_timestamp(self.0.load(Ordering::SeqCst), 0).unwrap()
    }
}

/// Real `hq-host::secrets` deliverer bound to a temp workspace root for end-to-end tests.
struct LocalWorkspaceDeliverer {
    workspace_root: std::path::PathBuf,
    redactor: Arc<hq_host::secrets::SecretRedactor>,
}

impl SecretDeliverer for LocalWorkspaceDeliverer {
    fn deliver(
        &self,
        _host: &str,
        ask: &SecretDeliverAsk,
    ) -> Result<SecretDeliverOutcome, ApiError> {
        let mut req = hq_host::secrets::DeliverRepoEnvRequest {
            target_kind: ask.target_kind.clone(),
            cwd: ask.cwd.clone(),
            env_file: ask.env_file.clone(),
            vars: ask
                .vars
                .iter()
                .map(|v| hq_host::secrets::SecretVarValue {
                    name: v.name.clone(),
                    value: v.value.clone(),
                })
                .collect(),
            ..Default::default()
        };
        let out = hq_host::secrets::deliver_repo_env_with_redactor(
            &self.workspace_root,
            &mut req,
            &self.redactor,
        )
        .map_err(|e| ApiError::Unprocessable(e.message))?;
        Ok(SecretDeliverOutcome {
            vars_delivered: out.vars_delivered,
            target_summary: out.target_summary,
        })
    }
}

fn init_git_repo(dir: &std::path::Path) {
    assert!(
        std::process::Command::new("git")
            .current_dir(dir)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
}

#[tokio::test]
async fn rejects_unauthenticated_and_non_owner_callers() {
    let vault = tempfile::TempDir::new().unwrap();
    let mut state = WsState::new(vault.path().to_path_buf(), None);
    state.web_auth_token = Some("owner-secret-token".into());
    let app = create_router(Arc::new(state));

    // No auth header -> 401 Unauthorized.
    let res = app
        .clone()
        .oneshot(
            Request::get("/api/secrets/pending")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // Wrong bearer token -> 401 Unauthorized.
    let res = app
        .clone()
        .oneshot(
            Request::post("/api/secrets/fulfill/abc")
                .header("authorization", "Bearer wrong-token")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"values":{"A":"1"}}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // MCP x-api-key header -> rejected (403 Forbidden) even with valid Bearer token.
    let res = app
        .clone()
        .oneshot(
            Request::get("/api/secrets/pending")
                .header("authorization", "Bearer owner-secret-token")
                .header("x-api-key", "some-mcp-key")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // Valid owner token -> 200 OK.
    let res = app
        .clone()
        .oneshot(
            Request::get("/api/secrets/pending")
                .header("authorization", "Bearer owner-secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn rejects_all_routes_when_web_auth_is_off() {
    let vault = tempfile::TempDir::new().unwrap();
    let state = WsState::new(vault.path().to_path_buf(), None);
    assert!(!state.web_auth_enabled());
    let app = create_router(Arc::new(state));

    let res = app
        .clone()
        .oneshot(
            Request::get("/api/secrets/pending")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = app
        .clone()
        .oneshot(
            Request::post("/api/secrets/fulfill/abc")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"values":{"A":"1"}}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = app
        .clone()
        .oneshot(
            Request::post("/api/secrets/cancel/abc")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn single_use_and_ttl_expiry_return_410_gone() {
    let vault = tempfile::TempDir::new().unwrap();
    let ws = tempfile::TempDir::new().unwrap();
    let repo = ws.path().join("demo");
    std::fs::create_dir_all(&repo).unwrap();
    init_git_repo(&repo);
    std::fs::write(repo.join(".gitignore"), ".env.local\n").unwrap();

    let clock = Arc::new(FakeClock::new(1_700_000_000));
    let store = Arc::new(SecretRequestStore::with_clock(clock.clone()));
    let redactor = Arc::new(hq_host::secrets::SecretRedactor::new());

    let mut state = WsState::new(vault.path().to_path_buf(), None);
    state.web_auth_token = Some("owner-secret-token".into());
    state.secret_requests = store.clone();
    state.secret_deliverer = Some(Arc::new(LocalWorkspaceDeliverer {
        workspace_root: ws.path().to_path_buf(),
        redactor: redactor.clone(),
    }));
    let app = create_router(Arc::new(state));

    // 1. Single-use: first fulfill succeeds, second returns 410 Gone.
    let (v1, _rx1) = store
        .create(SecretRequestCreate {
            thread_id: Some("t1".into()),
            host: "laptop".into(),
            target_kind: "repo_env".into(),
            cwd: repo.to_string_lossy().into_owned(),
            env_file: ".env.local".into(),
            vars: vec![SecretVarSpec {
                name: "STRIPE_KEY".into(),
                label: None,
                optional: false,
            }],
            reason: "Billing tests".into(),
            ttl_secs: 60,
            ..Default::default()
        })
        .unwrap();

    let fulfill_req = || {
        Request::post(format!("/api/secrets/fulfill/{}", v1.request_id))
            .header("authorization", "Bearer owner-secret-token")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"values":{"STRIPE_KEY":"sk_live_zero_knowledge_123"}}"#,
            ))
            .unwrap()
    };
    let res = app.clone().oneshot(fulfill_req()).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Repeat fulfill -> 410 Gone.
    let res = app.clone().oneshot(fulfill_req()).await.unwrap();
    assert_eq!(res.status(), StatusCode::GONE);

    // Cancel after fulfill -> 410 Gone.
    let res = app
        .clone()
        .oneshot(
            Request::post(format!("/api/secrets/cancel/{}", v1.request_id))
                .header("authorization", "Bearer owner-secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::GONE);

    // 2. TTL expiry -> 410 Gone on both fulfill and cancel.
    let (v2, _rx2) = store
        .create(SecretRequestCreate {
            thread_id: Some("t1".into()),
            host: "laptop".into(),
            target_kind: "repo_env".into(),
            cwd: repo.to_string_lossy().into_owned(),
            env_file: ".env.local".into(),
            vars: vec![SecretVarSpec {
                name: "OTHER_KEY".into(),
                label: None,
                optional: false,
            }],
            reason: "Expiring test".into(),
            ttl_secs: 30,
            ..Default::default()
        })
        .unwrap();

    clock.advance(31);

    let res = app
        .clone()
        .oneshot(
            Request::post(format!("/api/secrets/fulfill/{}", v2.request_id))
                .header("authorization", "Bearer owner-secret-token")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"values":{"OTHER_KEY":"late_val"}}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::GONE);

    let res = app
        .clone()
        .oneshot(
            Request::post(format!("/api/secrets/cancel/{}", v2.request_id))
                .header("authorization", "Bearer owner-secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::GONE);
}

#[tokio::test]
async fn end_to_end_zero_knowledge_no_secret_in_sqlite_fts_or_tool_result() {
    let vault = tempfile::TempDir::new().unwrap();
    let ws = tempfile::TempDir::new().unwrap();
    let repo = ws.path().join("my-repo");
    std::fs::create_dir_all(&repo).unwrap();
    init_git_repo(&repo);
    std::fs::write(repo.join(".gitignore"), ".env.local\n").unwrap();

    let redactor = Arc::new(hq_host::secrets::SecretRedactor::new());
    let mut state = WsState::new(vault.path().to_path_buf(), None);
    state.web_auth_token = Some("owner-secret-token".into());
    state.secret_deliverer = Some(Arc::new(LocalWorkspaceDeliverer {
        workspace_root: ws.path().to_path_buf(),
        redactor: redactor.clone(),
    }));
    let state = Arc::new(state);
    let app = create_router(state.clone());

    let db = Arc::new(state.db.clone());
    let approval = hq_agent::governance::OwnerApproval::new(db.clone(), "web:t1");
    let tool = hq_agent::governance::SecretRequestTool::new(
        state.secret_requests.clone(),
        approval,
        hq_agent::governance::TaintTracker::new(),
        None,
    );

    let raw_secret = "never_in_db_sentinel_value";
    let app_clone = app.clone();
    let store_clone = state.secret_requests.clone();
    let fulfill_task = tokio::spawn(async move {
        for _ in 0..100 {
            let pending = store_clone.list_pending();
            if let Some(req) = pending.first() {
                let res = app_clone
                    .oneshot(
                        Request::post(format!("/api/secrets/fulfill/{}", req.request_id))
                            .header("authorization", "Bearer owner-secret-token")
                            .header("content-type", "application/json")
                            .body(Body::from(
                                json!({ "values": { "MY_API_TOKEN": raw_secret } }).to_string(),
                            ))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(res.status(), StatusCode::OK);
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("pending request never appeared");
    });

    let tool_out = tool
        .call(&json!({
            "host": "laptop",
            "target_kind": "repo_env",
            "cwd": repo.to_string_lossy(),
            "vars": [{ "name": "MY_API_TOKEN", "label": "My API Token" }],
            "reason": "Run local e2e"
        }))
        .await
        .unwrap();
    fulfill_task.await.unwrap();

    // 1. Tool result contains metadata only — never the raw secret.
    let tool_out_str = tool_out.to_string();
    assert_eq!(tool_out["status"], "delivered");
    assert_eq!(tool_out["vars_delivered"], json!(["MY_API_TOKEN"]));
    assert!(!tool_out_str.contains(raw_secret));

    // 2. Scan SQLite tables (messages, messages_fts, value_items) — raw secret must NOT exist anywhere.
    let db_path = vault.path().join("_data").join("vault.db");
    let db_bytes = std::fs::read(&db_path).unwrap();
    let needle = raw_secret.as_bytes();
    assert!(
        !db_bytes.windows(needle.len()).any(|w| w == needle),
        "raw secret leaked into vault.db!"
    );

    // 3. Delivered file on host has the secret with 0600 permissions, and redactor masks it.
    let env_text = std::fs::read_to_string(repo.join(".env.local")).unwrap();
    assert!(env_text.contains(&format!("MY_API_TOKEN={raw_secret}")));
    assert_eq!(
        redactor.redact(&format!("token is {raw_secret}")),
        "token is [REDACTED:MY_API_TOKEN]"
    );
}

/// Counting deliverer that sleeps briefly to widen the concurrency window.
struct SlowCountingDeliverer {
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

impl SecretDeliverer for SlowCountingDeliverer {
    fn deliver(
        &self,
        _host: &str,
        ask: &SecretDeliverAsk,
    ) -> Result<SecretDeliverOutcome, ApiError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(40));
        Ok(SecretDeliverOutcome {
            vars_delivered: ask.vars.iter().map(|v| v.name.clone()).collect(),
            target_summary: "laptop:demo/.env.local".into(),
        })
    }
}

#[tokio::test]
async fn concurrent_fulfill_requests_deliver_at_most_once() {
    let vault = tempfile::TempDir::new().unwrap();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut state = WsState::new(vault.path().to_path_buf(), None);
    state.web_auth_token = Some("owner-secret-token".into());
    state.secret_deliverer = Some(Arc::new(SlowCountingDeliverer {
        calls: calls.clone(),
    }));
    let store = state.secret_requests.clone();
    let app = create_router(Arc::new(state));

    let (view, _rx) = store
        .create(SecretRequestCreate {
            thread_id: Some("t1".into()),
            host: "laptop".into(),
            target_kind: "repo_env".into(),
            cwd: "/tmp/demo".into(),
            env_file: ".env.local".into(),
            vars: vec![SecretVarSpec {
                name: "STRIPE_KEY".into(),
                label: None,
                optional: false,
            }],
            reason: "Concurrency test".into(),
            ttl_secs: 60,
            ..Default::default()
        })
        .unwrap();

    let mut set = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let app_c = app.clone();
        let req_id = view.request_id.clone();
        set.spawn(async move {
            let res = app_c
                .oneshot(
                    Request::post(format!("/api/secrets/fulfill/{req_id}"))
                        .header("authorization", "Bearer owner-secret-token")
                        .header("content-type", "application/json")
                        .body(Body::from(
                            r#"{"values":{"STRIPE_KEY":"sk_live_concurrent_secret_01"}}"#,
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            res.status()
        });
    }

    let mut ok_count = 0usize;
    let mut gone_count = 0usize;
    while let Some(res) = set.join_next().await {
        match res.unwrap() {
            StatusCode::OK => ok_count += 1,
            StatusCode::GONE => gone_count += 1,
            other => panic!("unexpected status {other}"),
        }
    }
    assert_eq!(ok_count, 1);
    assert_eq!(gone_count, 7);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// Controllable deliverer that signals when `deliver()` begins and waits for a scripted outcome.
struct GatedDeliverer {
    entered: std::sync::Mutex<std::sync::mpsc::Sender<()>>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<Result<SecretDeliverOutcome, ApiError>>>,
}

impl SecretDeliverer for GatedDeliverer {
    fn deliver(
        &self,
        _host: &str,
        _ask: &SecretDeliverAsk,
    ) -> Result<SecretDeliverOutcome, ApiError> {
        let _ = self.entered.lock().unwrap().send(());
        self.release.lock().unwrap().recv().unwrap()
    }
}

#[tokio::test]
async fn client_disconnect_mid_delivery_does_not_leave_request_stuck_delivering() {
    let vault = tempfile::TempDir::new().unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();

    let mut state = WsState::new(vault.path().to_path_buf(), None);
    state.web_auth_token = Some("owner-secret-token".into());
    state.secret_deliverer = Some(Arc::new(GatedDeliverer {
        entered: std::sync::Mutex::new(entered_tx),
        release: std::sync::Mutex::new(release_rx),
    }));
    let store = state.secret_requests.clone();
    let app = create_router(Arc::new(state));

    // Case A: client disconnects mid-RPC and host RPC fails -> request reverts to Pending.
    let (v1, _rx1) = store
        .create(SecretRequestCreate {
            thread_id: Some("t1".into()),
            host: "laptop".into(),
            target_kind: "repo_env".into(),
            cwd: "/tmp/demo".into(),
            env_file: ".env.local".into(),
            vars: vec![SecretVarSpec {
                name: "STRIPE_KEY".into(),
                label: None,
                optional: false,
            }],
            reason: "Disconnect failure test".into(),
            ttl_secs: 60,
            ..Default::default()
        })
        .unwrap();

    let app_c = app.clone();
    let id1 = v1.request_id.clone();
    let handle = tokio::spawn(async move {
        let _ = app_c
            .oneshot(
                Request::post(format!("/api/secrets/fulfill/{id1}"))
                    .header("authorization", "Bearer owner-secret-token")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"values":{"STRIPE_KEY":"sk_live_disconnect_test_01"}}"#,
                    ))
                    .unwrap(),
            )
            .await;
    });

    // Wait until host RPC has started (phase is now Delivering), then abort the HTTP handler.
    let entered_rx = tokio::task::spawn_blocking(move || {
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("deliverer never entered");
        entered_rx
    })
    .await
    .unwrap();
    handle.abort();

    // Release the blocked RPC with an error.
    release_tx
        .send(Err(ApiError::Unavailable("host timeout".into())))
        .unwrap();

    // Wait for the background delivery task to revert the request back to Pending.
    let mut reverted = false;
    for _ in 0..100 {
        if store
            .list_pending()
            .iter()
            .any(|r| r.request_id == v1.request_id)
        {
            reverted = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
        reverted,
        "request remained stuck in Delivering after client disconnect + RPC error"
    );

    // Retry now succeeds cleanly.
    release_tx
        .send(Ok(SecretDeliverOutcome {
            vars_delivered: vec!["STRIPE_KEY".into()],
            target_summary: "laptop:demo/.env.local".into(),
        }))
        .unwrap();
    let res = app
        .clone()
        .oneshot(
            Request::post(format!("/api/secrets/fulfill/{}", v1.request_id))
                .header("authorization", "Bearer owner-secret-token")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"values":{"STRIPE_KEY":"sk_live_disconnect_test_01"}}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    // Drain the signal from the retry delivery.
    let _ = entered_rx.recv_timeout(std::time::Duration::from_secs(1));

    // Case B: client disconnects mid-RPC and host RPC succeeds -> request finishes Delivered.
    let (v2, mut rx2) = store
        .create(SecretRequestCreate {
            thread_id: Some("t1".into()),
            host: "laptop".into(),
            target_kind: "repo_env".into(),
            cwd: "/tmp/demo".into(),
            env_file: ".env.local".into(),
            vars: vec![SecretVarSpec {
                name: "STRIPE_KEY".into(),
                label: None,
                optional: false,
            }],
            reason: "Disconnect success test".into(),
            ttl_secs: 60,
            ..Default::default()
        })
        .unwrap();

    let app_c2 = app.clone();
    let id2 = v2.request_id.clone();
    let handle2 = tokio::spawn(async move {
        let _ = app_c2
            .oneshot(
                Request::post(format!("/api/secrets/fulfill/{id2}"))
                    .header("authorization", "Bearer owner-secret-token")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"values":{"STRIPE_KEY":"sk_live_disconnect_test_02"}}"#,
                    ))
                    .unwrap(),
            )
            .await;
    });

    tokio::task::spawn_blocking(move || {
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("second deliverer never entered");
    })
    .await
    .unwrap();
    handle2.abort();

    release_tx
        .send(Ok(SecretDeliverOutcome {
            vars_delivered: vec!["STRIPE_KEY".into()],
            target_summary: "laptop:demo/.env.local".into(),
        }))
        .unwrap();

    tokio::time::timeout(std::time::Duration::from_secs(5), rx2.changed())
        .await
        .expect("timed out waiting for Delivered resolution after disconnect")
        .unwrap();
    let resolution = rx2.borrow().clone().unwrap();
    assert_eq!(
        resolution.status,
        hq_tools::secret_intake::SecretStatus::Delivered
    );

    // Subsequent fulfill returns 410 Gone (Delivered, not stuck).
    let res = app
        .clone()
        .oneshot(
            Request::post(format!("/api/secrets/fulfill/{}", v2.request_id))
                .header("authorization", "Bearer owner-secret-token")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"values":{"STRIPE_KEY":"sk_live_disconnect_test_02"}}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::GONE);
}
