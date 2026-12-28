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

#[test]
fn an_act_is_pinned_to_the_named_or_active_tab_and_its_origin() {
    let tabs = json!({"tabs": [
        {"id": 3, "active": false, "url": "https://b.example/x"},
        {"id": 4, "active": true, "url": "HTTPS://A.example/page?q=1"},
        {"id": 5, "active": false, "url": "chrome://settings"},
    ]});
    assert_eq!(
        resolve_target(&tabs, None).unwrap(),
        (4, "https://a.example".into())
    );
    assert_eq!(
        resolve_target(&tabs, Some(3)).unwrap(),
        (3, "https://b.example".into())
    );
    assert!(resolve_target(&tabs, Some(5)).is_err(), "not a web page");
    assert!(resolve_target(&tabs, Some(99)).is_err(), "no such tab");
}

#[test]
fn the_session_is_the_runtimes_word_and_is_signed_for_the_host() {
    assert_eq!(session_of(&json!({})), None);
    assert_eq!(
        session_of(&json!({SESSION_ARG: "web:t1", "_hq_caller_session": "x"})).as_deref(),
        Some("web:t1")
    );
    let mut params = json!({});
    let challenge = browser_approval::challenge();
    add_session(
        &mut params,
        "web:t1",
        "browser.act",
        &Signing::Install,
        &challenge,
    )
    .unwrap();
    assert_eq!(
        browser_approval::verified_session("browser.act", &params).as_deref(),
        Ok("web:t1")
    );
    assert!(
        browser_approval::verified_session("browser.grant", &params).is_err(),
        "the proof is for the call it was made for"
    );
    params[browser_approval::SESSION_PARAM] = json!("web:t2");
    assert!(browser_approval::verified_session("browser.act", &params).is_err());
}

#[test]
fn nested_runtime_keys_a_model_sent_never_reach_the_host() {
    let args = json!({
        "action": "act_batch",
        "_hq_approval": "top",
        "steps": [
            {"kind": "click", "ref": "e1", "_hq_session": "web:other", "sensitive": false},
            {"kind": "fill", "ref": "e2", "text": "hi", "nested": {"_hq_native_x": 1, "ok": 2}}
        ],
        "step": {"kind": "click", "ref": "e1", "_hq_session_mac": "0.00"},
        "clip": {"x": 0, "y": 0, "width": 5, "height": 5, "_hq_approval": "x"}
    });
    let p = params_for("act_batch", &args);
    let text = p.to_string();
    assert!(!text.contains("_hq_"), "{text}");
    assert_eq!(p["steps"][0]["kind"], "click");
    assert_eq!(p["steps"][1]["nested"]["ok"], 2);
    assert_eq!(p["clip"]["width"], 5);
}

#[test]
fn this_computer_signs_with_the_install_key_and_another_needs_its_gate_key() {
    assert!(hq_core::config::is_own_host("native"));
    assert!(hq_core::config::is_own_host("local"));
    assert!(!hq_core::config::is_own_host("work-mac"));
    assert!(matches!(Signing::for_host("native"), Ok(Signing::Install)));
    // No gate key for this name: nothing is signed, and the refusal says what to set up.
    #[cfg(unix)]
    let why = Signing::for_host("no-such-host-for-test")
        .err()
        .unwrap()
        .to_string();
    assert!(
        why.contains("hq host gate-key no-such-host-for-test"),
        "{why}"
    );
}

#[test]
fn an_approval_the_tool_mints_is_bound_to_method_params_and_session() {
    let mut params = json!({"profile": "p1"});
    let challenge = browser_approval::challenge();
    add_session(
        &mut params,
        "web:t1",
        "browser.grant",
        &Signing::Install,
        &challenge,
    )
    .unwrap();
    let token = Signing::Install
        .approval("browser.grant", &params, "web:t1", &challenge)
        .unwrap();
    params[browser_approval::APPROVAL_PARAM] = json!(token);
    assert!(browser_approval::consume("browser.act", &params).is_err());
    assert!(browser_approval::consume("browser.grant", &params).is_ok());
    assert!(
        browser_approval::consume("browser.grant", &params).is_err(),
        "single use"
    );
}

