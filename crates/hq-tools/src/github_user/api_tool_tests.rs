use hq_db::Database;
use hq_lockbox::FileKey;
use tempfile::TempDir;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

const OWNER: &str = "test-owner";
const PASS: &str = "planted-pass-canary";

struct Rig {
    _dir: TempDir,
    server: MockServer,
    lockbox: Arc<Lockbox>,
    tool: GithubTool,
}

async fn rig(door: Door) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let lockbox = Arc::new(Lockbox::new(
        dir.path().join("lockbox"),
        Arc::new(FileKey(dir.path().join("key"))),
    ));
    let server = MockServer::start().await;
    let item = hq_lockbox::NewItem {
        name: account::ITEM.into(),
        label: format!("GitHub, {OWNER}"),
        kind: hq_lockbox::Kind::SignIn,
        origins: vec![server.uri()],
        send_as: hq_lockbox::SendAs::Bearer,
        on: true,
    };
    let secret = hq_lockbox::Secret::new()
        .with(hq_lockbox::field::ACCESS_TOKEN, PASS.to_string())
        .unwrap();
    lockbox.put(&item, &secret, false).unwrap();
    let tool = GithubTool::for_test(door, &format!("{}/", server.uri()), lockbox.clone());
    Rig {
        _dir: dir,
        server,
        lockbox,
        tool,
    }
}

#[test]
fn only_looking_runs_without_a_card() {
    let mine = |m: &str, p: &str| json!({"method": m, "path": format!("repos/{OWNER}/r/{p}")});
    for (m, p) in [("GET", "releases"), ("HEAD", "issues")] {
        assert!(!needs_owner(&mine(m, p)), "{m} {p}");
    }
    assert!(!needs_owner(
        &json!({"query": "query { viewer { login } }"})
    ));
    for (m, p) in [
        ("POST", "issues"),
        ("POST", "pulls"),
        ("PATCH", "issues/3"),
        ("POST", "issues/3/comments"),
        ("POST", "pulls/3/reviews"),
        ("POST", "actions/runs/9/rerun-failed-jobs"),
        ("PUT", "pulls/3/merge"),
        ("DELETE", "git/refs/heads/main"),
    ] {
        assert!(needs_owner(&mine(m, p)), "{m} {p}");
    }
    let new = json!({"method": "POST", "path": "user/repos", "body": {"private": true}});
    assert!(needs_owner(&new));
    assert!(needs_owner(&json!({"query": "mutation { a }"})));
    assert!(needs_owner(&json!({"path": "repos/o/r/../x"})));
}

#[test]
fn a_path_that_could_mean_something_else_is_refused() {
    for path in [
        "repos/o/r/../../x",
        "repos/o/r/%2e%2e/x",
        "repos//r",
        "repos/o/r#x",
        "repos/o/r\\x",
        "https://example.com/x",
        "graphql",
        "",
    ] {
        let call = Call::parse(&json!({"path": path}));
        assert!(call.is_err(), "{path}");
    }
    let call = Call::parse(&json!({"path": "/repos/o/r/pulls?state=open&per_page=5"})).unwrap();
    assert_eq!(call.path, "repos/o/r/pulls");
    assert_eq!(call.query, "state=open&per_page=5");
}

#[tokio::test]
async fn a_look_carries_the_pass_and_never_shows_it() {
    let r = rig(Door::Chat).await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .and(header("authorization", format!("Bearer {PASS}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "login": OWNER,
            "planted": PASS,
        })))
        .mount(&r.server)
        .await;
    let out = r.tool.execute(json!({"path": "user"})).await.unwrap();
    assert_eq!(out["login"], OWNER);
    assert!(!out.to_string().contains(PASS), "{out}");
}

#[tokio::test]
async fn even_a_private_issue_waits_for_the_owner() {
    let r = rig(Door::Chat).await;
    Mock::given(method("POST"))
        .and(path(format!("/repos/{OWNER}/r/issues")))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"number": 1})))
        .expect(1)
        .mount(&r.server)
        .await;
    let args = json!({
        "method": "POST",
        "path": format!("repos/{OWNER}/r/issues"),
        "body": {"title": "made up"},
    });
    assert!(r.tool.execute(args.clone()).await.is_err());
    assert!(r.server.received_requests().await.unwrap().is_empty());
    let mut approved = args;
    approved[owner_attestation::APPROVED_ARG] = json!(owner_attestation::attestation());
    assert_eq!(r.tool.execute(approved).await.unwrap()["number"], 1);
}

#[tokio::test]
async fn a_merge_waits_for_the_owner() {
    let r = rig(Door::Chat).await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"merged": true})))
        .expect(1)
        .mount(&r.server)
        .await;
    let args = json!({"method": "PUT", "path": format!("repos/{OWNER}/r/pulls/3/merge")});
    assert!(r.tool.execute(args.clone()).await.is_err());
    let mut approved = args;
    approved[owner_attestation::APPROVED_ARG] = json!(owner_attestation::attestation());
    assert_eq!(r.tool.execute(approved).await.unwrap()["merged"], true);
}

#[tokio::test]
async fn a_caller_from_outside_cannot_change_what_needs_a_card() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Database::open(&dir.path().join("vault.db")).unwrap());
    let r = rig(Door::Mcp(db)).await;
    let args = json!({"method": "DELETE", "path": format!("repos/{OWNER}/r")});
    let said = r.tool.execute(args).await.unwrap_err().to_string();
    assert!(said.contains("from here only looking runs"), "{said}");
    assert!(r.server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn without_a_connection_it_says_where_to_connect() {
    let r = rig(Door::Chat).await;
    r.lockbox.remove(account::ITEM).unwrap();
    let said = r.tool.execute(json!({"path": "user"})).await.unwrap_err();
    assert_eq!(said.to_string(), NOT_CONNECTED);
}

#[test]
fn a_card_shows_what_a_file_would_say() {
    let args = json!({
        "method": "PUT",
        "path": "repos/o/r/contents/run.yml",
        "body": {"message": "add it", "content": STANDARD.encode("run: made-up\n")},
    });
    let card = describe(&args).unwrap();
    assert!(card.contains("run: made-up"), "{card}");
}

#[test]
fn a_long_answer_is_made_short() {
    let person = json!({"login": "a", "id": 1, "type": "User", "avatar_url": "x"});
    let answer = json!({
        "user": person,
        "head": {"repo": {"full_name": "o/r", "forks_url": "x"}},
        "html_url": "https://example.com/1",
        "comments_url": "x",
        "node_id": "x",
        "body": null,
    });
    let short = shown(&answer.to_string(), PASS, false);
    assert_eq!(
        short,
        json!({"user": "a", "head": {"repo": "o/r"}, "html_url": "https://example.com/1"})
    );
    let long = shown(&"x".repeat(MAX_DIFF_CHARS + 1), PASS, true);
    assert!(long["note"].as_str().unwrap().starts_with("cut at"));
}
