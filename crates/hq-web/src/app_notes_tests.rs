use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD as BASE64, URL_SAFE_NO_PAD};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;
use tower::ServiceExt;

use crate::WsState;

const TOKEN: &str = "test-web-token";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nmade-up";

struct Rig {
    vault: tempfile::TempDir,
    state: Arc<WsState>,
    app: axum::Router,
}

fn write(vault: &Path, rel: &str, body: &str) {
    let path = vault.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn rig() -> Rig {
    let vault = tempfile::tempdir().unwrap();
    for (rel, body) in [
        ("Notebooks/Ideas/One.md", "# One\n"),
        ("Notebooks/Ideas/Deeper/Two.md", "# Two\n"),
        (
            "Notebooks/Ideas/Mine.md",
            "---\naudience: private\n---\nmine\n",
        ),
        (
            "Notebooks/Ideas/Also.md",
            "---\nvisibility: private\n---\nalso\n",
        ),
        ("Notebooks/Other/Three.md", "# Three\n"),
        ("_system/SOUL.md", "identity\n"),
    ] {
        write(vault.path(), rel, body);
    }
    let mut state = WsState::new(vault.path().to_path_buf(), None);
    state.web_auth_token = Some(TOKEN.to_string());
    let state = Arc::new(state);
    let app = crate::create_router(state.clone());
    Rig { vault, state, app }
}

struct Answer {
    status: StatusCode,
    etag: Option<String>,
    body: Value,
}

impl Rig {
    async fn call(
        &self,
        method: &str,
        path: &str,
        bearer: Option<&str>,
        body: Option<Value>,
    ) -> Answer {
        self.call_with(method, path, bearer, body, &[]).await
    }

    async fn call_with(
        &self,
        method: &str,
        path: &str,
        bearer: Option<&str>,
        body: Option<Value>,
        headers: &[(&str, &str)],
    ) -> Answer {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        if let Some(bearer) = bearer {
            request = request.header("authorization", format!("Bearer {bearer}"));
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request
            .body(Body::from(body.map(|v| v.to_string()).unwrap_or_default()))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let etag = response
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Answer {
            status,
            etag,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    async fn owner(&self, method: &str, path: &str, body: Option<Value>) -> Answer {
        self.call_with(method, path, Some(TOKEN), body, &[("x-hq-client", "web")])
            .await
    }

    async fn key(&self) -> String {
        let made = self
            .owner(
                "POST",
                "/api/app-keys",
                Some(json!({
                    "name": "Example App",
                    "folders": ["Notebooks/Ideas/"],
                    "inbox": "Notebooks/Inbox/Example",
                })),
            )
            .await;
        assert_eq!(made.status, StatusCode::OK, "{}", made.body);
        made.body["key"].as_str().unwrap().to_string()
    }

    async fn put(&self, key: &str, id: &str, body: Value) -> Answer {
        self.call(
            "PUT",
            &format!("/api/app-notes/inbox/{id}"),
            Some(key),
            Some(body),
        )
        .await
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.vault.path().join(rel)).unwrap()
    }

    fn paths(listing: &Value) -> Vec<&str> {
        listing["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["path"].as_str().unwrap())
            .collect()
    }
}

#[tokio::test]
async fn a_key_lists_and_reads_only_its_folders_and_no_private_note() {
    let rig = rig();
    let key = rig.key().await;
    let list = rig.call("GET", "/api/app-notes", Some(&key), None).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert_eq!(
        Rig::paths(&list.body),
        ["Notebooks/Ideas/Deeper/Two.md", "Notebooks/Ideas/One.md"]
    );
    assert_eq!(list.body["held_back"], 2);

    let etag = list.etag.unwrap();
    let same = rig
        .call_with(
            "GET",
            "/api/app-notes",
            Some(&key),
            None,
            &[("if-none-match", &etag)],
        )
        .await;
    assert_eq!(same.status, StatusCode::NOT_MODIFIED);

    let one = rig
        .call(
            "GET",
            "/api/app-notes/note?path=Notebooks/Ideas/One.md",
            Some(&key),
            None,
        )
        .await;
    assert_eq!(one.body["markdown"], "# One\n");
    for path in [
        "Notebooks/Ideas/Mine.md",
        "Notebooks/Ideas/Also.md",
        "Notebooks/Other/Three.md",
        "Notebooks/Ideas/../Other/Three.md",
        "_system/SOUL.md",
        "/etc/hostname",
    ] {
        let refused = rig
            .call(
                "GET",
                &format!("/api/app-notes/note?path={path}"),
                Some(&key),
                None,
            )
            .await;
        assert_eq!(refused.status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_out_of_a_folder_is_not_followed() {
    let rig = rig();
    let key = rig.key().await;
    let vault = rig.vault.path();
    std::os::unix::fs::symlink(vault.join("_system"), vault.join("Notebooks/Ideas/sys")).unwrap();
    std::os::unix::fs::symlink(
        vault.join("_system/SOUL.md"),
        vault.join("Notebooks/Ideas/soul.md"),
    )
    .unwrap();
    let list = rig.call("GET", "/api/app-notes", Some(&key), None).await;
    assert!(
        Rig::paths(&list.body)
            .iter()
            .all(|p| !p.contains("soul") && !p.contains("sys"))
    );
    for path in ["Notebooks/Ideas/soul.md", "Notebooks/Ideas/sys/SOUL.md"] {
        let refused = rig
            .call(
                "GET",
                &format!("/api/app-notes/note?path={path}"),
                Some(&key),
                None,
            )
            .await;
        assert_eq!(refused.status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn a_key_opens_nothing_else_and_the_web_sign_in_opens_no_notes_route() {
    let rig = rig();
    let key = rig.key().await;
    for path in [
        "/api/tree",
        "/api/note?path=Notebooks/Other/Three.md",
        "/api/app-keys",
        "/api/tasks",
        "/api/search?q=three",
    ] {
        let refused = rig.call("GET", path, Some(&key), None).await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{path}");
    }
    let mcp = rig
        .call(
            "POST",
            "/mcp",
            Some(&key),
            Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})),
        )
        .await;
    assert!(!mcp.status.is_success(), "{}", mcp.status);
    for bearer in [None, Some(TOKEN), Some("hqx_000000000000_nothing")] {
        let refused = rig.call("GET", "/api/app-notes", bearer, None).await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{bearer:?}");
    }
}

#[tokio::test]
async fn a_removed_key_stops_at_once() {
    let rig = rig();
    let key = rig.key().await;
    let listed = rig.owner("GET", "/api/app-keys", None).await;
    let id = listed.body["keys"][0]["id"].as_str().unwrap().to_string();
    assert!(!listed.body.to_string().contains(&key));
    let gone = rig
        .owner("DELETE", &format!("/api/app-keys/{id}"), None)
        .await;
    assert_eq!(gone.status, StatusCode::OK);
    let refused = rig.call("GET", "/api/app-notes", Some(&key), None).await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_app_can_check_it_reached_the_hq_that_made_its_key() {
    let rig = rig();
    let key = rig.key().await;
    let id = hq_db::app_notes::id_of(&key).unwrap();
    let nonce = URL_SAFE_NO_PAD.encode([7u8; 32]);
    let hello = rig
        .call(
            "GET",
            &format!("/api/app-notes/hello?key={id}&nonce={nonce}"),
            None,
            None,
        )
        .await;
    let expected =
        hq_core::server_proof::answer_app_key(&Sha256::digest(key.as_bytes()), &[7u8; 32]);
    assert_eq!(hello.body["proof"], expected);
    let unknown = rig
        .call(
            "GET",
            &format!("/api/app-notes/hello?key=000000000000&nonce={nonce}"),
            None,
            None,
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_resend_changes_nothing_and_an_edit_in_hq_is_never_overwritten() {
    let rig = rig();
    let key = rig.key().await;
    let send = |text: &str| {
        json!({
            "title": "Meeting: week 1",
            "markdown": format!("---\ntags: [meeting]\npinned: true\n---\n{text}\n![[picture]]\n"),
            "picture_png_base64": BASE64.encode(PNG),
        })
    };

    let first = rig.put(&key, "note-0001", send("first")).await;
    assert_eq!(first.body["outcome"], "created", "{}", first.body);
    let rel = "Notebooks/Inbox/Example/Meeting week 1.md";
    assert_eq!(first.body["path"], rel);
    let saved = rig.read(rel);
    assert!(saved.contains("source: example-app"), "{saved}");
    assert!(saved.contains("app_note_id: note-0001"), "{saved}");
    assert!(
        saved.contains("meeting") && !saved.contains("pinned"),
        "{saved}"
    );
    assert!(
        saved.contains("[Drawing](vault:Notebooks/Inbox/Example/Meeting%20week%201.png)"),
        "{saved}"
    );

    // The list names the same hash, so the app knows its own note when it sees it.
    let list = rig.call("GET", "/api/app-notes", Some(&key), None).await;
    let listed = list.body["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["path"] == rel)
        .unwrap();
    assert_eq!(listed["hash"], first.body["hash"]);

    let again = rig.put(&key, "note-0001", send("first")).await;
    assert_eq!(again.body["outcome"], "unchanged");
    assert_eq!(again.body["hash"], first.body["hash"]);

    let second = rig.put(&key, "note-0001", send("second")).await;
    assert_eq!(second.body["outcome"], "updated", "{}", second.body);
    assert_eq!(second.body["path"], rel);

    // The owner writes on it in HQ, so the next send goes beside it.
    let edited = format!("{}\nmy own line\n", rig.read(rel));
    write(rig.vault.path(), rel, &edited);
    let third = rig.put(&key, "note-0001", send("third")).await;
    assert_eq!(third.body["outcome"], "written_beside", "{}", third.body);
    let beside = "Notebooks/Inbox/Example/Meeting week 1 2.md";
    assert_eq!(third.body["path"], beside);
    assert_eq!(rig.read(rel), edited);

    // And the send after that updates the second note, not a third one.
    let fourth = rig.put(&key, "note-0001", send("fourth")).await;
    assert_eq!(fourth.body["outcome"], "updated", "{}", fourth.body);
    assert_eq!(fourth.body["path"], beside);

    // The inbox is listed, so the app sees both.
    let list = rig.call("GET", "/api/app-notes", Some(&key), None).await;
    let inbox = Rig::paths(&list.body)
        .into_iter()
        .filter(|p| p.starts_with("Notebooks/Inbox/Example/"))
        .count();
    assert_eq!(inbox, 2);
}

#[tokio::test]
async fn a_send_saved_but_not_recorded_is_not_made_twice() {
    let rig = rig();
    let key = rig.key().await;
    let send = json!({"title": "Once", "markdown": "words\n"});
    let first = rig.put(&key, "note-0002", send.clone()).await;
    assert_eq!(first.body["outcome"], "created", "{}", first.body);
    // As if HQ stopped between writing the note and recording it.
    let db = hq_db::Database::open(&rig.vault.path().join("_data/vault.db")).unwrap();
    db.with_conn(|c| Ok(c.execute("DELETE FROM app_note_items", [])?))
        .unwrap();
    let again = rig.put(&key, "note-0002", send).await;
    assert_eq!(again.body["outcome"], "unchanged", "{}", again.body);
    assert_eq!(again.body["path"], first.body["path"]);
}

#[tokio::test]
async fn bad_sends_are_refused_and_write_nothing() {
    let rig = rig();
    let key = rig.key().await;
    for (id, body) in [
        ("short", json!({"title": "x", "markdown": "y"})),
        (
            "note-0003",
            json!({"title": "x", "markdown": "y", "picture_png_base64": "!!"}),
        ),
        (
            "note-0003",
            json!({"title": "x", "markdown": "y", "picture_png_base64": BASE64.encode(b"GIF89a")}),
        ),
        (
            "note-0003",
            json!({"title": "x", "markdown": "y".repeat(600 * 1024)}),
        ),
    ] {
        let refused = rig.put(&key, id, body).await;
        assert!(refused.status.is_client_error(), "{id}: {}", refused.status);
    }
    assert!(!rig.vault.path().join("Notebooks/Inbox/Example").exists());

    // A title cannot choose where the note goes.
    let sneaky = rig
        .put(
            &key,
            "note-0004",
            json!({"title": "../../_system/SOUL", "markdown": "no\n"}),
        )
        .await;
    assert_eq!(
        sneaky.body["path"],
        "Notebooks/Inbox/Example/system SOUL.md"
    );
    assert_eq!(rig.read("_system/SOUL.md"), "identity\n");
}

#[tokio::test]
async fn a_key_is_only_made_for_real_folders_inside_the_notes() {
    let rig = rig();
    for body in [
        json!({"name": "App", "folders": ["_system"], "inbox": "Notebooks/Inbox/App"}),
        json!({"name": "App", "folders": ["Notebooks"], "inbox": "Notebooks/Inbox/App"}),
        json!({"name": "App", "folders": ["Notebooks/Nope"], "inbox": "Notebooks/Inbox/App"}),
        json!({"name": "App", "folders": [], "inbox": "Notebooks/../_system"}),
        json!({"name": "Anthropic", "folders": [], "inbox": "Notebooks/Inbox/App"}),
        json!({"name": "  ", "folders": [], "inbox": "Notebooks/Inbox/App"}),
    ] {
        let refused = rig.owner("POST", "/api/app-keys", Some(body.clone())).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{body}");
    }
}

#[tokio::test]
async fn a_key_works_the_same_through_the_paired_devices_door() {
    let mut rig = rig();
    let key = rig.key().await;
    rig.app = crate::devices_door::guard(
        rig.app.clone(),
        crate::mcp_http::McpKeys::from_env(),
        rig.state.clone(),
    );
    let list = rig.call("GET", "/api/app-notes", Some(&key), None).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let sent = rig
        .put(
            &key,
            "note-0005",
            json!({"title": "Over", "markdown": "there\n"}),
        )
        .await;
    assert_eq!(sent.body["outcome"], "created", "{}", sent.body);
}
