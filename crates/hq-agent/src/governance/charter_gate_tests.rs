//! A charter at the gate (`charter_cover.rs`, `docs/security/CHARTERS.md`): what it lets run with no
//! card, and what still asks. Real `ToolGuardian` and `OwnerApproval` over an in-memory database;
//! each tool is an echo, so a call that ran comes back as its own arguments and a call that asked
//! comes back as the waiting note.

use super::*;
use anyhow::Result;
use async_trait::async_trait;
use hq_core::charter::{Charter, Fields, Scope};
use hq_core::types::ToolResult;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

const SCOPE: &str = "web:t1";
const ASKED: &str = "Waiting for the owner";

struct Echo(&'static str);

#[async_trait]
impl AgentTool for Echo {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> &str {
        "echo"
    }
    fn parameters(&self) -> Value {
        Value::Object(Default::default())
    }
    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        Ok(crate::coding::text_result(args.to_string()))
    }
}

struct Chat {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: Arc<hq_db::Database>,
    guardian: ToolGuardian,
}

impl Chat {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("hq-charter-gate")
            .tempdir_in(env!("CARGO_MANIFEST_DIR"))
            .unwrap();
        let root = dir.path().canonicalize().unwrap().join("app");
        std::fs::create_dir_all(root.join("src")).unwrap();
        let db = Arc::new(hq_db::Database::open_memory().unwrap());
        let mut guardian = ToolGuardian::new(
            vec![dir.path().canonicalize().unwrap()],
            SecurityProfile::Guarded,
            PermissionMode::Default,
        );
        guardian.set_owner_approval(Some(OwnerApproval::new(db.clone(), SCOPE)));
        Self {
            _dir: dir,
            root,
            db,
            guardian,
        }
    }

    fn charter(&self, hours: Option<i64>) -> hq_db::charters::Row {
        self.charter_at(hours, chrono::Utc::now().timestamp())
    }

    fn charter_at(&self, hours: Option<i64>, at: i64) -> hq_db::charters::Row {
        let c = Charter::from_fields(Fields {
            goal: "Build the launcher home screen",
            done: vec!["tests pass".into()],
            scope: Scope {
                hosts: vec!["laptop".into()],
                folders: vec![self.root.to_string_lossy().into_owned()],
                repos: vec!["acme/app".into()],
                tasks: vec!["HQ-1".into()],
            },
            time_limit_secs: hours.map(|h| h * 3600),
            ..Fields::default()
        })
        .unwrap();
        hq_db::charters::create(&self.db, SCOPE, &c, at).unwrap()
    }

    async fn call(&self, tool: &'static str, args: Value) -> String {
        let governed = self.guardian.govern(Box::new(Echo(tool)));
        governed.execute("1", args).await.unwrap().content[0]
            .text
            .clone()
    }

    fn log(&self, row: &hq_db::charters::Row) -> Vec<String> {
        hq_db::charters::log(&self.db, &row.id, 50)
            .unwrap()
            .into_iter()
            .map(|e| format!("{e:?}"))
            .collect()
    }
}

/// The call did not run: a tool is an echo, so a call that ran comes back as a JSON object. A merge
/// is also turned back before the ask when HQ has not read the pull request recently.
fn held_back(text: &str) -> bool {
    text.contains(ASKED) || !text.starts_with('{')
}

fn edit(path: &Path) -> Value {
    json!({"file_path": path, "content": "x"})
}

#[tokio::test]
async fn with_no_charter_an_edit_asks_as_it_always_did() {
    let chat = Chat::new();
    let text = chat
        .call("write_file", edit(&chat.root.join("src/a.rs")))
        .await;
    assert!(text.contains(ASKED), "{text}");
}

#[tokio::test]
async fn a_charter_lets_edits_inside_its_folder_run_and_nothing_outside_it() {
    let chat = Chat::new();
    let row = chat.charter(None);
    let inside = chat
        .call("write_file", edit(&chat.root.join("src/a.rs")))
        .await;
    assert!(
        inside.contains("a.rs") && !inside.contains(ASKED),
        "{inside}"
    );
    let outside = chat
        .call(
            "write_file",
            edit(&chat.root.parent().unwrap().join("other.rs")),
        )
        .await;
    assert!(
        outside.contains(ASKED),
        "a path outside the folder asks: {outside}"
    );
    let sibling = chat
        .call(
            "write_file",
            edit(&PathBuf::from(format!("{}-two/a.rs", chat.root.display()))),
        )
        .await;
    assert!(
        sibling.contains(ASKED),
        "a folder that only shares a prefix asks: {sibling}"
    );
    assert!(!chat.log(&row).is_empty(), "every decision is written down");
}

