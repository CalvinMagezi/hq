//! Two agents that read the same note cannot silently overwrite each other: a write that names the
//! version it read (`if_hash`) is refused, with nothing changed, once the note has moved on.

use std::sync::Arc;

use hq_tool_api::registry::HqTool;
use hq_tools::vault::{
    VaultAppendNoteTool, VaultPatchSectionTool, VaultReadTool, VaultWriteNoteTool,
};
use hq_vault::VaultClient;
use serde_json::{Value, json};

struct Fx {
    _dir: tempfile::TempDir,
    vault: Arc<VaultClient>,
}

fn fx() -> Fx {
    let dir = tempfile::TempDir::new().unwrap();
    let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
    Fx { _dir: dir, vault }
}

async fn write(fx: &Fx, content: &str, if_hash: Option<&str>) -> anyhow::Result<Value> {
    let mut args = json!({"path": "Notebooks/spec.md", "title": "Spec", "content": content});
    if let Some(h) = if_hash {
        args["if_hash"] = json!(h);
    }
    VaultWriteNoteTool::new(fx.vault.clone())
        .execute(args)
        .await
}

async fn read_hash(fx: &Fx) -> String {
    let read = VaultReadTool::new(fx.vault.clone())
        .execute(json!({"path": "Notebooks/spec.md"}))
        .await
        .unwrap();
    read["content_hash"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn the_second_writer_of_one_version_is_refused_and_the_first_write_stands() {
    let fx = fx();
    let first = write(&fx, "first draft", Some("none")).await.unwrap();
    let h1 = first["content_hash"].as_str().unwrap().to_string();
    assert_eq!(
        h1,
        read_hash(&fx).await,
        "a write and a read agree on the hash"
    );

    // Claude and Codex both read h1. Claude writes; Codex's write, still naming h1, is refused.
    let claude = write(&fx, "claude's edit", Some(&h1)).await.unwrap();
    let h2 = claude["content_hash"].as_str().unwrap().to_string();
    assert_ne!(h1, h2);
    let codex = write(&fx, "codex's edit", Some(&h1))
        .await
        .unwrap_err()
        .to_string();
    assert!(codex.contains("changed since you read it"), "{codex}");
    assert!(
        codex.contains(&h2),
        "the error carries the current hash: {codex}"
    );
    let read = VaultReadTool::new(fx.vault.clone())
        .execute(json!({"path": "Notebooks/spec.md"}))
        .await
        .unwrap();
    assert!(read["content"].as_str().unwrap().contains("claude's edit"));
    assert!(!read["content"].as_str().unwrap().contains("codex"));

    // After reading again and sending the new hash, Codex's merged write lands.
    write(&fx, "claude's edit, plus codex's", Some(&h2))
        .await
        .unwrap();
}

#[tokio::test]
async fn none_means_create_only_and_no_hash_keeps_today_behaviour() {
    let fx = fx();
    write(&fx, "one", Some("none")).await.unwrap();
    let again = write(&fx, "two", Some("none"))
        .await
        .unwrap_err()
        .to_string();
    assert!(again.contains("changed since you read it"), "{again}");
    // Without if_hash a write overwrites, as it always did.
    write(&fx, "three", None).await.unwrap();
}

#[tokio::test]
async fn a_patched_section_is_checked_the_same_way() {
    let fx = fx();
    let made = write(&fx, "## Plan\nold\n", Some("none")).await.unwrap();
    let h1 = made["content_hash"].as_str().unwrap().to_string();
    let tool = VaultPatchSectionTool::new(fx.vault.clone(), None);
    let patch = |hash: String| {
        tool.execute(json!({
            "path": "Notebooks/spec.md", "heading": "Plan", "content": "new", "if_hash": hash
        }))
    };
    let patched = patch(h1.clone()).await.unwrap();
    assert_ne!(patched["content_hash"], json!(h1));
    let stale = patch(h1).await.unwrap_err().to_string();
    assert!(stale.contains("changed since you read it"), "{stale}");
}

#[tokio::test]
async fn an_append_names_the_version_it_read_and_hands_back_the_new_one() {
    let fx = fx();
    let made = write(&fx, "line one\n", Some("none")).await.unwrap();
    let h1 = made["content_hash"].as_str().unwrap().to_string();
    let tool = VaultAppendNoteTool::new(fx.vault.clone(), None);
    let append = |text: &str, hash: &str| {
        tool.execute(json!({"path": "Notebooks/spec.md", "content": text, "if_hash": hash}))
    };
    let first = append("from claude", &h1).await.unwrap();
    assert_ne!(
        first["content_hash"],
        json!(h1),
        "the result carries the new hash"
    );
    // Codex read the same h1: its append is refused and nothing of it is written.
    let stale = append("from codex", &h1).await.unwrap_err().to_string();
    assert!(stale.contains("changed since you read it"), "{stale}");
    let read = VaultReadTool::new(fx.vault.clone())
        .execute(json!({"path": "Notebooks/spec.md"}))
        .await
        .unwrap();
    let body = read["content"].as_str().unwrap();
    assert!(
        body.contains("from claude") && !body.contains("from codex"),
        "{body}"
    );
    // Chaining the hash it was given, the next append lands.
    append(
        "from codex, after reading",
        first["content_hash"].as_str().unwrap(),
    )
    .await
    .unwrap();
}
