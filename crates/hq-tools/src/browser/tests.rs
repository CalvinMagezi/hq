use super::*;

#[test]
fn only_page_reads_taint() {
    for a in ["tabs", "look", "changes", ""] {
        assert!(output_taints(&json!({ "action": a })), "{a}");
    }
    for a in ["profiles", "focus", "open", "close"] {
        assert!(!output_taints(&json!({ "action": a })), "{a}");
    }
}

#[test]
fn the_schema_lists_the_seven_actions_and_nothing_that_acts() {
    let tool = BrowserTool::new();
    let schema = tool.parameters();
    let actions: Vec<&str> = schema["properties"]["action"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(
        actions,
        [
            "profiles", "tabs", "focus", "open", "close", "look", "changes"
        ]
    );
    for forbidden in ["click", "fill", "type", "act"] {
        assert!(!actions.contains(&forbidden));
        assert!(schema["properties"].get(forbidden).is_none());
    }
    assert_eq!(schema["properties"]["scope"]["enum"], json!(SCOPES));
    assert!(tool.requires_live_user_turn());
}

#[test]
fn bad_calls_are_refused_before_the_computer_is_asked() {
    assert!(refusal(&json!({"action":"open","url":"https://example.com"})).is_none());
    assert!(refusal(&json!({"action":"look","scope":"dialog","query":"Save"})).is_none());
    for bad in [
        json!({"action":"open","url":"javascript:alert(1)"}),
        json!({"action":"open","url":"file:///etc/passwd"}),
        json!({"action":"open","url":"chrome://settings"}),
        json!({"action":"open"}),
        json!({"action":"focus"}),
        json!({"action":"close","tab_id":"7"}),
        json!({"action":"look","scope":"everything"}),
        json!({"action":"look","tab_id":"x"}),
        json!({"action":"click"}),
        json!({"action":"tabs","profile":"../x"}),
    ] {
        assert!(refusal(&bad).is_some(), "{bad}");
    }
}

#[test]
fn a_helper_a_team_or_a_connector_cannot_use_the_browser() {
    for key in [
        crate::harness_session::FROM_SESSION_ARG,
        crate::harness_session::CALLER_SESSION_ARG,
        crate::harness_session::CONNECTOR_ARG,
        "team",
    ] {
        let mut call = json!({"action":"look"});
        call[key] = json!("someone");
        assert!(
            refusal(&call).unwrap().contains("owner's own chat"),
            "{key}"
        );
    }
}

#[test]
fn page_text_is_capped_whatever_the_model_asks_for() {
    let p = params_for("look", &json!({"max_chars": 9_000_000}));
    assert_eq!(p["max_chars"], HARD_CHAR_CAP as u64);
    let big = "x".repeat(HARD_CHAR_CAP + 10);
    let reply = page_reply(&json!({"tab_id": 1, "text": big}));
    assert_eq!(reply["text"].as_str().unwrap().len(), HARD_CHAR_CAP);
    assert_eq!(reply["truncated"], true);
    assert!(reply["note"].as_str().unwrap().contains("untrusted"));
}

#[test]
fn the_tab_list_is_bounded_and_clipped() {
    let tabs: Vec<Value> = (0..100)
        .map(|i| json!({"id": i, "active": false, "title": "t".repeat(500), "url": "https://a.example"}))
        .collect();
    let reply = tabs_reply(&json!({"tabs": tabs, "tab_count": 100}));
    assert_eq!(reply["tabs"].as_array().unwrap().len(), MAX_TABS_LISTED);
    assert_eq!(reply["left_out"], 40);
    assert_eq!(
        reply["tabs"][0]["title"].as_str().unwrap().len(),
        MAX_TAB_FIELD
    );
}
