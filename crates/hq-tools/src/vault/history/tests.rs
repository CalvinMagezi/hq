use super::*;
use crate::provenance::{Recorder, Writer, locked_tool_write};

const NOTE: &str = "Notebooks/n.md";

struct Fx {
    db: Arc<Database>,
    vault: Arc<VaultClient>,
    dir: tempfile::TempDir,
}

impl Fx {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        Self {
            db: Arc::new(Database::open_memory().unwrap()),
            vault: Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap()),
            dir,
        }
    }

    /// The owner's tool or the web app wrote this text, so the write is recorded as the owner's.
    fn owner_writes(&self, body: &str) {
        std::fs::write(self.dir.path().join(NOTE), body).unwrap();
        Recorder::new(self.db.clone(), self.dir.path().to_path_buf())
            .record(NOTE, &Writer::owner());
    }

    /// An outside agent, proved as `actor`, writes through the tools' own seam.
    fn agent_writes(&self, actor: &str, trace: &str, body: &str) {
        let args = json!({ "_hq_actor": actor, "_hq_trace_id": trace });
        locked_tool_write(Some(&self.db), self.dir.path(), NOTE, &args, || {
            std::fs::write(self.dir.path().join(NOTE), body)?;
            Ok(())
        })
        .unwrap();
    }

    fn tool(&self) -> NoteHistoryTool {
        NoteHistoryTool::new(self.vault.clone(), self.db.clone())
    }
}

#[tokio::test]
async fn an_agents_edit_shows_who_when_the_trace_and_what_changed() {
    let fx = Fx::new();
    fx.owner_writes("one\ntwo\nthree\n");
    fx.agent_writes(
        "env:codex",
        "a".repeat(32).as_str(),
        "one\nTWO\nthree\nfour\n",
    );

    let list = fx.tool().execute(json!({ "path": NOTE })).await.unwrap();
    assert_eq!(list["count"], 2);
    let newest = &list["versions"][0];
    assert_eq!(newest["actor"], "env:codex");
    assert_eq!(newest["trace_id"], "a".repeat(32).as_str());
    assert_eq!(newest["is_current"], true);
    assert_eq!(newest["lines_added"], 2);
    assert_eq!(newest["lines_removed"], 1);
    assert_eq!(list["versions"][1]["source_kind"], "human");

    let one = fx
        .tool()
        .execute(json!({ "path": NOTE, "version": newest["id"].to_string(), "text": true }))
        .await
        .unwrap();
    let diff = one["diff"]["text"].as_str().unwrap();
    assert!(diff.contains("-two\n+TWO\n"), "{diff}");
    assert!(diff.contains("+four\n"), "{diff}");
    assert_eq!(one["text"], "one\nTWO\nthree\nfour\n");
    assert_eq!(one["previous"]["source_kind"], "human");
    assert_eq!(one["first_kept"], false);
}

#[tokio::test]
async fn text_an_agent_replaced_that_nobody_recorded_is_still_the_before() {
    let fx = Fx::new();
    // Written by hand in another editor: no tool saw it, so no version of it exists yet.
    std::fs::write(fx.dir.path().join(NOTE), "my own words\n").unwrap();
    fx.agent_writes("pr_gpt", &"b".repeat(32), "replaced\n");

    let list = fx.tool().execute(json!({ "path": NOTE })).await.unwrap();
    assert_eq!(list["count"], 2);
    assert_eq!(list["versions"][1]["actor"], "unknown");
    let diff = fx
        .tool()
        .execute(json!({ "path": NOTE, "version": list["versions"][0]["id"].to_string() }))
        .await
        .unwrap();
    assert_eq!(diff["diff"]["removed"], 1);
    assert_eq!(diff["diff"]["added"], 1);
}

#[tokio::test]
async fn the_first_kept_version_diffs_against_nothing() {
    let fx = Fx::new();
    fx.owner_writes("a\nb\n");
    let list = fx.tool().execute(json!({ "path": NOTE })).await.unwrap();
    let one = fx
        .tool()
        .execute(json!({ "path": NOTE, "version": list["versions"][0]["id"].to_string() }))
        .await
        .unwrap();
    assert_eq!(one["first_kept"], true);
    assert_eq!(one["diff"]["added"], 2);
}

#[tokio::test]
async fn an_unknown_version_and_a_bad_path_are_refused_in_words() {
    let fx = Fx::new();
    fx.owner_writes("x\n");
    let e = fx
        .tool()
        .execute(json!({ "path": NOTE, "version": "99999" }))
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("no kept version"), "{e}");
    assert!(
        fx.tool()
            .execute(json!({ "path": "../out.md" }))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_note_never_written_through_the_tools_has_no_versions() {
    let fx = Fx::new();
    let list = fx.tool().execute(json!({ "path": NOTE })).await.unwrap();
    assert_eq!(list["count"], 0);
    assert_eq!(list["exists"], false);
}

#[test]
fn the_tool_reads_and_never_writes() {
    let fx = Fx::new();
    assert!(fx.tool().is_read_only());
}
