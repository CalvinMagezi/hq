use std::io::Write;

use super::*;

fn start(extra: Value) -> Value {
    let mut args = json!({"action": "start", "repo": "o/r"});
    for (k, v) in extra.as_object().unwrap() {
        args[k] = v.clone();
    }
    args
}

#[test]
fn a_request_is_checked_before_anyone_is_asked() {
    assert!(check(&start(json!({"url": "https://example.com"}))).is_ok());
    for bad in [
        json!({}),
        json!({"url": "file:///etc/passwd"}),
        json!({"url": "https://example.com", "on": ["android"]}),
        json!({"url": "https://example.com", "on": []}),
        json!({"steps": ["see"]}),
        json!({"run": "x".repeat(MAX_REQUEST_CHARS)}),
        json!({"url": "https://example.com", "ref": "--upload-pack=x"}),
    ] {
        assert!(check(&start(bad.clone())).is_err(), "{bad}");
    }
    assert!(check(&json!({"action": "result", "repo": "o/r", "id": "0a1b2c3d"})).is_ok());
    for id in ["0a1b2c3", "0a1b2c3d/..", "zzzzzzzz"] {
        assert!(check(&json!({"action": "result", "repo": "o/r", "id": id})).is_err());
    }
}

#[test]
fn only_start_asks_and_its_card_shows_the_whole_request() {
    let args = start(json!({
        "run": "cargo test", "serve": "python3 -m http.server", "url": "http://127.0.0.1:8000",
        "steps": [{"click": "Sign in"}], "on": ["ipad"],
    }));
    assert!(asks_owner(&args));
    assert!(!asks_owner(&json!({"action": "result"})));
    let card = describe(&args).unwrap();
    for word in [
        "o/r",
        "ipad",
        "cargo test",
        "http.server",
        "127.0.0.1",
        "Sign in",
    ] {
        assert!(card.contains(word), "{word}: {card}");
    }
}

#[tokio::test]
async fn start_is_refused_without_the_owners_yes() {
    let tool = DeviceRunTool::new(PathBuf::new(), vec!["o/r".into()]);
    let err = tool
        .execute(start(json!({"url": "https://example.com"})))
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), owner_attestation::REFUSED);
}

fn zipped(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn an_artifact_is_read_into_the_vault_and_nowhere_else() {
    let vault = tempfile::tempdir().unwrap();
    let zip = zipped(&[
        (
            "report.json",
            br#"{"ok": false, "error": "step 2 failed", "page_text": "Oops"}"#,
        ),
        ("run.log", b"built"),
        ("01-hello.png", b"\x89PNG fake"),
        ("02-more.png", b"\x89PNG fake"),
        ("../../escape.png", b"\x89PNG fake"),
        ("notes.txt", b"ignored"),
        ("03-not-a-picture.png", b"<html>"),
    ]);
    let out = unpack(&zip, vault.path(), "_media/device-runs/d/id", "iphone", 2).unwrap();
    assert_eq!(
        out.pictures,
        [
            "_media/device-runs/d/id/iphone-01-hello.png",
            "_media/device-runs/d/id/iphone-02-more.png",
        ]
    );
    // The third real picture found no room; its path was flattened and it was not written.
    assert_eq!(out.left_out, 1);
    assert!(!vault.path().join("escape.png").exists());
    let summary = out.summary("iphone");
    assert_eq!(summary["error"], "step 2 failed");
    assert_eq!(summary["page_text"], "Oops");
    assert_eq!(summary["log_tail"], "built");
}

#[tokio::test]
async fn ref_is_only_a_branch_or_tag_of_the_repository() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let found = ResponseTemplate::new(200).set_body_json(json!({"sha": "a".repeat(40)}));
    let none = ResponseTemplate::new(422).set_body_json(json!({"message": "No commit found"}));
    Mock::given(method("GET"))
        .and(path("/repos/o/r/commits/tags/v1"))
        .respond_with(found)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(none)
        .mount(&server)
        .await;
    let api = Api::new(&format!("{}/", server.uri()), "o/r", "t".into()).unwrap();

    assert_eq!(own_commit(&api, "v1").await.unwrap()["sha"], "a".repeat(40));
    // A fork's commit id is only ever asked for as a branch or tag name, so it is not found.
    let fork = "b".repeat(40);
    assert!(own_commit(&api, &fork).await.is_err());
    let asked = server.received_requests().await.unwrap();
    assert!(asked.iter().all(
        |r| r.url.path().contains("/commits/heads/") || r.url.path().contains("/commits/tags/")
    ));
}
