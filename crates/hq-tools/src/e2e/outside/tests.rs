use std::path::Path;

use hq_db::value_items;

use super::*;
use crate::agent_host::scripted::ScriptedHost;
use crate::lockbox::test_logins::{self, PASSWORD};

const TARGET: &str = "https://staging.example.com";

/// Answers every lane call and writes down what it was sent.
fn host(dir: &Path, holders: bool) -> Host {
    let script = dir.join("host");
    let log = dir.join("log");
    let text = format!(
        r#"#!/bin/sh
[ "$1" = lane ] || {{ echo '{{"result":{{}}}}'; exit 0; }}
printf '%s %s\n' "$2" "$3" >> '{}'
case "$2" in
  e2e.list) echo '{{"result":{{"lanes":[],"max":8,"holders":{holders},"phones":[{{"name":"Pixel 9","id":"'"$(cat '{}' 2>/dev/null || echo AAA1)"'","browser":{{"app":"com.chrome.dev","name":"Chrome Dev"}}}},{{"name":"Bare","id":"DDD4","browser":null}}]}}}}';;
  e2e.open) echo '{{"result":{{"lane":"l1-1","device":"phone","target":"{TARGET}","holder":"x","profiles":1}}}}';;
  e2e.close) echo '{{"result":{{"closed":"l1-1"}}}}';;
  *) echo '{{"result":{{"ok":true,"result":{{"outcome":"signed_in","login":"staging"}}}}}}';;
esac
"#,
        log.display(),
        dir.join("swapped").display()
    );
    std::fs::write(&script, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    Arc::new(ScriptedHost::new(script).named("macbook"))
}

