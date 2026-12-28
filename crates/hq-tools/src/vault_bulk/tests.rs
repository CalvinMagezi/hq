use super::*;

struct Fixture {
    dir: tempfile::TempDir,
    db: Arc<Database>,
    tool: Box<dyn HqTool>,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Database::open_memory().unwrap());
    let tool = create_vault_bulk_tools(dir.path(), Some(db.clone())).remove(0);
    Fixture { dir, db, tool }
}

impl Fixture {
    fn write(&self, path: &str, body: &str) {
        let full = self.dir.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, body).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(path)).unwrap()
    }

    fn has(&self, path: &str) -> bool {
        self.dir.path().join(path).is_file()
    }

    async fn run(&self, args: Value) -> Result<Value> {
        self.tool.execute(args).await
    }

    /// Applies what `preview` returned, with any extra arguments the preview carried.
    async fn apply(&self, preview: &Value, mut extra: Value) -> Result<Value> {
        extra["step"] = json!("apply");
        extra["plan_id"] = preview["plan_id"].clone();
        extra["plan_hash"] = preview["plan_hash"].clone();
        self.run(extra).await
    }

    async fn undo(&self, preview: &Value) -> Result<Value> {
        self.run(json!({ "step": "undo", "plan_id": preview["plan_id"] }))
            .await
    }
}

#[tokio::test]
async fn one_confirm_trashes_a_folder_and_one_undo_brings_it_back() {
    let f = fixture();
    for i in 0..40 {
        f.write(&format!("Notebooks/Inbox/n{i}.md"), &format!("note {i}\n"));
    }
    let preview = f
        .run(json!({ "step": "preview", "action": "trash", "folder": "Notebooks/Inbox" }))
        .await
        .unwrap();
    assert_eq!(preview["count"], 40);
    assert!(f.has("Notebooks/Inbox/n0.md"), "a preview changes nothing");

    let applied = f.apply(&preview, json!({})).await.unwrap();
    assert_eq!(applied["changed"], 40, "{applied}");
    assert!(!f.has("Notebooks/Inbox/n0.md"));
    let again = f.apply(&preview, json!({})).await.unwrap_err();
    assert!(again.to_string().contains("run once"), "{again}");

    // One ledger row per note, all found by one batch id.
    let id = preview["plan_id"].as_str().unwrap();
    let rows: i64 =
        f.db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM hq_ledger WHERE batch_id = ?1 AND subject_kind = 'note'",
                [id],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(rows, 40);

    let undone = f.undo(&preview).await.unwrap();
    assert_eq!(undone["undone"], 40, "{undone}");
    assert_eq!(f.read("Notebooks/Inbox/n39.md"), "note 39\n");
    assert!(f.undo(&preview).await.is_err(), "one undo per batch");
}

#[tokio::test]
async fn a_note_edited_since_the_preview_is_skipped_not_the_batch() {
    let f = fixture();
    f.write("Notebooks/a.md", "a\n");
    f.write("Notebooks/b.md", "b\n");
    let preview = f
        .run(json!({
            "step": "preview", "action": "trash",
            "paths": ["Notebooks/a.md", "Notebooks/b.md", "Notebooks/missing.md"],
        }))
        .await
        .unwrap();
    assert_eq!(preview["count"], 2);
    assert_eq!(preview["skipped_total"], 1);
    f.write("Notebooks/b.md", "b, edited\n");

    let applied = f.apply(&preview, json!({})).await.unwrap();
    assert_eq!(applied["changed"], 1);
    assert_eq!(applied["skipped"][0]["path"], "Notebooks/b.md");
    assert_eq!(f.read("Notebooks/b.md"), "b, edited\n");
}

#[tokio::test]
async fn archive_moves_notes_keeps_links_and_undo_moves_them_back() {
    let f = fixture();
    f.write("Notebooks/Inbox/one.md", "see [[two]]\n");
    f.write("Notebooks/Inbox/two.md", "two\n");
    f.write("Notebooks/index.md", "[[Notebooks/Inbox/one]]\n");
    let preview = f
        .run(json!({ "step": "preview", "action": "archive", "folder": "Notebooks/Inbox" }))
        .await
        .unwrap();
    let applied = f
        .apply(&preview, json!({ "action": "archive" }))
        .await
        .unwrap();
    assert_eq!(applied["changed"], 2, "{applied}");
    assert!(f.has("Notebooks/Archive/one.md"));
    assert!(f.read("Notebooks/index.md").contains("Archive/one"));

    let undone = f.undo(&preview).await.unwrap();
    assert_eq!(undone["undone"], 2, "{undone}");
    assert!(f.has("Notebooks/Inbox/one.md"));
    assert!(f.read("Notebooks/index.md").contains("Inbox/one"));
}

