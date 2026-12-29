use std::sync::{Arc, OnceLock};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use hq_lockbox::{Access, FileKey, Lockbox, Who, field};
use hq_tools::secret_intake::{LockboxTarget, SecretRequestCreate, TARGET_LOCKBOX};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::WsState;
use crate::router::create_router;

pub(crate) const TOKEN: &str = "owner-secret-token";
const VALUE: &str = "planted-fake-key-0123456789";

/// One Lockbox for this test process, as in a real one. Each test uses names of its own; the ones
/// that shut it hold the lock.
pub(crate) fn lockbox() -> (Arc<Lockbox>, std::path::PathBuf) {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    let dir = DIR.get_or_init(|| {
        let tmp = tempfile::tempdir().unwrap();
        hq_lockbox::install(Lockbox::new(
            tmp.path().join("lockbox"),
            Arc::new(FileKey(tmp.path().join("key"))),
        ));
        tmp
    });
    (hq_lockbox::installed().unwrap(), dir.path().to_path_buf())
}

pub(crate) static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) struct Rig {
    pub(crate) state: Arc<WsState>,
    pub(crate) app: axum::Router,
    pub(crate) vault: tempfile::TempDir,
    pub(crate) db: hq_db::Database,
}

pub(crate) fn rig() -> Rig {
    lockbox();
    let vault = tempfile::TempDir::new().unwrap();
    let mut state = WsState::new(vault.path().to_path_buf(), None);
    state.web_auth_token = Some(TOKEN.into());
    let db = state.db.clone();
    let state = Arc::new(state);
    Rig {
        app: create_router(state.clone()),
        state,
        vault,
        db,
    }
}

pub(crate) async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Value,
) -> (StatusCode, String) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Body::from(if body.is_null() {
            String::new()
        } else {
            body.to_string()
        }))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

fn form(name: &str) -> Value {
    json!({
        "name": name, "label": "Acme", "sites": ["https://api.example.com"],
        "values": {"key": VALUE}
    })
}

