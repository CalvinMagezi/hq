use std::path::Path;
use std::sync::Arc;

use hq_db::{Database, actors, value_items};

use super::*;
use crate::agent_host::scripted::ScriptedHost;
use crate::lockbox::test_logins;

const TARGET: &str = "https://staging.example.com";

/// A host with one run that somebody else started: it says what the invite reaches, then seats.
fn host(dir: &Path, seats: bool) -> Host {
    let script = dir.join("host");
    let facts = json!({"result": {"ok": true, "result": {
        "role": "watch", "owner": "ChatGPT", "already": false,
        "run": {"engine": "ekyuma", "addresses": [TARGET], "services": false, "network": false, "profiles": ["staging"]},
    }}});
    let seated =
        json!({"result": {"ok": true, "result": {"you_have_the_wheel": false, "seats": []}}});
    let old =
        json!({"error": {"code": "bad_request", "message": "a lane takes open, snapshot or diff"}});
    let text = format!(
        r#"#!/bin/sh
[ "$1" = lane ] || {{ echo '{{"result":{{}}}}'; exit 0; }}
printf '%s %s\n' "$2" "$3" >> '{}'
[ "$2" = e2e.list ] && {{ echo '{{"result":{{"lanes":[],"max":8,"holders":true}}}}'; exit 0; }}
case "$3" in
  *'"op":"invite"'*) {};;
  *'"op":"join"'*) echo '{seated}';;
  *) echo '{seated}';;
esac
"#,
        dir.join("log").display(),
        if seats {
            format!("echo '{facts}'")
        } else {
            format!("echo '{old}' >&2; exit 1")
        },
    );
    std::fs::write(&script, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    Arc::new(ScriptedHost::new(script).named("macbook"))
}

fn sent(dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(dir.join("log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("e2e.call")?.trim().parse().ok())
        .collect()
}

fn joins(dir: &Path) -> usize {
    sent(dir)
        .iter()
        .filter(|c| c["request"]["op"] == "join")
        .count()
}

fn tool() -> (tempfile::TempDir, TestBrowserTool) {
    test_logins::install();
    let db = Arc::new(Database::open_memory().unwrap());
    (tempfile::tempdir().unwrap(), TestBrowserTool::new(db))
}

fn join_call(agent: &str) -> Value {
    let mut call = json!({"action": "join", "lane": "l1-1", "invite": "a1b2c3"});
    call[actors::ACTOR_ARG] = json!(actors::agent_key(agent));
    call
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
async fn nobody_is_seated_before_the_owner_says_so() {
    let (dir, tool) = tool();
    let host = host(dir.path(), true);
    let e = tool.run(host.clone(), join_call("duet")).await.unwrap_err();
    assert!(e.to_string().starts_with("Not started yet"), "{e}");
    assert_eq!(joins(dir.path()), 0);
    let (id, title, body) = cards(&tool.db).remove(0);
    assert_eq!(
        title,
        "Let pr_duet (its own key) join ChatGPT's test of staging.example.com?"
    );
    assert!(
        body.contains("watch it and change nothing") && body.contains("staging.example.com"),
        "{body}"
    );

    assert!(value_items::approve_by_id(&tool.db, &id).unwrap());
    let out = tool.run(host, join_call("duet")).await.unwrap();
    assert!(out["next"].as_str().unwrap().contains("watching"), "{out}");
    assert_eq!(joins(dir.path()), 1);
    let join = sent(dir.path()).pop().unwrap();
    assert_eq!(join["request"]["name"], "pr_duet (its own key)");
    assert_eq!(join["holder"], json!(actors::agent_key("duet")));
}

#[tokio::test]
async fn a_yes_to_start_the_same_test_does_not_let_an_agent_into_anothers_run() {
    let (dir, tool) = tool();
    let host = host(dir.path(), true);
    let mut start =
        json!({"action": "start", "target": TARGET, "title": "t", "profiles": ["staging"]});
    start[actors::ACTOR_ARG] = json!(actors::agent_key("duet"));
    let _ = tool.run(host.clone(), start).await;
    value_items::approve_by_id(&tool.db, &cards(&tool.db)[0].0).unwrap();
    let e = tool.run(host, join_call("duet")).await.unwrap_err();
    assert!(e.to_string().starts_with("Not started yet"), "{e}");
    assert_eq!(cards(&tool.db).len(), 2);
}

#[tokio::test]
async fn a_computer_from_before_seats_is_named_and_nothing_is_asked() {
    let (dir, tool) = tool();
    let e = tool
        .run(host(dir.path(), false), join_call("duet"))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("host_update"), "{e}");
    assert!(cards(&tool.db).is_empty());
}

#[test]
fn the_words_are_checked_before_anything_is_sent() {
    for (action, args, ok) in [
        ("share", json!({}), true),
        ("share", json!({"role": "drive"}), true),
        ("share", json!({"role": "admin"}), false),
        ("join", json!({"invite": "a1b2"}), true),
        ("join", json!({}), false),
        ("join", json!({"invite": "a b"}), false),
        ("pass", json!({"to": "Claude helpers on macbook"}), true),
        ("pass", json!({"to": "a\nb"}), false),
        ("who", json!({}), true),
    ] {
        assert_eq!(mistake(&args, action).is_none(), ok, "{action} {args}");
    }
}

#[test]
fn an_agent_with_no_seat_cannot_close_anothers_walk() {
    use super::super::seats::must_hold;
    let gone = |_: &str, _: Value| -> anyhow::Result<Value> {
        anyhow::bail!("there is no running lane with that id")
    };
    assert!(must_hold(&gone, "finish", "l1-1", false).is_err());
    assert!(must_hold(&gone, "replay", "l1-1", true).is_err());
    // Their own walk, on a run that idled out, still gets its report.
    assert!(must_hold(&gone, "finish", "l1-1", true).is_ok());
    let seated = |_: &str, _: Value| -> anyhow::Result<Value> {
        Ok(json!({"ok": true, "result": {"you_own_it": false, "you_have_the_wheel": false}}))
    };
    assert!(must_hold(&seated, "finish", "l1-1", false).is_err());
    assert!(must_hold(&seated, "replay", "l1-1", false).is_err());
    let owner = |_: &str, _: Value| -> anyhow::Result<Value> {
        Ok(json!({"ok": true, "result": {"you_own_it": true, "you_have_the_wheel": true}}))
    };
    assert!(must_hold(&owner, "finish", "l1-1", false).is_ok());
    assert!(must_hold(&owner, "replay", "l1-1", false).is_ok());
}

#[test]
fn a_computer_from_before_seats_still_lets_the_starter_finish() {
    use super::super::seats::must_hold;
    let old = |method: &str, _: Value| -> anyhow::Result<Value> {
        if method == "e2e.list" {
            return Ok(json!({"lanes": [{"id": "l1-1"}]}));
        }
        anyhow::bail!("bad_request: a lane takes open, snapshot or diff")
    };
    assert!(must_hold(&old, "finish", "l1-1", false).is_ok());
    assert!(must_hold(&old, "finish", "l2-2", false).is_err());
}
