use super::*;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use serde_json::{Value, json};
use tower::ServiceExt;

const PATH: &str = "/api/tool-predictor/report";

#[test]
fn uses_only_links_and_session_local_deferral_evidence() -> anyhow::Result<()> {
    use hq_db::{chat, tool_routing as routing, tool_usage, turn_sessions};
    let db = hq_db::Database::open_memory()?;
    let now = chrono::Utc::now().timestamp();
    db.with_conn(|c| {
        let thread = chat::create_thread(c, "Example", "user", "user")?.thread_id;
        let user = chat::add_message(c, &thread, "user", "Example question")?;
        let answer = chat::add_message(c, &thread, "assistant", "Example answer")?;
        chat::add_message(c, &thread, "user", "A turn with no saved link")?;
        let private = chat::create_thread(c, "Private", "user", "user")?.thread_id;
        chat::set_thread_private(c, &private, true)?;
        let secret = chat::add_message(c, &private, "user", "Locked question")?;
        for (session, message) in [("run-a", user), ("run-b", answer), ("run-private", secret)] {
            turn_sessions::record(c, session, &message.message_id)?;
        }
        routing::record(c, "run-a", routing::SEARCH_MISS, "")?;
        routing::record(c, "run-a", routing::ACTIVATION, "example_deferred")?;
        routing::record(c, "run-a", routing::ACTIVATION, "activated_only")?;
        routing::record(c, "run-b", routing::ACTIVATION, "different_session")?;
        for (session, name) in [
            ("run-a", "example_deferred"),
            ("run-a", "example_deferred"),
            ("run-a", "different_session"),
            ("run-b", "example_deferred"),
            ("run-private", "example_deferred"),
            (&thread, "example_deferred"),
        ] {
            tool_usage::record_tool_call(
                c,
                name,
                "test-agent",
                session,
                true,
                Some("Example error"),
            )?;
        }

        let history = turns::read(c, now - 60, now + 60)?;
        assert_eq!(history.turns_without_session_link, 1);
        assert_eq!(history.tool_rows_not_attributable, 3);
        assert_eq!(history.turns.len(), 1);
        assert_eq!(history.turns[0].text, "Example question");
        assert!(history.turns[0].searched);
        assert_eq!(
            history.turns[0].deferred.keys().collect::<Vec<_>>(),
            ["example_deferred"]
        );
        Ok(())
    })
}

/// One eligible web message, run by the session `run`.
fn linked(c: &rusqlite::Connection, run: &str) -> anyhow::Result<()> {
    use hq_db::{chat, turn_sessions};
    let thread = chat::create_thread(c, "Example", "user", "user")?.thread_id;
    let message = chat::add_message(c, &thread, "user", "Example question")?;
    turn_sessions::record(c, run, &message.message_id)
}

fn used(c: &rusqlite::Connection, run: &str, tool: &str, at: i64) -> anyhow::Result<()> {
    hq_db::tool_usage::record_call(
        c,
        &hq_db::tool_usage::ToolCallRecord {
            tool_name: tool,
            agent_name: "test-agent",
            session_id: run,
            origin: "interactive",
            success: true,
            error_class: None,
            duration_ms: 1,
            result_bytes: 1,
            error_msg: None,
            operation: None,
            at,
        },
    )
}

fn labels(turns: &[turns::Turn], of: score::Labels) -> Vec<Vec<&str>> {
    turns
        .iter()
        .map(|t| of(t).keys().map(String::as_str).collect())
        .collect()
}

