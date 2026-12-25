//! `lockbox_request` against the real owner routes: a card the tool files is fulfilled by
//! `/api/secrets/fulfill`, from the same pending store, and what the owner typed is nowhere else.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use hq_lockbox::{Access, Who, field};
use hq_tool_api::registry::HqTool;
use hq_tools::lockbox::request::LockboxRequestTool;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::tests::{Rig, TOKEN, TURN, call, lockbox, rig};

const SITE: &str = "https://app.example.com";

/// A made-up value, built at run time so no scanner takes it for a key.
fn canary() -> String {
    format!("{}-{}", "typed", uuid::Uuid::new_v4().simple())
}

fn unique(stem: &str) -> String {
    format!("{stem}_{}", &uuid::Uuid::new_v4().simple().to_string()[..8])
}

fn args(items: Value) -> Value {
    json!({
        "items": items, "sites": [SITE], "reason": "To test the sign-in page",
        hq_db::actors::ACTOR_ARG: hq_db::actors::agent_key("mallory-bot"),
    })
}

fn tool(r: &Rig) -> Arc<LockboxRequestTool> {
    Arc::new(LockboxRequestTool::new(
        Arc::new(r.db.clone()),
        Some(r.state.secret_intake()),
    ))
}

/// Starts the call, which waits for the owner, and returns once its card is pending.
async fn file(r: &Rig, args: Value) -> tokio::task::JoinHandle<anyhow::Result<Value>> {
    let tool = tool(r);
    let task = tokio::spawn(async move { tool.execute(args).await });
    for _ in 0..100 {
        if !r.state.secret_requests.list_pending().is_empty() {
            return task;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no card was filed: {:?}", task.await);
}

fn pending_id(r: &Rig) -> String {
    r.state.secret_requests.list_pending()[0].request_id.clone()
}

async fn owner(r: &Rig, uri: &str, body: Value, api_key: bool) -> (StatusCode, String) {
    if !api_key {
        return call(&r.app, "POST", uri, body).await;
    }
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("x-api-key", "an-agent-key")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = r.app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// Everything every table holds, as text.
fn database_text(r: &Rig) -> String {
    r.db.with_conn(|c| {
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        let tables: Vec<String> = c
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        let mut all = String::new();
        for table in tables {
            let mut stmt = c.prepare(&format!("SELECT * FROM \"{table}\""))?;
            let n = stmt.column_count();
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                for i in 0..n {
                    if let Ok(value) = row.get_ref(i) {
                        all.push_str(&format!("{value:?} "));
                    }
                }
            }
        }
        Ok(all)
    })
    .unwrap()
}

fn files_text(root: &std::path::Path) -> String {
    let mut all = String::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for f in std::fs::read_dir(folder).unwrap().flatten() {
            if f.path().is_dir() {
                folders.push(f.path());
            } else if f.path().is_file() {
                all.push_str(&String::from_utf8_lossy(&std::fs::read(f.path()).unwrap()));
            }
        }
    }
    all
}

/// Collects every event a log line would carry, from any thread.
#[derive(Default)]
struct Logs(Mutex<String>);

struct Capture(Arc<Logs>);

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        struct V<'a>(&'a Logs);
        impl tracing::field::Visit for V<'_> {
            fn record_debug(&mut self, f: &tracing::field::Field, v: &dyn std::fmt::Debug) {
                self.0
                    .0
                    .lock()
                    .unwrap()
                    .push_str(&format!("{}={v:?} ", f.name()));
            }
        }
        event.record(&mut V(&self.0));
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// The one global log capture of this process, or a note that another test took it.
fn capture_logs() -> Arc<Logs> {
    let logs = Arc::new(Logs::default());
    tracing::subscriber::set_global_default(Capture(logs.clone()))
        .expect("another test took the log; run with cargo nextest");
    logs
}