#[tokio::test]
async fn a_charter_for_one_chat_covers_nothing_in_another() {
    let chat = Chat::new();
    chat.charter(None);
    let mut other = ToolGuardian::new(
        vec![chat.root.clone()],
        SecurityProfile::Guarded,
        PermissionMode::Default,
    );
    other.set_owner_approval(Some(OwnerApproval::new(chat.db.clone(), "web:t2")));
    let governed = other.govern(Box::new(Echo("write_file")));
    let text = governed
        .execute("1", edit(&chat.root.join("src/a.rs")))
        .await
        .unwrap()
        .content[0]
        .text
        .clone();
    assert!(text.contains(ASKED), "{text}");
}

#[tokio::test]
async fn an_ended_charter_covers_nothing() {
    let chat = Chat::new();
    let row = chat.charter(None);
    let args = edit(&chat.root.join("src/a.rs"));
    assert!(!chat.call("write_file", args.clone()).await.contains(ASKED));
    hq_db::charters::end(
        &chat.db,
        &row.id,
        hq_core::charter::EndWhy::Stopped,
        chrono::Utc::now().timestamp(),
    )
    .unwrap();
    assert!(chat.call("write_file", args).await.contains(ASKED));
}

#[tokio::test]
async fn a_charter_past_its_time_covers_nothing() {
    let chat = Chat::new();
    // Made two hours ago with a one hour limit: it ended on its own.
    chat.charter_at(Some(1), chrono::Utc::now().timestamp() - 7200);
    let text = chat
        .call("write_file", edit(&chat.root.join("src/a.rs")))
        .await;
    assert!(text.contains(ASKED), "{text}");
}

#[tokio::test]
async fn text_from_outside_takes_the_files_back_to_a_card() {
    let chat = Chat::new();
    chat.charter(None);
    chat.guardian.taint().mark("web_fetch");
    let text = chat
        .call("write_file", edit(&chat.root.join("src/a.rs")))
        .await;
    assert!(text.contains(ASKED), "{text}");
}

/// The floor: a charter, and a grant answered "for this charter", cannot cover any of these.
#[tokio::test]
async fn the_floor_asks_with_a_charter_in_force() {
    let chat = Chat::new();
    let row = chat.charter(None);
    let calls: Vec<(&'static str, Value)> = vec![
        (
            "pr_merge",
            json!({"action": "merge", "prs": [{"pr": "acme/app#7", "sha": "0123456789abcdef0123456789abcdef01234567"}]}),
        ),
        (
            "config_edit",
            json!({"action": "set", "key": "x", "value": "1"}),
        ),
        ("model_switch", json!({"model": "expensive"})),
        ("host_update", json!({"action": "apply"})),
        ("helper_setup", json!({"action": "install"})),
        ("task_lifecycle_set", json!({"action": "set"})),
        ("job_card", json!({"action": "start"})),
        ("charter", json!({"action": "start", "goal": "x"})),
    ];
    for (tool, args) in &calls {
        // A grant for the tool is refused at the store, so the gate has none to read.
        let grant = hq_db::charters::add_grant(
            &chat.db,
            &row.id,
            tool,
            &json!({"action": args["action"].clone()}),
            chrono::Utc::now().timestamp(),
        );
        assert!(
            grant.is_err() || tool == &"model_switch",
            "{tool}: the store takes no grant for the floor"
        );
        let text = chat.call(tool, args.clone()).await;
        assert!(held_back(&text), "{tool} must still ask: {text}");
    }
}

#[tokio::test]
async fn merging_is_never_a_charter_class_even_with_the_pull_request_covered() {
    let chat = Chat::new();
    chat.charter(None);
    let merge = json!({"action": "merge", "prs": [{"pr": "acme/app#7", "sha": "0123456789abcdef0123456789abcdef01234567"}]});
    for _ in 0..2 {
        let text = chat.call("pr_merge", merge.clone()).await;
        assert!(held_back(&text), "{text}");
    }
}

#[tokio::test]
async fn a_grant_for_a_tool_no_class_names_covers_only_its_own_pattern() {
    let chat = Chat::new();
    let row = chat.charter(None);
    let now = chrono::Utc::now().timestamp();
    // `vault_write_note` is a tool no class names; the owner answered "for this charter" for one
    // folder of the vault.
    let args = json!({"path": "Notebooks/Projects/launcher/notes.md", "content": "x"});
    let asked_before = chat.call("vault_write_note", args.clone()).await;
    if !asked_before.contains(ASKED) {
        // This tool does not ask in this profile: nothing to cover.
        return;
    }
    hq_db::charters::add_grant(
        &chat.db,
        &row.id,
        "vault_write_note",
        &json!({"path": "Notebooks/Projects/launcher/notes.md"}),
        now,
    )
    .unwrap();
    assert!(!chat.call("vault_write_note", args).await.contains(ASKED));
    let other = json!({"path": "Notebooks/Personal/notes.md", "content": "x"});
    assert!(chat.call("vault_write_note", other).await.contains(ASKED));
}