#[tokio::test]
async fn tags_and_front_matter_change_in_bulk_and_undo_to_the_exact_text() {
    let f = fixture();
    let before = "---\ntitle: One\ntags:\n  - old\n---\n\nbody\n";
    f.write("Notebooks/one.md", before);
    f.write("Notebooks/plain.md", "no front matter\n");
    let preview = f
        .run(json!({
            "step": "preview", "action": "tag", "folder": "Notebooks",
            "add_tags": ["new"], "remove_tags": ["old"],
        }))
        .await
        .unwrap();
    assert_eq!(f.apply(&preview, json!({})).await.unwrap()["changed"], 2);
    assert_eq!(tags_of(&f.read("Notebooks/one.md")), ["new"]);
    assert_eq!(f.undo(&preview).await.unwrap()["undone"], 2);
    assert_eq!(f.read("Notebooks/one.md"), before);
    assert_eq!(f.read("Notebooks/plain.md"), "no front matter\n");

    let preview = f
        .run(json!({
            "step": "preview", "action": "frontmatter", "paths": ["Notebooks/one.md"],
            "set": { "status": "done" },
        }))
        .await
        .unwrap();
    f.apply(&preview, json!({})).await.unwrap();
    assert!(f.read("Notebooks/one.md").contains("status: done"));
    // Edited after the batch: undo leaves it alone.
    f.write("Notebooks/one.md", "rewritten by hand\n");
    let undone = f.undo(&preview).await.unwrap();
    assert_eq!(undone["undone"], 0);
    assert_eq!(f.read("Notebooks/one.md"), "rewritten by hand\n");
}