/// The audit's case: a hint followed with no `tool_search`, beside two loads. Only the loads were
/// ever counted.
#[test]
fn a_ready_call_from_before_routes_is_counted_apart_from_the_activation_series()
-> anyhow::Result<()> {
    use hq_db::tool_routing as routing;
    let db = hq_db::Database::open_memory()?;
    db.with_conn(|c| {
        for run in ["ready", "loaded-ok", "loaded-failed"] {
            linked(c, run)?;
        }
        let now = chrono::Utc::now().timestamp();
        routing::record(c, "ready", routing::HINT_FOLLOWED, "example_ready")?;
        used(c, "ready", "example_ready", now)?;
        routing::record(c, "loaded-ok", routing::ACTIVATION, "example_ok")?;
        used(c, "loaded-ok", "example_ok", now)?;
        routing::record(c, "loaded-failed", routing::ACTIVATION, "example_bad")?;
        hq_db::tool_usage::record_tool_call(
            c,
            "example_bad",
            "test-agent",
            "loaded-failed",
            false,
            Some("Example error"),
        )?;
        // No event says how this one was reached.
        used(c, "loaded-ok", "example_unseen", now)?;

        let history = turns::read(c, now - 60, now + 60)?;
        assert_eq!(
            labels(&history.turns, |t| &t.deferred),
            [vec![], vec!["example_ok"], vec!["example_bad"]],
            "the older series is as it was"
        );
        assert_eq!(
            labels(&history.turns, |t| &t.attributed),
            [vec!["example_ready"], vec!["example_ok"], vec![]],
            "a call that failed is no label"
        );
        let calls = serde_json::to_value(&history.calls)?;
        assert_eq!(calls["ready"]["ok"], 1);
        assert_eq!(calls["searched"]["ok"], 1);
        assert_eq!(calls["searched"]["failed"], 1);
        assert_eq!(calls["calls_from_older_records"], 3);
        assert_eq!(calls["calls_without_route"], 1);
        assert_eq!(calls["searches_avoided"], 1);
        Ok(())
    })
}

#[test]
fn recorded_routes_are_counted_by_how_each_call_ended() -> anyhow::Result<()> {
    use hq_db::tool_routing::{self as routing, Outcome, Route};
    let db = hq_db::Database::open_memory()?;
    db.with_conn(|c| {
        linked(c, "one")?;
        linked(c, "two")?;
        let off = hq_db::chat::create_thread(c, "Private", "user", "user")?.thread_id;
        hq_db::chat::set_thread_private(c, &off, true)?;
        let secret = hq_db::chat::add_message(c, &off, "user", "Locked question")?;
        hq_db::turn_sessions::record(c, "private", &secret.message_id)?;

        routing::record_schema_sent(c, "one", "example_ready", 120)?;
        routing::record_schema_sent(c, "two", "example_ready", 80)?;
        routing::record_schema_sent(c, "private", "example_ready", 999)?;
        for (run, tool, route, outcome) in [
            // The same tool twice in one turn.
            ("one", "example_ready", Route::Ready, Outcome::Failed),
            ("one", "example_ready", Route::Ready, Outcome::Ok),
            ("one", "core_tool", Route::Loaded, Outcome::Ok),
            ("two", "example_found", Route::Searched, Outcome::NotDone),
            ("two", "example_other", Route::Searched, Outcome::Refused),
            ("two", "example_named", Route::Unknown, Outcome::Cancelled),
            // A child run: nothing links it to a message.
            ("child", "example_child", Route::Searched, Outcome::Ok),
            ("private", "example_secret", Route::Ready, Outcome::Ok),
        ] {
            routing::record_call_route(c, run, tool, route, outcome)?;
        }
        // The usage rows of a recorded session are not counted a second time.
        let now = chrono::Utc::now().timestamp();
        used(c, "one", "example_ready", now)?;

        let history = turns::read(c, now - 60, now + 60)?;
        assert_eq!(
            labels(&history.turns, |t| &t.attributed),
            [vec!["example_ready"], vec![]]
        );
        assert_eq!(
            serde_json::to_value(&history.calls)?,
            json!({
                "ready": {"ok": 1, "failed": 1, "refused": 0, "not_done": 0, "cancelled": 0},
                "searched": {"ok": 0, "failed": 0, "refused": 1, "not_done": 1, "cancelled": 0},
                "loaded": {"ok": 1, "failed": 0, "refused": 0, "not_done": 0, "cancelled": 0},
                "unknown": {"ok": 0, "failed": 0, "refused": 0, "not_done": 0, "cancelled": 1},
                "calls_from_older_records": 0, "calls_without_route": 0, "searches_avoided": 1,
                "ready_schemas_sent": 2, "ready_schemas_unused": 1, "ready_schema_bytes": 200,
            })
        );
        Ok(())
    })
}