#[tokio::test]
async fn only_the_owner_gets_in() {
    let r = rig();
    for (method, uri) in [
        ("GET", "/api/lockbox"),
        ("POST", "/api/lockbox/items"),
        ("DELETE", "/api/lockbox/items/x"),
        ("POST", "/api/lockbox/logins/import"),
        ("POST", "/api/lockbox/items/x/on"),
        ("POST", "/api/lockbox/shut"),
        ("POST", "/api/lockbox/permissions"),
        ("POST", "/api/lockbox/permissions/remove"),
        ("GET", "/api/lockbox/google/found"),
        ("POST", "/api/lockbox/google/connect"),
        ("POST", "/api/lockbox/google/finish"),
    ] {
        let ask = |token: Option<&str>, api_key: bool| {
            let mut b = Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json");
            if let Some(t) = token {
                b = b.header("authorization", format!("Bearer {t}"));
            }
            if api_key {
                b = b.header("x-api-key", "k");
            }
            b.body(Body::from(
                json!({"on": true, "shut": true, "who": "hq", "item": "x", "access": "read", "address": "x", "reach": "read"}).to_string(),
            ))
            .unwrap()
        };
        let res = r.app.clone().oneshot(ask(None, false)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{method} {uri}");
        let res = r.app.clone().oneshot(ask(Some(TOKEN), true)).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{method} {uri}");
    }
}

#[tokio::test]
async fn a_key_is_put_in_switched_off_and_taken_out() {
    let _turn = TURN.lock().await;
    let r = rig();
    let (status, text) = call(&r.app, "POST", "/api/lockbox/items", form("screen")).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(!text.contains(VALUE));
    let (status, _) = call(&r.app, "POST", "/api/lockbox/items", form("screen")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let mut wrong = form("other");
    wrong["sites"] = json!(["*.example.com"]);
    let (status, text) = call(&r.app, "POST", "/api/lockbox/items", wrong).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!text.contains(VALUE), "{text}");

    let on = "/api/lockbox/items/screen/on";
    let (status, _) = call(&r.app, "POST", on, json!({"on": false})).await;
    assert_eq!(status, StatusCode::OK);
    let (b, _) = lockbox();
    assert!(b.open("screen", &Who::Hq, Access::Read, "x").is_err());
    let (status, _) = call(&r.app, "DELETE", "/api/lockbox/items/screen", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&r.app, "DELETE", "/api/lockbox/items/screen", Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A body that is not a form is refused without a word of it in the answer.
#[tokio::test]
async fn a_broken_form_is_not_quoted_back() {
    let r = rig();
    let (status, text) = call(
        &r.app,
        "POST",
        "/api/lockbox/items",
        json!({"name": "x", "sites": VALUE, "values": VALUE}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!text.contains("planted"), "{text}");
}

/// The done test of the design: a planted value typed on a card is used, and is then in no answer,
/// no broadcast, no note, no database and no file.
#[tokio::test]
async fn a_key_typed_on_a_card_is_kept_and_is_nowhere_else() {
    let _turn = TURN.lock().await;
    let r = rig();
    let (b, dir) = lockbox();
    let mut heard = r.state.tx.subscribe();
    let (view, _rx) = r
        .state
        .secret_requests
        .create(SecretRequestCreate {
            host: "HQ".into(),
            target_kind: TARGET_LOCKBOX.into(),
            reason: "To read your boards".into(),
            ttl_secs: 900,
            lockbox: Some(LockboxTarget {
                name: "card".into(),
                label: "Acme".into(),
                sites: vec!["api.example.com".into()],
                send_as: hq_lockbox::SendAs::Bearer,
                replaces: false,
                account: None,
                more: Vec::new(),
            }),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(view.vars.len(), 1);
    assert_eq!(view.env_file, "Lockbox: card, sent only to api.example.com");
    let (status, text) = call(
        &r.app,
        "POST",
        &format!("/api/secrets/fulfill/{}", view.request_id),
        json!({"values": {"key": VALUE}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let got = b.open("card", &Who::Hq, Access::Read, "x").unwrap();
    assert_eq!(got.secret.get(field::KEY), Some(VALUE));

    let (_, screen) = call(&r.app, "GET", "/api/lockbox", Value::Null).await;
    assert!(screen.contains("\"card\""));
    let mut seen = vec![text, screen];
    while let Ok(m) = heard.try_recv() {
        seen.push(m);
    }
    r.db.with_conn(|c| Ok(c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?))
        .unwrap();
    let mut folders = vec![r.vault.path().to_path_buf(), dir];
    while let Some(folder) = folders.pop() {
        for f in std::fs::read_dir(folder).unwrap().flatten() {
            if f.path().is_dir() {
                folders.push(f.path());
            } else if f.path().is_file() {
                seen.push(String::from_utf8_lossy(&std::fs::read(f.path()).unwrap()).into_owned());
            }
        }
    }
    assert!(seen.len() > 5);
    assert!(seen.iter().all(|s| !s.contains(VALUE)));
    b.remove("card").unwrap();
}

#[tokio::test]
async fn stop_everything_shuts_it_and_only_the_owner_opens_it() {
    let _turn = TURN.lock().await;
    let r = rig();
    let (b, _) = lockbox();
    call(&r.app, "POST", "/api/lockbox/items", form("stopped")).await;
    let db = r.db.clone();
    let report = tokio::task::spawn_blocking(move || crate::stop_everything::run(&db))
        .await
        .unwrap();
    assert_eq!(report.lockbox_items, 1);
    assert!(
        report.summary().contains("shut the Lockbox"),
        "{}",
        report.summary()
    );
    assert!(b.open("stopped", &Who::Hq, Access::Read, "x").is_err());
    let (status, _) = call(&r.app, "POST", "/api/lockbox/shut", json!({"shut": false})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(b.open("stopped", &Who::Hq, Access::Read, "x").is_ok());
    b.remove("stopped").unwrap();
}

/// What the browser does is in the hands of whoever opens the address, so a return the owner did
/// not begin changes nothing, and the secret of the client is in no answer.
#[tokio::test]
async fn google_is_signed_in_only_from_here() {
    let r = rig();
    let connect = "/api/lockbox/google/connect";
    let (status, _) = call(&r.app, "POST", connect, json!({"reach": "read"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // A computer HQ does not know gives no client, and is not asked.
    let elsewhere = json!({"from": {"computer": "nobody", "setup": "gws"}, "reach": "read"});
    let (status, text) = call(&r.app, "POST", connect, elsewhere).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    let client = json!({
        "client_id": "0-planted.apps.googleusercontent.com", "client_secret": VALUE,
        "reach": "read_and_save"
    });
    let (status, text) = call(&r.app, "POST", connect, client).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("accounts.google.com") && !text.contains(VALUE));

    let open = |uri: &str| Request::builder().uri(uri).body(Body::empty()).unwrap();
    let guess = open("/google/return?state=guess&code=%3Cb%3E");
    let res = r.app.clone().oneshot(guess).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        res.headers()["content-security-policy"],
        "default-src 'none'"
    );
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("not started here"));

    let pasted = json!({"address": "http://127.0.0.1:1/google/return?state=guess&code=x"});
    let (status, _) = call(&r.app, "POST", "/api/lockbox/google/finish", pasted).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(lockbox().0.list().iter().all(|m| m.name != "google"));
}

/// The same for any other tool, and what the owner typed is in no answer.
#[tokio::test]
async fn a_tool_is_connected_only_from_here() {
    let r = rig();
    let connect = "/api/lockbox/tools/connect";
    for body in [
        json!({}),
        json!({"label": "Notes", "url": "http://mcp.example.com/mcp", "client_secret": VALUE}),
        json!({"label": "Lockbox", "url": "https://mcp.example.com/mcp"}),
        json!({"label": "Notes", "url": format!("https://me:{VALUE}@mcp.example.com/mcp")}),
        json!({"again": "nothing-there"}),
        json!({"client_secret": VALUE, "label": 1}),
    ] {
        let (status, text) = call(&r.app, "POST", connect, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
        assert!(!text.contains(VALUE), "{text}");
    }
    let guess = "/connect/return?state=guess&code=%3Cb%3E&iss=%3Ci%3E";
    let req = Request::builder().uri(guess).body(Body::empty()).unwrap();
    let res = r.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let pasted = json!({"address": format!("http://127.0.0.1:1{guess}")});
    let (status, _) = call(&r.app, "POST", "/api/lockbox/tools/finish", pasted).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, text) = call(&r.app, "GET", "/api/lockbox", Value::Null).await;
    assert!(text.contains("https://mcp.notion.com/mcp"));
}

/// The file a password manager exported comes in as text. No answer holds a password, and a file that
/// is something else is not quoted back.
#[tokio::test]
async fn a_file_of_logins_comes_in_switched_off() {
    let _turn = TURN.lock().await;
    let r = rig();
    let send = async |text: &str| {
        let req = Request::builder()
            .method("POST")
            .uri("/api/lockbox/logins/import")
            .header("authorization", format!("Bearer {TOKEN}"))
            .body(Body::from(text.to_string()))
            .unwrap();
        let res = r.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    };
    let (status, text) = send(&format!(
        "name,url,username,password\nx,https://club.example.com/in,sam@example.com,{VALUE}\n\
         y,https://my.examplebank.com/,sam,{VALUE}\n"
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(!text.contains(VALUE));
    let got: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(got["imported"]["added"], 1);
    assert_eq!(got["imported"]["left_out"], 1);
    assert_eq!(got["accounts"]["club_example"], "sam@example.com");
    let items = got["items"].as_array().unwrap();
    let club = items.iter().find(|i| i["name"] == "club_example").unwrap();
    assert_eq!(
        (&club["on"], &club["kind"]),
        (&json!(false), &json!("website_login"))
    );

    let (status, text) = send(&format!("not,a,list\n1,2,{VALUE}\n")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!text.contains(VALUE), "{text}");
}
