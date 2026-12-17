use super::*;
use hq_core::briefs::{Group, Row, Section, Slot};
use hq_core::types::{ValueItem, ValueKind};

fn state() -> (tempfile::TempDir, Arc<WsState>) {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(WsState::new(dir.path().to_path_buf(), None));
    (dir, state)
}

fn today(state: &WsState) -> String {
    let (d, _) = hq_tools::briefs::local_clock(&state.db, Utc::now());
    d.format("%Y-%m-%d").to_string()
}

/// A stored morning brief with one startable row for task `T-1`, and its inbox item.
fn seed(state: &WsState) -> (String, String) {
    let item = ValueItem::new("brief", ValueKind::Fyi, "Today", "1 needs you");
    hq_db::value_items::insert(&state.db, &item).unwrap();
    let brief = Brief {
        slot: Slot::Morning,
        day: today(state),
        headline: "1 needs you".to_string(),
        groups: vec![Group {
            section: Section::Tonight,
            rows: vec![Row {
                key: "tonight:T-1".to_string(),
                text: "T-1 Tidy the notes".to_string(),
                open: Some("task:T-1".to_string()),
                start: Some("T-1".to_string()),
            }],
            more: 0,
        }],
        actionable: true,
        suggestions: 1,
        notice: false,
        signature: "sig".to_string(),
    };
    let id = store::insert_built(&state.db, &brief, Some(&item.id), Utc::now().timestamp())
        .unwrap()
        .unwrap();
    (id, item.id)
}

async fn json_of(res: Response) -> Value {
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn no_brief_means_null_not_an_empty_card() {
    let (_d, st) = state();
    let out = json_of(current_handler(State(st)).await).await;
    assert!(out["brief"].is_null());
}

#[tokio::test]
async fn got_it_answers_the_card_and_its_inbox_item_and_undo_brings_the_card_back() {
    let (_d, st) = state();
    let (id, item) = seed(&st);
    let out = json_of(current_handler(State(st.clone())).await).await;
    assert_eq!(out["brief"]["id"], id.as_str());

    let res = ack_handler(State(st.clone()), AxumPath(id.clone())).await;
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    assert!(json_of(current_handler(State(st.clone())).await).await["brief"].is_null());
    let open =
        hq_db::value_items::list_by_state(&st.db, hq_core::types::ValueState::Engaged).unwrap();
    assert!(
        open.iter().any(|i| i.id == item),
        "the inbox item was answered"
    );

    let res = undo_handler(State(st.clone()), AxumPath(id.clone())).await;
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    assert_eq!(
        json_of(current_handler(State(st.clone())).await).await["brief"]["id"],
        id.as_str()
    );
    // Once: a second undo finds nothing to put back.
    let again = undo_handler(State(st), AxumPath(id)).await;
    assert_eq!(again.status(), axum::http::StatusCode::CONFLICT);
}

#[tokio::test]
async fn a_snoozed_card_is_away_until_its_time() {
    let (_d, st) = state();
    let (id, _) = seed(&st);
    let res = snooze_handler(State(st.clone()), AxumPath(id), None).await;
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    assert!(json_of(current_handler(State(st)).await).await["brief"].is_null());
}

#[tokio::test]
async fn answering_the_inbox_item_handles_the_brief() {
    let (_d, st) = state();
    let (id, item) = seed(&st);
    before_answer(&st, &item, "engage").await;
    let stored = store::get(&st.db, &id).unwrap().unwrap();
    assert_eq!(stored.state, store::ACKED);
    // Another kind of answer on some other item changes nothing.
    let (_d2, st2) = state();
    let (id2, item2) = seed(&st2);
    before_answer(&st2, &item2, "snooze").await;
    assert_eq!(
        store::get(&st2.db, &id2).unwrap().unwrap().state,
        store::NEW
    );
}

#[tokio::test]
async fn a_start_for_a_task_not_on_the_brief_is_refused_before_anything_is_read() {
    let (_d, st) = state();
    let (id, _) = seed(&st);
    let body = KickoffBody {
        ids: vec!["T-9".to_string()],
    };
    let res = kickoff_handler(State(st), AxumPath(id), Json(body)).await;
    assert_eq!(res.status(), axum::http::StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_start_for_a_task_that_is_no_longer_ready_says_so_and_leaves_the_card_open() {
    let (_d, st) = state();
    let (id, _) = seed(&st);
    let body = KickoffBody {
        ids: vec!["T-1".to_string()],
    };
    let res = kickoff_handler(State(st.clone()), AxumPath(id.clone()), Json(body)).await;
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    let out = json_of(res).await;
    assert_eq!(out["ok"], false);
    assert!(out["refused"].as_str().unwrap().contains("T-1"));
    assert!(out.get("prompt").is_none());
    assert_eq!(store::get(&st.db, &id).unwrap().unwrap().state, store::NEW);
}

#[tokio::test]
async fn tomorrow_morning_carries_the_task_and_restore_takes_it_back() {
    let (_d, st) = state();
    let (id, _) = seed(&st);
    let choose = |action: &str| SuggestionBody {
        task: "T-1".to_string(),
        action: action.to_string(),
    };
    let res = suggestion_handler(
        State(st.clone()),
        AxumPath(id.clone()),
        Json(choose("defer")),
    )
    .await;
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    let tomorrow = (chrono::NaiveDate::parse_from_str(&today(&st), "%Y-%m-%d").unwrap()
        + Duration::days(1))
    .format("%Y-%m-%d")
    .to_string();
    assert_eq!(
        store::carry_for(&st.db, &tomorrow).unwrap(),
        vec!["T-1".to_string()]
    );
    let res = suggestion_handler(
        State(st.clone()),
        AxumPath(id.clone()),
        Json(choose("restore")),
    )
    .await;
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    assert!(store::carry_for(&st.db, &tomorrow).unwrap().is_empty());
    let res = suggestion_handler(State(st), AxumPath(id), Json(choose("explode"))).await;
    assert_eq!(res.status(), axum::http::StatusCode::BAD_REQUEST);
}

/// No model, helper or connector can act on a brief: the tools, the agent and the MCP gateway
/// never name this module or its store writers.
#[test]
fn no_tool_or_mcp_path_can_handle_a_brief() {
    const NAMES: [&str; 4] = [
        "briefs_api",
        "briefs::act(",
        "briefs::undo(",
        "briefs::carry_add(",
    ];
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for krate in ["hq-tools/src", "hq-mcp/src", "hq-agent/src"] {
        let mut stack = vec![crates.join(krate)];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()) {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for name in NAMES {
                        assert!(!text.contains(name), "{} names {name}", path.display());
                    }
                }
            }
        }
    }
}