#[test]
fn scores_only_prior_labels_and_keeps_thresholds_distinct() {
    let turn = |at, label: &str, known_at| turns::Turn {
        text: String::new(),
        at,
        searched: false,
        deferred: [(label.to_string(), known_at)].into(),
        attributed: Default::default(),
    };
    let turns = [
        turn(1, "example_a", 2),
        turn(3, "example_b", 7),
        turn(5, "example_a", 6),
        turn(8, "example_b", 9),
    ];
    let vectors = [
        vec![1.0, 0.0],
        vec![0.75, 0.66],
        vec![1.0, 0.0],
        vec![0.75, 0.66],
    ];
    let scores = serde_json::to_value(score::evaluate(&turns, &vectors, |t| &t.deferred)).unwrap();
    assert_eq!(scores[0]["turns_named_anything"], 3);
    assert_eq!(scores[0]["correct_names"], 2);
    assert_eq!(scores[0]["wrong_names"], 2);
    assert_eq!(scores[0]["missed_names"], 2);
    assert_eq!(scores[2]["turns_named_anything"], 2);
    assert_eq!(scores[2]["correct_names"], 2);
    assert_eq!(scores[2]["wrong_names"], 0);
    assert_eq!(scores[2]["missed_names"], 2);
}

#[test]
fn report_is_counts_only_and_reports_an_unavailable_embedder() {
    let vault = tempfile::tempdir().unwrap();
    let state = WsState::new(vault.path().to_path_buf(), None);
    let history = History {
        turns: vec![turns::Turn {
            at: 10,
            text: "Example private words".into(),
            searched: true,
            deferred: [("example_tool".into(), 11)].into(),
            attributed: Default::default(),
        }],
        calls: Default::default(),
        tool_rows_not_attributable: 2,
        turns_without_session_link: 3,
    };
    let report = serde_json::to_value(make_report(&state, &history, None)).unwrap();
    let none = json!({"ok": 0, "failed": 0, "refused": 0, "not_done": 0, "cancelled": 0});
    assert_eq!(
        report,
        json!({
            "turns_evaluated": 1, "turns_that_called_tool_search": 1,
            "turns_that_used_a_deferred_tool": 1, "tool_rows_not_attributable": 2,
            "turns_without_session_link": 3, "keyword": null,
            "local_embedder_available": false, "neighbours": null,
            "by_route": {
                "ready": none, "searched": none, "loaded": none, "unknown": none,
                "calls_from_older_records": 0, "calls_without_route": 0, "searches_avoided": 0,
                "ready_schemas_sent": 0, "ready_schemas_unused": 0, "ready_schema_bytes": 0,
                "turns_that_used_a_deferred_tool": 0, "keyword": null, "neighbours": null,
            },
        })
    );
}

async fn request(app: &axum::Router, token: Option<&str>) -> Response {
    let mut req = Request::get(PATH).header("host", "127.0.0.1:5678");
    if let Some(token) = token {
        req = req.header("authorization", format!("Bearer {token}"));
    }
    app.clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn report_requires_a_web_or_device_token() {
    let vault = tempfile::tempdir().unwrap();
    let signed_out = crate::create_router(Arc::new(WsState::new(vault.path().to_path_buf(), None)));
    for token in [
        None,
        Some("example-mcp-key"),
        Some("example-connector-token"),
    ] {
        assert_eq!(
            request(&signed_out, token).await.status(),
            StatusCode::UNAUTHORIZED
        );
    }
    let mut state = WsState::new(vault.path().to_path_buf(), None);
    let device = hq_db::web_auth::mint(&state.db, "Example device", 0, None).unwrap();
    let web = "example-web-token";
    state.web_auth_token = Some(web.into());
    let app = crate::create_router(Arc::new(state));
    for token in [web, &device.token] {
        let response = request(&app, Some(token)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["turns_evaluated"], 0);
    }
}

#[test]
fn keyword_baseline_runs_the_existing_ranker_on_the_report_turns() {
    let vault = tempfile::tempdir().unwrap();
    let mut registry = hq_tool_api::registry::ToolRegistry::new();
    registry.register(Box::new(
        hq_tools::task_lifecycle_settings::TaskLifecycleSetTool,
    ));
    let state = WsState::new(vault.path().to_path_buf(), None)
        .with_profile(hq_core::config::Profile::Mobile)
        .with_registry(Arc::new(registry));
    let history = History {
        turns: vec![turns::Turn {
            at: 10,
            text: "Could you turn on task housekeeping?".into(),
            searched: false,
            deferred: [("task_lifecycle_set".into(), 11)].into(),
            attributed: Default::default(),
        }],
        calls: Default::default(),
        tool_rows_not_attributable: 0,
        turns_without_session_link: 0,
    };
    let report = serde_json::to_value(make_report(&state, &history, None)).unwrap();
    assert_eq!(
        report["keyword"],
        json!({
            "turns_named_anything": 1, "correct_names": 1, "wrong_names": 0, "missed_names": 0,
        })
    );
}