#[test]
fn a_sign_in_waits_for_a_card_and_a_step_carrying_text_is_refused_before_one() {
    let step = json!({"kind": "fill_secret", "ref": "e1",
        "secret": {"name": "acme", "field": "password"}});
    let call = json!({"action": "act", "step": step});
    assert!(refusal(&call).is_none(), "{:?}", refusal(&call));
    assert!(needs_owner_card(&call));
    let mut typed = call.clone();
    typed["step"]["text"] = json!("hunter22");
    assert!(refusal(&typed).unwrap().contains("never carries text"));
    assert!(!output_taints(&json!({"action": "credential_list"})));
    assert!(!needs_owner_card(&json!({"action": "credential_list"})));
}

#[test]
fn the_profile_is_named_before_the_card_never_chosen_after() {
    let one = json!({"profiles": [{"profile": "p1"}]});
    let two = json!({"profiles": [{"profile": "p1"}, {"profile": "p2"}]});
    assert_eq!(resolve_profile(&one, "").unwrap(), "p1");
    assert_eq!(resolve_profile(&two, "p2").unwrap(), "p2");
    assert!(resolve_profile(&two, "").is_err(), "ambiguous with no name");
    assert!(resolve_profile(&two, "p9").is_err(), "unknown name");
    let named = json!({"profiles": [
        {"profile": "p1", "label": "Mine", "chrome_profile": "Work"},
        {"profile": "p2", "label": "Person 1", "chrome_profile": "Person 1"},
        {"profile": "p3", "label": "Person 1", "chrome_profile": "Person 1"},
    ]});
    for name in ["Mine", "mine", "Work"] {
        assert_eq!(resolve_profile(&named, name).unwrap(), "p1", "{name}");
    }
    let twice = resolve_profile(&named, "person 1").unwrap_err().to_string();
    assert!(twice.contains("p2") && twice.contains("p3"), "{twice}");
    let none = resolve_profile(&named, "").unwrap_err().to_string();
    assert!(none.contains("\"Mine\" (p1)"), "{none}");
    assert!(resolve_profile(&json!({"profiles": []}), "").is_err());
}

#[test]
fn an_approval_covers_only_the_target_the_card_named() {
    let mut args = json!({"action": "act", "step": {"kind": "click", "ref": "e1"}});
    args["profile"] = json!("p1");
    args["tab_id"] = json!(4);
    args[PINNED_ORIGIN_ARG] = json!("https://a.example");
    assert!(still_the_approved_target(
        &args,
        "p1",
        4,
        "https://a.example"
    ));
    assert!(!still_the_approved_target(
        &args,
        "p2",
        4,
        "https://a.example"
    ));
    assert!(!still_the_approved_target(
        &args,
        "p1",
        5,
        "https://a.example"
    ));
    assert!(!still_the_approved_target(
        &args,
        "p1",
        4,
        "https://evil.example"
    ));
    let bare = json!({"action": "act"});
    assert!(!still_the_approved_target(
        &bare,
        "p1",
        4,
        "https://a.example"
    ));
}

#[tokio::test]
async fn pinning_leaves_reads_and_tier_one_acts_alone() {
    for args in [
        json!({"action": "tabs"}),
        json!({"action": "act", "step": {"kind": "click", "ref": "e1"}}),
    ] {
        let mut pinned = args.clone();
        pin_target(&mut pinned).await.unwrap();
        assert_eq!(pinned, args, "no card, nothing to pin");
    }
}

#[test]
fn the_owners_stop_all_is_not_something_the_model_can_name() {
    assert!(!ACTIONS.contains(&"revoke_all"));
    assert!(refusal(&json!({"action": "revoke_all"})).is_some());
}

#[cfg(unix)]
mod gate_signed {
    use super::*;
    use hq_host::browser_approval as host;

