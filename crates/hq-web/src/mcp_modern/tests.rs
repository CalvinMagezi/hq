use super::*;

fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in pairs {
        headers.insert(*name, value.parse().unwrap());
    }
    headers
}

/// A request and the headers that go with it, as a current client sends them.
fn request(method: &str, name: Option<&str>, capabilities: Value) -> (HeaderMap, Value) {
    let mut params = json!({"_meta": {
        VERSION_META: CURRENT,
        CAPABILITIES_META: capabilities,
    }});
    let mut pairs = vec![(VERSION_HEADER, CURRENT), (METHOD_HEADER, method)];
    if let Some(name) = name {
        params["name"] = name.into();
        pairs.push((NAME_HEADER, name));
    }
    (
        headers(&pairs),
        json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
    )
}

fn refused(headers: &HeaderMap, body: &Value) -> (StatusCode, i64) {
    let Err(reply) = era(headers, body, false) else {
        panic!("refused");
    };
    (
        reply.status,
        reply.body.0["error"]["code"].as_i64().unwrap(),
    )
}

#[test]
fn a_current_request_is_taken_with_its_headers_and_says_whether_it_takes_tasks() {
    let (h, body) = request("tools/call", Some("hq_call"), json!({}));
    assert_eq!(
        era(&h, &body, false).ok(),
        Some(Era::Current { tasks: false })
    );
    let takes = json!({"extensions": {TASKS_EXTENSION: {}}});
    let (h, body) = request("tools/call", Some("hq_call"), takes);
    assert_eq!(
        era(&h, &body, false).ok(),
        Some(Era::Current { tasks: true })
    );
}

#[test]
fn a_header_that_disagrees_with_the_body_is_refused() {
    let mismatch = (StatusCode::BAD_REQUEST, HEADER_MISMATCH);
    let (h, body) = request("tools/call", Some("hq_call"), json!({}));
    for header_name in [VERSION_HEADER, METHOD_HEADER, NAME_HEADER] {
        let mut missing = h.clone();
        missing.remove(header_name);
        assert_eq!(refused(&missing, &body), mismatch, "{header_name} missing");
        let mut other = h.clone();
        other.insert(header_name, "other".parse().unwrap());
        assert_eq!(refused(&other, &body), mismatch, "{header_name} differs");
    }
}

#[test]
fn a_name_may_be_sent_packed_in_base64() {
    let (mut h, body) = request("tools/call", Some("hq_call"), json!({}));
    h.insert(NAME_HEADER, "=?base64?aHFfY2FsbA==?=".parse().unwrap());
    assert!(era(&h, &body, false).is_ok());
    h.insert(NAME_HEADER, "=?base64?***?=".parse().unwrap());
    assert_eq!(refused(&h, &body).1, HEADER_MISMATCH);
}

#[test]
fn a_task_request_names_its_task_in_the_header() {
    let (mut h, mut body) = request("tasks/get", None, json!({}));
    body["params"]["taskId"] = "task_1".into();
    assert_eq!(refused(&h, &body).1, HEADER_MISMATCH);
    h.insert(NAME_HEADER, "task_1".parse().unwrap());
    assert!(era(&h, &body, false).is_ok());
}

#[test]
fn missing_capabilities_and_unknown_versions_are_refused() {
    let (h, mut body) = request("tools/list", None, json!({}));
    body["params"]["_meta"]
        .as_object_mut()
        .unwrap()
        .remove(CAPABILITIES_META);
    assert_eq!(
        refused(&h, &body),
        (StatusCode::BAD_REQUEST, INVALID_PARAMS)
    );

    let (h, mut body) = request("tools/list", None, json!({}));
    body["params"]["_meta"][VERSION_META] = "2099-01-01".into();
    let Err(reply) = era(&h, &body, false) else {
        panic!("refused");
    };
    assert_eq!(reply.body.0["error"]["code"], UNSUPPORTED_VERSION);
    assert_eq!(reply.body.0["error"]["data"]["requested"], "2099-01-01");
    assert_eq!(reply.body.0["error"]["data"]["supported"][0], CURRENT);

    // The header says current and the body says nothing of it.
    let bare = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let current = headers(&[(VERSION_HEADER, CURRENT)]);
    assert_eq!(refused(&current, &bare).1, INVALID_PARAMS);
}

#[test]
fn an_older_request_needs_no_headers_and_a_wrong_version_header_is_a_400() {
    let bare = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    assert_eq!(era(&HeaderMap::new(), &bare, false).ok(), Some(Era::Older));
    for version in OLDER_VERSIONS {
        let h = headers(&[(VERSION_HEADER, version)]);
        assert_eq!(era(&h, &bare, false).ok(), Some(Era::Older), "{version}");
    }
    let h = headers(&[(VERSION_HEADER, "1900-01-01")]);
    assert_eq!(
        refused(&h, &bare),
        (StatusCode::BAD_REQUEST, UNSUPPORTED_VERSION)
    );
    // `initialize` settles the version itself.
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"});
    assert_eq!(era(&h, &init, false).ok(), Some(Era::Older));
}

#[test]
fn the_switch_answers_everything_the_older_way() {
    let (mut h, body) = request("server/discover", None, json!({}));
    h.remove(METHOD_HEADER);
    assert_eq!(era(&h, &body, true).ok(), Some(Era::Older));
}

#[test]
fn every_result_says_its_type_and_the_lists_say_how_long_they_keep() {
    let listed = finish(
        "tools/list",
        Json(json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": []}})),
    );
    let result = &listed.body.0["result"];
    assert_eq!(listed.status, StatusCode::OK);
    assert_eq!(result["resultType"], "complete");
    assert_eq!(result["cacheScope"], "private");
    assert!(result["ttlMs"].as_u64().is_some());
    assert_eq!(result["_meta"][SERVER_INFO_META]["name"], "agent-hq");

    let task = finish(
        "tools/call",
        Json(json!({"result": {"resultType": "task", "_meta": {"hq/agentSession": "as_1"}}})),
    );
    let result = &task.body.0["result"];
    assert_eq!(result["resultType"], "task");
    assert_eq!(result["_meta"]["hq/agentSession"], "as_1");
    assert!(result.get("ttlMs").is_none(), "only the lists are cached");

    let unknown = finish("ping", Json(json!({"error": {"code": METHOD_NOT_FOUND}})));
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let tool = finish(
        "tools/call",
        Json(json!({"error": {"code": INVALID_PARAMS}})),
    );
    assert_eq!(tool.status, StatusCode::OK);
}