#[tokio::test]
async fn a_card_the_tool_files_is_fulfilled_by_the_owner_route_and_the_value_is_nowhere_else() {
    let _turn = TURN.lock().await;
    let logs = capture_logs();
    let r = rig();
    let (b, dir) = lockbox();
    let (one, two) = (unique("acme"), unique("acme"));
    let mut heard = r.state.tx.subscribe();
    let waiting = file(
        &r,
        args(json!([
            {"name": one, "label": "Acme, alice", "account": "alice"},
            {"name": two, "label": "Acme, bob", "account": "bob"}
        ])),
    )
    .await;
    // The owner's apps are told, with metadata and no value.
    let first = heard.try_recv().expect("the owner's apps were not told");
    assert!(first.contains("secret_request_created"), "{first}");
    let shown = r.state.secret_requests.list_pending().remove(0);
    let asked: Vec<&str> = shown.vars.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(
        asked,
        ["password"],
        "the accounts are known, so only the password is typed"
    );

    let (status, list) = call(&r.app, "GET", "/api/secrets/pending", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(
        list.contains("mallory-bot") && list.contains("alice") && list.contains("bob"),
        "{list}"
    );

    let typed = canary();
    let id = pending_id(&r);
    let (status, text) = owner(
        &r,
        &format!("/api/secrets/fulfill/{id}"),
        json!({"values": {"password": typed}}),
        false,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");

    // The call that was waiting hears it, by name and with no value.
    let reply = waiting.await.unwrap().unwrap();
    assert_eq!(reply["status"], "saved");
    assert_eq!(reply["saved"], json!([one.clone(), two.clone()]));
    // The same call again finds it done and files nothing.
    let again = tool(&r)
        .execute(args(json!([
            {"name": one, "label": "Acme, alice", "account": "alice"},
            {"name": two, "label": "Acme, bob", "account": "bob"}
        ])))
        .await
        .unwrap();
    assert_eq!(again["status"], "saved");

    for (name, account) in [(&one, "alice"), (&two, "bob")] {
        let got = b.open(name, &Who::Hq, Access::Read, "x").unwrap();
        assert_eq!(got.secret.get(field::PASSWORD), Some(typed.as_str()));
        assert_eq!(got.secret.get(field::USERNAME), Some(account));
    }

    let mut seen = vec![
        text,
        list,
        reply.to_string(),
        again.to_string(),
        database_text(&r),
    ];
    while let Ok(m) = heard.try_recv() {
        seen.push(m);
    }
    let logged = logs.0.lock().unwrap().clone();
    assert!(
        logged.contains("secret request delivered"),
        "the log was not captured"
    );
    seen.push(logged);
    let mut folders = files_text(r.vault.path());
    // The Lockbox's own folder holds the sealed value, so it is looked at for the plain one only.
    folders.push_str(&files_text(&dir.join("lockbox")));
    seen.push(folders);
    assert!(seen.iter().all(|s| !s.contains(&typed)));
    assert!(seen[4].len() > 100, "the database dump is empty");
    for name in [one, two] {
        b.remove(&name).unwrap();
    }
}

#[tokio::test]
async fn an_api_key_can_neither_fulfil_nor_cancel_the_request() {
    let _turn = TURN.lock().await;
    let r = rig();
    let name = unique("acme");
    let _waiting = file(&r, args(json!([{"name": name, "label": "Acme"}]))).await;
    let id = pending_id(&r);
    let typed = canary();
    let fulfil = format!("/api/secrets/fulfill/{id}");
    let cancel = format!("/api/secrets/cancel/{id}");
    let body = json!({"values": {"username": "alice", "password": typed}});
    let (status, text) = owner(&r, &fulfil, body, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(!text.contains(&typed));
    let (status, _) = owner(&r, &cancel, Value::Null, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(r.state.secret_requests.list_pending().len(), 1);
    assert!(lockbox().0.meta(&name).is_err());
}

#[tokio::test]
async fn an_item_that_turns_up_before_the_owner_types_is_not_replaced_and_none_is_left_half_done() {
    let _turn = TURN.lock().await;
    let r = rig();
    let (b, _) = lockbox();
    let (one, two) = (unique("acme"), unique("acme"));
    let _waiting = file(
        &r,
        args(json!([
            {"name": one, "label": "Acme, alice", "account": "alice"},
            {"name": two, "label": "Acme, bob", "account": "bob"}
        ])),
    )
    .await;
    // The second name is taken while the card waits.
    let taken = hq_lockbox::NewItem {
        name: two.clone(),
        label: "Owner's own".into(),
        kind: hq_lockbox::Kind::WebsiteLogin,
        origins: vec![SITE.into()],
        send_as: hq_lockbox::SendAs::Nowhere,
        on: true,
    };
    let own = hq_lockbox::Secret::new()
        .with(field::PASSWORD, "kept".to_string())
        .unwrap();
    b.put(&taken, &own, false).unwrap();
    let typed = canary();
    let id = pending_id(&r);
    let (status, text) = owner(
        &r,
        &format!("/api/secrets/fulfill/{id}"),
        json!({"values": {"password": typed}}),
        false,
    )
    .await;
    assert_ne!(status, StatusCode::OK, "{text}");
    assert!(!text.contains(&typed), "{text}");
    assert!(
        b.meta(&one).is_err(),
        "the first item was stored although the second could not be"
    );
    assert_eq!(b.meta(&two).unwrap().label, "Owner's own");
    let kept = b.open(&two, &Who::Hq, Access::Read, "x").unwrap();
    assert_eq!(kept.secret.get(field::PASSWORD), Some("kept"));
    b.remove(&two).unwrap();
}

#[tokio::test]
async fn stop_everything_cancels_a_card_from_outside_and_the_no_is_remembered() {
    let r = rig();
    let call = args(json!([{"name": unique("acme"), "label": "Acme"}]));
    let waiting = file(&r, call.clone()).await;
    assert_eq!(r.state.secret_requests.cancel_outside().len(), 1);
    assert!(r.state.secret_requests.list_pending().is_empty());
    assert_eq!(waiting.await.unwrap().unwrap()["status"], "declined");
    let again = tool(&r).execute(call).await.unwrap();
    assert_eq!(again["status"], "declined");
}
