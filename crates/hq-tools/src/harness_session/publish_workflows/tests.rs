use super::*;
use crate::agent_host::scripted::ScriptedHost;
use crate::harness_session::publish::publish_for;
use hq_core::config::PublishConfig;
use std::os::unix::fs::PermissionsExt;

const SESSION: &str = "hs-flow";
const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const NEXT: &str = "fedcba9876543210fedcba9876543210fedcba98";
const DENIED: &str = r#"{"error":{"code":"refused","message":".github/workflows/ci.yml is never published: CI configuration runs with the repository's secrets"}}"#;

struct Fixture {
    dir: tempfile::TempDir,
    db: Arc<Database>,
}

fn answer(head: &str, url: Option<&str>) -> String {
    let url = url.map_or(String::new(), |u| {
        format!(r#","url":"{u}","existing":false"#)
    });
    format!(
        r#"{{"repo":"acme/widgets","branch":"hq/x","base":"main","files":2,"bytes":10,"commits":1,"head":"{head}","merge_base":"aaaa","workflows":[{{"path":".github/workflows/ci.yml","diff":"+on: push"}}]{url}}}"#
    )
}

/// A host that refuses the workflow file unless it is carried, then answers with the plan for a
/// check and the outcome for a push.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("denied.json"), DENIED).unwrap();
    let script = "#!/bin/sh\nd=\"$(dirname \"$0\")\"\necho \"$@\" >> \"$d/calls.log\"\n\
        if ! echo \"$*\" | grep -q 'workflows\":true'; then cat \"$d/denied.json\" >&2; exit 1; fi\n\
        if echo \"$*\" | grep -q 'check_only\":true'; then cat \"$d/plan.json\"; exit 0; fi\n\
        cat \"$d/real.json\"\n";
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let db = Arc::new(Database::open_memory().unwrap());
    db.with_conn(|c| {
        registry::insert(
            c,
            &registry::NewSession {
                id: SESSION,
                harness: "codex",
                label: "",
                cwd: "/t",
                mission_id: None,
                placement: registry::Placement {
                    host: "local",
                    agent_name: SESSION,
                    workspace_id: "w",
                    pane_id: "p",
                },
                purpose: None,
            },
        )?;
        hq_db::session_checkouts::record(
            c,
            &hq_db::session_checkouts::NewCheckout {
                session_id: SESSION,
                folder: "/t",
                worktree: Some("/h/HQ/worktrees/t/hs-flow"),
                repo: Some("/t"),
                branch: Some("hq/x"),
                detached: None,
                owns: &[],
                head: Some("abc"),
            },
        )
    })
    .unwrap();
    let f = Fixture { dir, db };
    f.at(HEAD);
    f
}

impl Fixture {
    /// The branch now sits at `head`.
    fn at(&self, head: &str) {
        let url = "https://example.com/acme/widgets/pull/7";
        std::fs::write(self.dir.path().join("plan.json"), answer(head, None)).unwrap();
        std::fs::write(self.dir.path().join("real.json"), answer(head, Some(url))).unwrap();
    }

    fn host(&self) -> Host {
        Arc::new(
            ScriptedHost::new(self.dir.path().join("scripted-host")).without_binary_preflight(),
        )
    }

    async fn publish(&self) -> Result<Value> {
        let host = self.host();
        publish_for(
            &self.db,
            &PublishConfig::default(),
            SESSION,
            ("Add CI", "Because."),
            |_| Ok(host),
        )
        .await
    }

    async fn sweep(&self) {
        apply_with(&self.db, &PublishConfig::default(), |_| Ok(self.host()))
            .await
            .unwrap();
    }

    fn pushes(&self) -> usize {
        std::fs::read_to_string(self.dir.path().join("calls.log"))
            .unwrap_or_default()
            .split("worktree publish")
            .filter(|call| call.contains("check_only\":false"))
            .count()
    }

    fn cards(&self) -> Vec<(String, Value)> {
        owner_approvals::waiting_calls(&self.db, KEY_PREFIX, PUBLISH_WORKFLOWS_CALL).unwrap()
    }
}

#[tokio::test]
async fn a_workflow_change_waits_on_one_card_that_shows_it() {
    let f = fixture();
    let said = f.publish().await.unwrap();
    assert_eq!(said["status"], "pending_owner_approval");
    assert_eq!(
        f.publish().await.unwrap()["status"],
        "pending_owner_approval"
    );
    f.sweep().await;
    assert_eq!(f.pushes(), 0, "nothing goes up without a yes");
    let cards = f.cards();
    assert_eq!(cards.len(), 1);
    let args = &cards[0].1;
    assert_eq!(args["commit"], HEAD);
    assert_eq!(args["changes"][0]["patch"], "+on: push");
}

#[tokio::test]
async fn a_yes_pushes_that_commit_without_being_asked_again_and_only_once() {
    let f = fixture();
    f.publish().await.unwrap();
    let id = f.cards()[0].0.clone();
    assert!(value_items::approve_by_id(&f.db, &id).unwrap());
    f.sweep().await;
    assert_eq!(f.pushes(), 1);
    f.sweep().await;
    assert_eq!(f.pushes(), 1, "the yes is spent");
    // The same commit asked for again is already up: no second card.
    assert_eq!(f.publish().await.unwrap()["status"], "published");
    assert!(f.cards().is_empty());
}

#[tokio::test]
async fn a_new_commit_needs_a_new_yes() {
    let f = fixture();
    f.publish().await.unwrap();
    let old = f.cards()[0].0.clone();
    f.at(NEXT);
    assert_eq!(
        f.publish().await.unwrap()["status"],
        "pending_owner_approval"
    );
    let cards = f.cards();
    assert_eq!(cards.len(), 1, "the card for the old commit is withdrawn");
    assert_ne!(cards[0].0, old);
    assert_eq!(cards[0].1["commit"], NEXT);

    // A yes for one commit never pushes a later one.
    assert!(value_items::approve_by_id(&f.db, &cards[0].0).unwrap());
    f.at(HEAD);
    f.sweep().await;
    assert_eq!(f.pushes(), 0);
    assert_eq!(f.cards()[0].1["commit"], HEAD);
}

#[tokio::test]
async fn a_no_is_not_asked_again() {
    let f = fixture();
    f.publish().await.unwrap();
    let id = f.cards()[0].0.clone();
    assert!(value_items::dismiss_by_id(&f.db, &id).unwrap());
    let said = f.publish().await.unwrap_err().to_string();
    assert!(said.contains("declined pushing"), "{said}");
    f.sweep().await;
    assert_eq!(f.pushes(), 0);
}