#[tokio::test]
async fn trashed_notes_are_restored_in_bulk() {
    let f = fixture();
    f.write("Notebooks/a.md", "a\n");
    let trash = f
        .run(json!({ "step": "preview", "action": "trash", "paths": ["Notebooks/a.md"] }))
        .await
        .unwrap();
    f.apply(&trash, json!({})).await.unwrap();
    let day = std::fs::read_dir(f.dir.path().join("_trash"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name()
        .to_string_lossy()
        .into_owned();
    let restore = f
        .run(json!({
            "step": "preview", "action": "restore",
            "paths": [format!("_trash/{day}/Notebooks/a.md")],
        }))
        .await
        .unwrap();
    assert_eq!(f.apply(&restore, json!({})).await.unwrap()["changed"], 1);
    assert!(f.has("Notebooks/a.md"));
}

#[tokio::test]
async fn an_agent_key_stays_out_of_the_owners_and_hqs_folders() {
    let f = fixture();
    f.write("Notebooks/People/sam.md", "sam\n");
    f.write("Notebooks/ok.md", "ok\n");
    f.write("_system/SOUL.md", "soul\n");
    let agent = json!({
        "step": "preview", "action": "trash",
        "paths": ["Notebooks/People/sam.md", "_system/SOUL.md", "Notebooks/ok.md"],
        "_hq_owner_folders_read_only": true, "_hq_actor": "pr_codex",
    });
    let preview = f.run(agent).await.unwrap();
    assert_eq!(preview["count"], 1, "{preview}");
    assert_eq!(preview["skipped_total"], 2);

    // A selector reaches no further than named paths do.
    let err = f
        .run(json!({
            "step": "preview", "action": "trash", "folder": "Notebooks/People",
            "_hq_owner_folders_read_only": true,
        }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("nothing to trash"), "{err}");

    // The owner cannot apply the agent's plan by mistake, and the agent cannot borrow one of
    // the owner's.
    let err = f.apply(&preview, json!({})).await.unwrap_err();
    assert!(err.to_string().contains("someone else"), "{err}");
    let applied = f
        .apply(
            &preview,
            json!({ "_hq_owner_folders_read_only": true, "_hq_actor": "pr_codex" }),
        )
        .await
        .unwrap();
    assert_eq!(applied["changed"], 1);
    assert_eq!(
        f.undo(&preview).await.unwrap()["undone"],
        1,
        "the owner can undo it"
    );
}

#[tokio::test]
async fn a_plan_is_applied_only_as_previewed_and_helpers_are_refused() {
    let f = fixture();
    f.write("Notebooks/a.md", "a\n");
    let preview = f
        .run(json!({ "step": "preview", "action": "trash", "paths": ["Notebooks/a.md"] }))
        .await
        .unwrap();
    let mut wrong = preview.clone();
    wrong["plan_hash"] = json!("0000");
    assert!(f.apply(&wrong, json!({})).await.is_err());
    assert!(
        f.apply(&preview, json!({ "action": "move" }))
            .await
            .is_err()
    );
    assert!(f.has("Notebooks/a.md"));

    let helper = f
        .run(json!({
            "step": "preview", "action": "trash", "paths": ["Notebooks/a.md"],
            "_hq_caller_session": "hs-1",
        }))
        .await;
    assert!(helper.is_err());
    let pin = f
        .run(json!({
            "step": "preview", "action": "frontmatter", "paths": ["Notebooks/a.md"],
            "set": { "pinned": true },
        }))
        .await;
    assert!(pin.is_err());
}

#[tokio::test]
async fn a_writer_the_tagger_lost_comes_back_only_where_a_version_proves_it() {
    let f = fixture();
    let written = "---\ntitle: Pump\n---\nbody\n";
    let tagged = "---\ntitle: Pump\ntags:\n  - solar\n---\nbody\n";
    let by_agent = hq_db::provenance::SourceKind::Agent;
    let record = |path: &str| {
        let who = hq_db::provenance::Attribution {
            actor_id: Some("scout"),
            source_kind: Some(by_agent),
            ..Default::default()
        };
        f.db.with_conn(|c| hq_db::note_versions::record(c, path, written, &who, None))
            .unwrap();
    };
    for path in ["Notebooks/tagged.md", "Notebooks/edited.md"] {
        record(path);
    }
    f.write("Notebooks/tagged.md", tagged);
    f.write(
        "Notebooks/edited.md",
        &tagged.replace("body", "another body"),
    );
    let writer = |path: &str, raw: &str| {
        let hash = hq_db::search::content_hash(raw);
        f.db.with_conn(|c| hq_db::provenance::current(c, path, &hash))
            .unwrap()
            .map(|p| p.actor_id)
    };

    let preview = f
        .run(json!({ "step": "preview", "action": "authors" }))
        .await
        .unwrap();
    assert_eq!(preview["count"], 1, "{preview}");
    assert_eq!(preview["notes"][0], "Notebooks/tagged.md <- scout");
    assert_eq!(writer("Notebooks/tagged.md", tagged), None);

    // The plan alone is not enough: the owner is asked by the action named on the call.
    assert!(f.apply(&preview, json!({})).await.is_err());
    let applied = f
        .apply(&preview, json!({ "action": "authors" }))
        .await
        .unwrap();
    assert_eq!(applied["changed"], 1, "{applied}");
    assert_eq!(f.read("Notebooks/tagged.md"), tagged, "no text changes");
    assert_eq!(
        writer("Notebooks/tagged.md", tagged).as_deref(),
        Some("scout")
    );

    f.undo(&preview).await.unwrap();
    assert_eq!(writer("Notebooks/tagged.md", tagged), None);
}

#[tokio::test]
async fn annotate_adds_only_what_a_note_lacks_and_undo_takes_it_back() {
    let f = fixture();
    let plain = "# Pump\n\nIt runs off the panel.\n";
    let kept = "---\nsummary: already said\n---\n# Shed\n\nStatus: built (2026-01-02)\n";
    f.write("Notebooks/pump.md", plain);
    f.write("Notebooks/shed.md", kept);

    let wanted = f
        .run(json!({ "step": "preview", "action": "annotate" }))
        .await
        .unwrap();
    assert_eq!(wanted["count"], 2, "{wanted}");

    f.write(
        "Notebooks/drafts.md",
        "```yaml\n- path: Notebooks/pump.md\n  summary: How the pump is powered\n  answers:\n    - What powers the pump?\n  status: running (2026-01-03)\n- path: Notebooks/shed.md\n  summary: new words\n  status: gone (2026-01-03)\n- path: Notebooks/none.md\n  summary: nothing\n```\n",
    );
    let preview = f
        .run(json!({ "step": "preview", "action": "annotate", "from": ["Notebooks/drafts.md"] }))
        .await
        .unwrap();
    assert_eq!(preview["count"], 1, "{preview}");
    assert_eq!(preview["skipped"].as_array().unwrap().len(), 2, "{preview}");
    assert_eq!(f.read("Notebooks/pump.md"), plain);

    assert!(f.apply(&preview, json!({})).await.is_err());
    let applied = f
        .apply(&preview, json!({ "action": "annotate" }))
        .await
        .unwrap();
    assert_eq!(applied["changed"], 1, "{applied}");
    let now = f.read("Notebooks/pump.md");
    assert!(now.contains("summary: How the pump is powered"), "{now}");
    assert!(now.contains("What powers the pump?"), "{now}");
    assert!(
        now.ends_with("---\n\n# Pump\n\nStatus: running (2026-01-03)\n\nIt runs off the panel.\n"),
        "{now}"
    );
    assert_eq!(f.read("Notebooks/shed.md"), kept);

    f.undo(&preview).await.unwrap();
    assert_eq!(f.read("Notebooks/pump.md"), plain);
}

#[tokio::test]
async fn annotate_keeps_every_byte_of_the_front_matter_it_adds_to() {
    let f = fixture();
    let before = "---\n# keep me\ntags: [a, b]\ntitle:  \"Pump\"\n---\nbody without a heading";
    f.write("Notebooks/pump.md", before);
    f.write(
        "Notebooks/drafts.md",
        "```yaml\n- path: Notebooks/pump.md\n  summary: 'Power: the panel'\n```\n",
    );
    let preview = f
        .run(json!({ "step": "preview", "action": "annotate", "from": ["Notebooks/drafts.md"] }))
        .await
        .unwrap();
    f.apply(&preview, json!({ "action": "annotate" }))
        .await
        .unwrap();
    assert_eq!(
        f.read("Notebooks/pump.md"),
        before.replace("\n---\nbody", "\nsummary: 'Power: the panel'\n---\nbody")
    );
}
