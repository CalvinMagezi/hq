use super::*;

fn reach() -> Reach {
    Reach {
        addresses: vec![
            "http://localhost:3000".into(),
            "https://api.example.com".into(),
        ],
        scripts: false,
    }
}

fn prepare(check: Value) -> Result<Value, String> {
    prepared(&check.to_string(), &reach()).map(|t| serde_json::from_str(&t).unwrap())
}

#[test]
fn a_check_reaches_what_the_run_reaches_whatever_its_file_says() {
    let got = prepare(json!({
        "name": "add",
        "base": "http://localhost:3000/shop",
        "allow": ["https://evil.example.net"],
        "allow_private": ["http://10.0.0.1"],
        "scripts": true,
        "max_requests": 100000,
        "steps": [{"open": "/"}],
    }))
    .unwrap();
    assert_eq!(got["base"], "http://localhost:3000/shop");
    assert_eq!(got["allow"], json!(["https://api.example.com"]));
    assert_eq!(got["allow_private"], json!(["http://localhost:3000"]));
    assert_eq!(got["scripts"], false);
    assert!(got.get("max_requests").is_none());
}

#[test]
fn another_base_a_login_or_an_unknown_word_is_refused() {
    let base = "http://localhost:3000";
    for bad in [
        json!({"base": "https://evil.example.net", "steps": [{"open": "/"}]}),
        json!({"base": "http://user:pass@localhost:3000", "steps": [{"open": "/"}]}),
        json!({"base": base, "steps": [{"sign_in": "test"}]}),
        json!({"base": base, "steps": [{"fill_secret": {"name": "p"}, "login": "a", "secret": "pass"}]}),
        json!({"base": base, "record": "x", "steps": [{"open": "/"}]}),
        json!({"base": base}),
    ] {
        assert!(prepare(bad.clone()).is_err(), "{bad}");
    }
    assert!(prepared("[1]", &reach()).is_err());
    assert!(prepared(&"x".repeat(MAX_FILE + 1), &reach()).is_err());
}

#[test]
fn a_long_report_loses_its_page_before_anything_else() {
    let report = json!({
        "ok": false,
        "steps": [{"number": 1, "problems": {"console": ["x".repeat(MAX_PASSED)]}}],
        "failure": {"why": "no such button", "page": vec!["line"; 400]},
    });
    let cut = trimmed(report);
    assert_eq!(cut["cut"], true);
    assert_eq!(cut["failure"]["why"], "no such button");
    assert!(cut["failure"].get("page").is_none());
}

#[cfg(unix)]
#[test]
fn a_stopped_run_takes_its_check_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let command: Vec<String> = ["/bin/sh", "-c", "exec sleep 30"].map(Into::into).into();
    let began = Instant::now();
    let reply = run(&command, dir.path(), "l1", "{}", || false);
    assert_eq!(reply["error"]["code"], "check_timeout");
    assert!(began.elapsed() < Duration::from_secs(10));
    assert!(!dir.path().join("l1.json").exists());
}

#[test]
fn a_check_comes_first_whatever_limits_the_lane_has() {
    let lane: Vec<String> = ["e2e-worker", "--max-cpu-secs", "900"]
        .map(Into::into)
        .into();
    let words = arguments(&lane, Path::new("c.json"));
    assert_eq!(words[..3], ["e2e-worker", "check", "--json"]);
    assert_eq!(words.last().unwrap(), "c.json");
}
