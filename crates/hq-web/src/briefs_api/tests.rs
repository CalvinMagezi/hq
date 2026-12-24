use super::*;
use hq_core::briefs::{Group, Row, Section, Slot};
use hq_core::types::{ValueItem, ValueKind};

fn state() -> (tempfile::TempDir, Arc<WsState>) {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(WsState::new(dir.path().to_path_buf(), None));
    use hq_db::owner_prefs::{BRIEFS_STYLE, STYLE_CARDS, set};
    set(&state.db, BRIEFS_STYLE, STYLE_CARDS).unwrap();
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
                act: None,
            }],
            more: 0,
        }],
        actionable: true,
        suggestions: 1,
        notice: false,
        notice_line: None,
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

#[tokio::test]
async fn there_is_no_card_when_the_summary_is_a_chat_message() {
    use hq_db::owner_prefs::{BRIEFS_STYLE, clear};
    let (_d, st) = state();
    seed(&st);
    let out = json_of(current_handler(State(st.clone())).await).await;
    assert!(out["brief"].is_object());
    clear(&st.db, BRIEFS_STYLE).unwrap();
    let out = json_of(current_handler(State(st)).await).await;
    assert_eq!(out["brief"], Value::Null);
}

#[tokio::test]
async fn a_task_put_off_yesterday_is_on_todays_card_and_one_put_off_today_is_not() {
    let (_d, st) = state();
    seed(&st);
    let offers = |out: Value| out["brief"]["brief"]["suggestions"].as_i64().unwrap_or(0);
    store::carry_add(&st.db, "T-1", "2020-01-01").unwrap();
    let out = json_of(current_handler(State(st.clone())).await).await;
    assert_eq!(offers(out), 1, "it was put off to today");
    store::carry_add(&st.db, "T-1", &today(&st)).unwrap();
    let out = json_of(current_handler(State(st)).await).await;
    assert_eq!(offers(out), 0);
}

/// A stored morning brief whose only row is the cleanup row, and `n` in-progress tasks that sat
/// for `days` days with nobody on them.
fn seed_park(state: &WsState, n: usize, days: i64) -> String {
    state
        .db
        .with_conn(|c| {
            hq_db::tasks::create_initiative(c, "in-p", "personal", None, "Park", "park", "PARK")?;
            for i in 0..n {
                let id = format!("tk-p{i}");
                hq_db::tasks::create_task(
                    c,
                    &id,
                    "in-p",
                    &hq_db::tasks::NewTask {
                        title: "Old work",
                        created_by: "test",
                        ..Default::default()
                    },
                )?;
                c.execute(
                    "UPDATE tasks SET status = 'in_progress', \
                     updated_at = datetime('now', ?1), created_at = datetime('now', ?1) \
                     WHERE id = ?2",
                    rusqlite::params![format!("-{days} days"), id],
                )?;
            }
            Ok(())
        })
        .unwrap();
    let brief = Brief {
        slot: Slot::Evening,
        day: today(state),
        headline: "1 stuck".to_string(),
        groups: vec![Group {
            section: Section::Stuck,
            rows: vec![Row {
                key: "stale:9:3".to_string(),
                text: "9 tasks sat in progress with nobody on them, the oldest 82 days".to_string(),
                open: Some("tasks".to_string()),
                start: None,
                act: Some(briefs::ACT_PARK_STALE.to_string()),
            }],
            more: 0,
        }],
        actionable: false,
        suggestions: 0,
        notice: false,
        notice_line: None,
        signature: "sig2".to_string(),
    };
    store::insert_built(&state.db, &brief, None, Utc::now().timestamp())
        .unwrap()
        .unwrap()
}

fn status_of(state: &WsState, id: &str) -> String {
    state
        .db
        .with_conn(|c| Ok(hq_db::tasks::get_task(c, id)?.unwrap().status))
        .unwrap()
}

#[tokio::test]
async fn park_all_puts_the_quiet_tasks_back_and_the_row_goes_with_them() {
    let (_d, st) = state();
    let id = seed_park(&st, 4, 30);
    let out = json_of(current_handler(State(st.clone())).await).await;
    assert_eq!(
        out["brief"]["brief"]["groups"][0]["rows"][0]["act"],
        "park_stale"
    );

    let body = RowActBody {
        act: "park_stale".to_string(),
    };
    let res = row_act_handler(State(st.clone()), AxumPath(id.clone()), Json(body)).await;
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    let out = json_of(res).await;
    assert_eq!(
        (out["ok"].clone(), out["parked"].clone()),
        (true.into(), 4.into())
    );
    for i in 0..4 {
        assert_eq!(status_of(&st, &format!("tk-p{i}")), "to_do");
    }
    // The card had nothing else, so it is no card; a second tap moves nothing.
    assert!(json_of(current_handler(State(st.clone())).await).await["brief"].is_null());
    let body = RowActBody {
        act: "park_stale".to_string(),
    };
    let again = json_of(row_act_handler(State(st), AxumPath(id), Json(body)).await).await;
    assert_eq!(again["parked"], 0);
}

#[tokio::test]
async fn a_row_action_that_is_not_on_the_card_is_refused_and_moves_nothing() {
    let (_d, st) = state();
    let id = seed_park(&st, 4, 30);
    for act in ["explode", ""] {
        let body = RowActBody {
            act: act.to_string(),
        };
        let res = row_act_handler(State(st.clone()), AxumPath(id.clone()), Json(body)).await;
        assert_eq!(res.status(), axum::http::StatusCode::BAD_REQUEST, "{act:?}");
    }
    // A brief with no cleanup row cannot be used to run one.
    let (other, _) = seed(&st);
    let body = RowActBody {
        act: "park_stale".to_string(),
    };
    let res = row_act_handler(State(st.clone()), AxumPath(other), Json(body)).await;
    assert_eq!(res.status(), axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(status_of(&st, "tk-p0"), "in_progress");
}

/// No model, helper or connector can act on a brief: the tools, the agent and the MCP gateway
/// never name this module or its store writers.
#[test]
fn no_tool_or_mcp_path_can_handle_a_brief() {
    const NAMES: [&str; 5] = [
        "briefs_api",
        "briefs::act(",
        "briefs::undo(",
        "briefs::carry_add(",
        "briefs::park_stale(",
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