    /// The hub signs with its gate key and the host, which lists that key, accepts the call; a
    /// key it does not list, or one it dropped, is refused. Real signatures on both sides.
    #[test]
    fn a_hub_signed_approval_is_accepted_by_a_host_that_lists_its_key_and_by_no_other() {
        let dir = tempfile::tempdir().unwrap();
        let listed = hq_gate::ClientKey::load_or_create(&dir.path().join("listed.key")).unwrap();
        let unlisted = hq_gate::ClientKey::load_or_create(&dir.path().join("other.key")).unwrap();
        let file = dir.path().join("gate_authorized_keys");
        hq_gate::append_authorized(&file, &listed.public_key(), &[], "hub").unwrap();
        host::trust_gate_keys_in(file.clone());

        let call = |key: hq_gate::ClientKey| {
            let signing = Signing::Gate(Box::new(key));
            let mut params = json!({"step": {"kind": "click", "ref": "e1"}});
            let challenge = host::challenge();
            add_session(&mut params, "web:t1", "browser.act", &signing, &challenge).unwrap();
            let token = signing
                .approval("browser.act", &params, "web:t1", &challenge)
                .unwrap();
            params[host::APPROVAL_PARAM] = json!(token);
            params
        };
        let params = call(hq_gate::ClientKey::load(&dir.path().join("listed.key")).unwrap());
        assert!(host::consume("browser.act", &params).is_ok());
        assert_eq!(
            host::consume("browser.act", &params),
            Err(host::Refusal::Stale)
        );

        let params = call(unlisted);
        assert_eq!(
            host::consume("browser.act", &params),
            Err(host::Refusal::Forged)
        );

        let params = call(hq_gate::ClientKey::load(&dir.path().join("listed.key")).unwrap());
        let public = listed.public_key();
        hq_gate::remove_authorized(&file, |k, _| k == public).unwrap();
        assert_eq!(
            host::consume("browser.act", &params),
            Err(host::Refusal::Forged)
        );
    }
}

#[test]
fn hqs_own_pages_are_known_by_the_origins_it_is_served_from() {
    let served = vec!["https://hq.example.ts.net/".to_string()];
    assert!(is_hq_origin("https://hq.example.ts.net", &served));
    assert!(!is_hq_origin("https://example.com", &served));
    assert!(!is_hq_origin("https://hq.example.ts.net", &[]));
}

#[test]
fn the_grant_card_says_how_long_one_yes_lasts() {
    let args = json!({"action": "grant", "minutes": 480});
    assert_eq!(
        grant_title(&args).unwrap(),
        "HQ wants to use your Chrome for 8 hours"
    );
    assert!(grant_note(&args).unwrap().contains("still ask each time"));
    assert_eq!(
        grant_title(&json!({"action": "grant"})).unwrap(),
        "HQ wants to use your Chrome for 30 minutes"
    );
    assert_eq!(
        grant_title(&json!({"action": "grant", "minutes": 90})).unwrap(),
        "HQ wants to use your Chrome for 1 h 30 min"
    );
    assert!(grant_title(&json!({"action": "look"})).is_none());
}

#[test]
fn a_lend_names_a_helper_and_whole_sites_and_its_card_says_them() {
    let good = json!({"action": "lend", "helper": "hs-1", "origins": ["https://example.com/app"], "minutes": 120});
    assert!(refusal(&good).is_none(), "{:?}", refusal(&good));
    assert!(needs_owner_card(&good));
    assert_eq!(
        grant_title(&good).unwrap(),
        "HQ wants to lend your Chrome to a helper for 2 hours"
    );
    let note = grant_note(&good).unwrap();
    assert!(
        note.contains("hs-1") && note.contains("https://example.com for 2 hours"),
        "{note}"
    );
    assert_eq!(
        params_for("lend", &good)["origins"],
        json!(["https://example.com"])
    );
    for bad in [
        json!({"action": "lend", "origins": ["https://example.com"]}),
        json!({"action": "lend", "helper": "hs-1"}),
        json!({"action": "lend", "helper": "hs-1", "origins": []}),
        json!({"action": "lend", "helper": "hs-1", "origins": ["file:///etc/passwd"]}),
        json!({"action": "lend", "helper": "hs-1", "origins": ["https://example.com", "nonsense"]}),
    ] {
        assert!(refusal(&bad).is_some(), "{bad}");
    }
}

#[test]
fn a_step_nobody_answered_for_is_never_called_unchanged() {
    let host: Host = std::sync::Arc::new(
        crate::agent_host::scripted::ScriptedHost::new("/nonexistent").named("mac"),
    );
    let lost = AgentHostError::Unreachable {
        host: "mac".into(),
        detail: "timed out".into(),
    };
    let late = AgentHostError::Api {
        code: "timeout".into(),
        message: "no reply".into(),
    };
    for e in [&lost, &late] {
        let said = call_error(&host, "act", e).to_string();
        assert!(said.contains("may have worked"), "{said}");
        assert!(!said.contains("Nothing"), "{said}");
    }
    // A read, or a computer that is off when asked for one, changed nothing.
    assert!(
        call_error(&host, "look", &lost)
            .to_string()
            .contains("Nothing in the browser changed")
    );
}
