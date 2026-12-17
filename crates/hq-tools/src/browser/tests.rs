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
fn the_schema_lists_every_action_and_no_script_or_cookie_door() {
    let tool = BrowserTool::new();
    let schema = tool.parameters();
    let actions: Vec<&str> = schema["properties"]["action"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(actions, ACTIONS);
    for forbidden in ["eval", "script", "cookies", "click", "fill"] {
        assert!(!actions.contains(&forbidden));
        assert!(schema["properties"].get(forbidden).is_none());
    }
    assert_eq!(schema["properties"]["scope"]["enum"], json!(SCOPES));
    assert!(tool.requires_live_user_turn());
}

#[test]
fn only_grant_uploads_and_sensitive_steps_wait_for_a_card() {
    assert!(needs_owner_card(&json!({"action":"grant"})));
    let up = json!({"action":"act","step":{"kind":"upload","ref":"e1","files":["/a"]}});
    assert!(needs_owner_card(&up));
    let pay = json!({"action":"act_batch","steps":[{"kind":"click","ref":"e1","sensitive":true}]});
    assert!(needs_owner_card(&pay));
    for free in [
        json!({"action":"act","step":{"kind":"click","ref":"e1"}}),
        json!({"action":"look"}),
        json!({"action":"screenshot"}),
        json!({"action":"revoke"}),
    ] {
        assert!(!needs_owner_card(&free), "{free}");
    }
}

#[test]
fn cookies_and_value_reads_are_refused_and_acting_results_taint() {
    for bad in [
        json!({"action":"act","step":{"kind":"fill","ref":"e1","text":"document.cookie"}}),
        json!({"action":"act","step":{"kind":"get_value","ref":"e1"}}),
        json!({"action":"act_batch","steps":[{"kind":"eval"}]}),
    ] {
        assert!(refusal(&bad).unwrap().contains("never reads"), "{bad}");
    }
    assert!(refusal(&json!({"action":"act"})).is_some());
    assert!(refusal(&json!({"action":"act_batch"})).is_some());
    for a in [
        "act",
        "act_batch",
        "screenshot",
        "console_errors",
        "network_errors",
    ] {
        assert!(output_taints(&json!({"action": a})), "{a}");
    }
    for a in ["grant", "revoke"] {
        assert!(!output_taints(&json!({"action": a})), "{a}");
    }
}

#[test]
fn a_screenshot_reply_is_bounded() {
    let ok = screenshot_reply(
        &json!({"tab_id":1,"mime":"image/jpeg","width":9,"height":9,"data_b64":"QUJD"}),
    );
    assert_eq!(ok["image_b64"], "QUJD");
    let big = "A".repeat(MAX_IMAGE_B64 + 1);
    assert!(
        screenshot_reply(&json!({"data_b64": big}))
            .get("image_b64")
            .is_none()
    );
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

#[tokio::test]
async fn a_card_step_without_the_governance_marker_never_reaches_a_computer() {
    let tool = BrowserTool::new();
    let grant = json!({"action": "grant"});
    let err = tool.execute(grant.clone()).await.unwrap_err().to_string();
    assert!(err.contains("approval"), "{err}");
    let mut forged = grant.clone();
    forged[MARKER_ARG] = json!(hq_core::approval_key::args_digest(
        &json!({"action": "revoke"})
    ));
    assert!(tool.execute(forged).await.is_err());
    assert!(!authorised(&grant));
    let mut marked = grant.clone();
    marked[MARKER_ARG] = json!(hq_core::approval_key::args_digest(&grant));
    assert!(authorised(&marked));
}