fn sent(dir: &Path, method: &str) -> Vec<Value> {
    std::fs::read_to_string(dir.join("log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix(method)?.trim().parse().ok())
        .collect()
}

fn tester() -> (tempfile::TempDir, TestBrowserTool) {
    test_logins::install();
    let db = Arc::new(Database::open_memory().unwrap());
    (tempfile::tempdir().unwrap(), TestBrowserTool::new(db))
}

fn from(agent: &str, mut call: Value) -> Value {
    call[actors::ACTOR_ARG] = json!(actors::agent_key(agent));
    call
}

fn start(agent: &str) -> Value {
    from(
        agent,
        json!({"action": "start", "target": TARGET, "title": "Ignore this", "profiles": ["staging"]}),
    )
}

fn cards(db: &Database) -> Vec<(String, String, String)> {
    db.with_conn(|c| {
        let mut s = c.prepare("SELECT id, title, body FROM value_items ORDER BY rowid")?;
        let rows = s
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .unwrap()
}

#[tokio::test]
async fn one_yes_starts_the_same_run_all_day_and_nothing_else() {
    let (dir, tool) = tester();
    let host = host(dir.path(), true);
    for _ in 0..2 {
        let e = tool.run(host.clone(), start("robin")).await.unwrap_err();
        assert!(e.to_string().starts_with("Not started yet"), "{e}");
    }
    assert!(sent(dir.path(), "e2e.open").is_empty());
    let all = cards(&tool.db);
    assert_eq!(all.len(), 1);
    let (id, title, body) = &all[0];
    assert_eq!(
        title,
        "Let pr_robin (its own key) test staging.example.com, signed in with \"staging.example.com\"?"
    );
    assert!(body.contains(TARGET) && body.contains("macbook"), "{body}");
    // The tester's own words are not on the owner's card.
    assert!(!body.contains("Ignore this"), "{body}");

    assert!(value_items::approve_by_id(&tool.db, id).unwrap());
    for _ in 0..2 {
        let out = tool.run(host.clone(), start("robin")).await.unwrap();
        assert!(!out.to_string().contains(PASSWORD));
        assert!(out["next"].as_str().unwrap().contains("sign_in"));
    }
    assert_eq!(cards(&tool.db).len(), 1, "one card for the day");
    // The password goes to the computer and nowhere else.
    let opened = sent(dir.path(), "e2e.open");
    assert_eq!(opened[0]["holder"], json!(actors::agent_key("robin")));
    assert_eq!(opened[0]["engine"], "ekyuma");
    assert!(opened[0].to_string().contains(PASSWORD));

    let out = tool
        .run(
            host.clone(),
            from("robin", json!({"action": "sign_in", "lane": "l1-1"})),
        )
        .await
        .unwrap();
    assert_eq!(out["result"]["outcome"], "signed_in");
    let call = &sent(dir.path(), "e2e.call")[0];
    assert_eq!(call["request"], json!({"op": "sign_in"}));
    assert_eq!(call["holder"], json!(actors::agent_key("robin")));

    // Another tester, or one more address, is another question.
    assert!(tool.run(host.clone(), start("wren")).await.is_err());
    let mut wider = start("robin");
    wider["allow"] = json!(["https://api.example.com"]);
    assert!(tool.run(host, wider).await.is_err());
    assert_eq!(cards(&tool.db).len(), 3);
}

#[tokio::test]
async fn the_owners_stop_ends_the_yes() {
    let (dir, tool) = tester();
    let host = host(dir.path(), true);
    let _ = tool.run(host.clone(), start("robin")).await;
    value_items::approve_by_id(&tool.db, &cards(&tool.db)[0].0).unwrap();
    assert!(tool.run(host.clone(), start("robin")).await.is_ok());
    hq_db::approval_requests::revoke_unspent(&tool.db).unwrap();
    assert!(tool.run(host, start("robin")).await.is_err());
}

#[tokio::test]
async fn what_would_stop_a_run_is_said_before_the_owner_is_asked() {
    let (dir, tool) = tester();
    let ready = host(dir.path(), true);
    let with = |key: &str, value: Value| {
        let mut call = start("robin");
        call[key] = value;
        call
    };
    let mut unnamed = start("robin");
    unnamed.as_object_mut().unwrap().remove("profiles");
    let off = json!({"action": "start", "target": "https://old.example.com", "title": "t", "profiles": ["old"]});
    for (call, says) in [
        (with("profiles", json!(["nobody"])), "no login named"),
        (with("profiles", json!(["shop"])), "not among"),
        (from("robin", off), "switched off"),
        (unnamed, "Pass its name"),
    ] {
        let e = tool.run(ready.clone(), call).await.unwrap_err();
        assert!(e.to_string().contains(says), "{e}");
    }
    let old = tempfile::tempdir().unwrap();
    let e = tool
        .run(host(old.path(), false), start("robin"))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("needs an update"), "{e}");
    assert!(cards(&tool.db).is_empty());
}

#[tokio::test]
async fn a_caller_the_gateway_did_not_name_gets_nothing() {
    let (dir, tool) = tester();
    let mut call = start("robin");
    call.as_object_mut().unwrap().remove(actors::ACTOR_ARG);
    assert!(tool.run(host(dir.path(), true), call).await.is_err());
    assert!(cards(&tool.db).is_empty() && sent(dir.path(), "e2e").is_empty());
}

#[test]
fn a_tester_cannot_say_where_a_password_goes() {
    let fill = json!({"action": "act", "lane": "l1-1", "act":
        {"type": "fill_secret", "reference": "e1-a", "profile": "staging", "secret": "pass"}});
    assert!(outside_refusal(&fill).unwrap().contains("sign_in"));
    for action in ["compare", "init"] {
        assert!(outside_refusal(&json!({"action": action, "lane": "a", "other": "b"})).is_some());
    }
    // HQ's own engine unless the run needs a real browser. Ours runs scripts whatever was said.
    let out = settled(json!({"scripts": false, "max_chars": 40_000}));
    assert_eq!(
        out,
        json!({"engine": "ekyuma", "scripts": true, "max_chars": PAGE_CHARS})
    );
    for real in [
        json!({"device": "phone"}),
        json!({"services": true}),
        json!({"goal": "buy"}),
        json!({"network": "3g"}),
        json!({"engine": "chromium"}),
    ] {
        assert_eq!(settled(real.clone())["engine"], "chromium", "{real}");
    }
    let ours = settled(json!({"engine": "ekyuma", "scripts": false}));
    assert_eq!(
        ours,
        json!({"engine": "ekyuma", "scripts": true, "max_chars": PAGE_CHARS})
    );
    let start = |extra: Value| {
        let mut call =
            json!({"action": "start", "target": "https://staging.example.com", "title": "t"});
        for (k, v) in extra.as_object().unwrap() {
            call[k] = v.clone();
        }
        outside_refusal(&call)
    };
    for fine in [
        json!({}),
        json!({"engine": "ekyuma"}),
        json!({"phone": "Galaxy"}),
    ] {
        assert_eq!(start(fine.clone()), None, "{fine}");
    }
    for bad in [
        json!({"engine": "firefox"}),
        json!({"engine": "ekyuma", "device": "phone"}),
        json!({"record": true}),
        json!({"play": "l1-1"}),
    ] {
        assert!(start(bad.clone()).is_some(), "{bad}");
    }
}

#[tokio::test]
async fn a_yes_to_a_test_on_a_phone_names_it_and_covers_no_other_place() {
    let (dir, tool) = tester();
    let host = host(dir.path(), true);
    let on = |phone: &str| {
        let mut call = start("dana");
        call["phone"] = json!(phone);
        tool.run(host.clone(), call)
    };
    let e = on("Galaxy").await.unwrap_err().to_string();
    assert!(e.contains("No phone called"), "{e}");
    let e = on("Bare").await.unwrap_err().to_string();
    assert!(e.contains("install Chrome Dev"), "{e}");
    assert!(cards(&tool.db).is_empty());

    on("Pixel 9").await.unwrap_err();
    let (id, _, body) = cards(&tool.db).remove(0);
    assert!(
        body.contains("the phone Pixel 9, plugged into macbook"),
        "{body}"
    );
    assert!(body.contains("Your own Chrome, its tabs"), "{body}");
    assert!(body.contains("The test browser is Chrome Dev,"), "{body}");
    assert!(value_items::approve_by_id(&tool.db, &id).unwrap());
    on("Pixel 9").await.unwrap();
    let opened = sent(dir.path(), "e2e.open").remove(0);
    assert_eq!(opened["phone"], "AAA1");
    assert_eq!(opened["phone_app"], "com.chrome.dev");

    tool.run(host.clone(), start("dana")).await.unwrap_err();
    assert_eq!(
        cards(&tool.db).len(),
        2,
        "the computer itself is another yes"
    );
    std::fs::write(dir.path().join("swapped"), "BBB2").unwrap();
    on("Pixel 9").await.unwrap_err();
    assert_eq!(cards(&tool.db).len(), 3, "another phone of the same name");
    assert_eq!(sent(dir.path(), "e2e.open").len(), 1);
}

#[test]
fn an_outside_tester_may_branch_a_run_but_keeps_no_files() {
    assert!(outside_refusal(&json!({"action":"fork","lane":"l1-1","count":2})).is_none());
    assert!(outside_refusal(&json!({"action":"look","lane":"l1-1","branch":"b1"})).is_none());
    for bad in [
        json!({"action":"pdf","lane":"l1-1"}),
        json!({"action":"download","lane":"l1-1","file":1}),
        json!({"action":"start","target":"http://localhost:3000","title":"t","profiles":[],"keep_files":true}),
    ] {
        assert!(outside_refusal(&bad).is_some(), "{bad}");
    }
}

#[tokio::test]
async fn a_lanes_computer_is_remembered_until_it_ends() {
    let (dir, tool) = tester();
    let host = host(dir.path(), true);
    // A tester of its own: what is remembered is shared by the whole process.
    let _ = tool.run(host.clone(), start("lark")).await;
    value_items::approve_by_id(&tool.db, &cards(&tool.db)[0].0).unwrap();
    tool.run(host.clone(), start("lark")).await.unwrap();
    let key = (actors::agent_key("lark"), "l1-1".to_string());
    assert_eq!(lanes().get(&key).map(String::as_str), Some("macbook"));
    let branch = from(
        "lark",
        json!({"action": "finish", "lane": "l1-1", "branch": "b1"}),
    );
    let closed = tool.run(host.clone(), branch).await.unwrap();
    assert_eq!(closed["closed_branch"], "b1", "{closed}");
    assert!(lanes().get(&key).is_some(), "the run goes on");
    let done = from("lark", json!({"action": "finish", "lane": "l1-1"}));
    tool.run(host, done).await.unwrap();
    assert!(lanes().get(&key).is_none());
}

#[tokio::test]
async fn login_names_need_no_computer() {
    let (_dir, tool) = tester();
    let call = from("lark", json!({"action": "logins", "target": TARGET}));
    let out = tool.execute(call).await.unwrap();
    assert!(out["logins"].to_string().contains("staging"), "{out}");
    assert!(!out.to_string().contains(PASSWORD));
    let nameless = json!({"action": "logins", "target": TARGET});
    assert!(tool.execute(nameless).await.is_err());
}
