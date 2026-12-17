use super::*;
use hq_core::handoff::State;

struct Fixture {
    dir: tempfile::TempDir,
    db: Arc<Database>,
    tool: HandoffTool,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Database::open_memory().unwrap());
    let tool = HandoffTool {
        db: db.clone(),
        vault_path: dir.path().to_path_buf(),
    };
    Fixture { dir, db, tool }
}

fn write(f: &Fixture, rel: &str, text: &str) {
    let path = f.dir.path().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(f: &Fixture, rel: &str) -> String {
    std::fs::read_to_string(f.dir.path().join(rel)).unwrap()
}

fn stage_args(extra: Value) -> Value {
    let mut base = json!({
        "action": "stage",
        "kind": "document",
        "title": "Q4 plan",
        "summary": "The plan is drafted. Check the budget table.",
        "note": "Notebooks/Staging/q4.md",
        "assumptions": ["Used UGX throughout", "Left out Airtel Money"],
    });
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

fn items(f: &Fixture) -> Vec<ValueItem> {
    hq_db::value_items::list_by_state(&f.db, hq_core::types::ValueState::Pending).unwrap()
}

fn handoff_of(f: &Fixture, id: &str) -> hq_db::handoffs::Handoff {
    f.db.with_conn(|c| Ok(handoffs::get(c, id)?.unwrap()))
        .unwrap()
}

#[tokio::test]
async fn staging_writes_the_block_the_row_and_one_owner_only_item() {
    let f = fixture();
    write(&f, "Notebooks/Staging/q4.md", "---\ntitle: Q4\n---\n# Q4\n");
    let out = f.tool.execute(stage_args(json!({}))).await.unwrap();
    assert_eq!(out["staged"], true);
    let h = handoff_of(&f, out["id"].as_str().unwrap());
    assert_eq!(h.state, State::Staged);
    assert_eq!(h.staged_by, "chat");
    assert!(!h.tainted);
    let note = read(&f, "Notebooks/Staging/q4.md");
    assert!(note.contains("> **Assumptions made**"));
    assert!(note.contains("> - Used UGX throughout"));
    assert!(note.starts_with("---\ntitle: Q4"));

    let items = items(&f);
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.source_task, handoff::SOURCE);
    assert_eq!(item.kind, ValueKind::Proposal);
    assert!(item.owner_only);
    assert_eq!(
        item.dedup_key.as_deref(),
        Some(format!("handoff:{}", h.id).as_str())
    );
    assert_eq!(
        item.artifact_path.as_deref(),
        Some("Notebooks/Staging/q4.md")
    );
    assert!(
        item.body
            .contains("Assumptions made:\n- Used UGX throughout")
    );
    assert!(item.body.contains("Approve marks this as reviewed"));
    assert_eq!(h.item_id.as_deref(), Some(item.id.as_str()));
    assert!(item.is_device_only(), "a draft never rides a push service");
}

#[tokio::test]
async fn the_runtime_not_the_model_says_who_staged_and_whether_it_was_tainted() {
    let f = fixture();
    write(&f, "Notebooks/Staging/q4.md", "# Q4\n");
    let out = f
        .tool
        .execute(stage_args(json!({
            "_hq_caller_session": "sess-1",
            "_hq_tainted_session": true,
            "tainted": false,
            "staged_by": "chat",
        })))
        .await
        .unwrap();
    let h = handoff_of(&f, out["id"].as_str().unwrap());
    assert_eq!(h.staged_by, "helper:sess-1");
    assert!(h.tainted);
    assert!(items(&f)[0].body.contains(handoff::TAINTED_LINE));
}

#[tokio::test]
async fn staging_again_under_a_key_replaces_the_older_card() {
    let f = fixture();
    write(&f, "Notebooks/Staging/q4.md", "# Q4\n");
    let first = f
        .tool
        .execute(stage_args(json!({"key": "q4"})))
        .await
        .unwrap();
    let second = f
        .tool
        .execute(stage_args(
            json!({"key": "q4", "assumptions": ["Only one now"]}),
        ))
        .await
        .unwrap();
    assert_eq!(second["replaced_older_version"], true);
    assert_eq!(
        handoff_of(&f, first["id"].as_str().unwrap()).state,
        State::Superseded
    );
    assert_eq!(items(&f).len(), 1, "one card per piece of work");
    let note = read(&f, "Notebooks/Staging/q4.md");
    assert_eq!(
        note.matches("hq:assumptions").count(),
        2,
        "open and close, once"
    );
    assert!(note.contains("Only one now"));
    assert!(!note.contains("Used UGX"));
}

#[tokio::test]
async fn paths_outside_the_filing_folder_are_refused() {
    let f = fixture();
    write(&f, "Notebooks/Staging/q4.md", "# Q4\n");
    write(&f, "_system/SOUL.md", "x");
    write(&f, "Notebooks/_private/n.md", "x");
    for bad in [
        json!({"note": "_system/SOUL.md"}),
        json!({"note": "Notebooks/_private/n.md"}),
        json!({"note": "../outside.md"}),
        json!({"note": "/etc/passwd"}),
        json!({"note": "Notebooks/Staging/q4.txt"}),
        json!({"target": "_system/IDENTITY.md"}),
        json!({"target": "Notebooks/../_system/x.md"}),
    ] {
        let err = f.tool.execute(stage_args(bad.clone())).await.unwrap_err();
        assert!(err.to_string().contains("Notebooks/"), "{bad}: {err}");
    }
    assert!(items(&f).is_empty());
}

#[tokio::test]
async fn target_and_replace_are_checked_against_what_exists() {
    let f = fixture();
    write(&f, "Notebooks/Staging/q4.md", "# Q4\n");
    write(&f, "Notebooks/Plans/q4.md", "# Old\n");
    let exists = f
        .tool
        .execute(stage_args(json!({"target": "Notebooks/Plans/q4.md"})))
        .await
        .unwrap_err();
    assert!(exists.to_string().contains("replace=true"));
    let missing = f
        .tool
        .execute(stage_args(
            json!({"target": "Notebooks/Plans/new.md", "replace": true}),
        ))
        .await
        .unwrap_err();
    assert!(missing.to_string().contains("no note at"));
    let no_target = f
        .tool
        .execute(stage_args(json!({"replace": true})))
        .await
        .unwrap_err();
    assert!(no_target.to_string().contains("replace needs a target"));
    let ok = f
        .tool
        .execute(stage_args(
            json!({"target": "Notebooks/Plans/q4.md", "replace": true}),
        ))
        .await
        .unwrap();
    let body = &items(&f)[0].body;
    assert!(body.contains("replaces Notebooks/Plans/q4.md"), "{ok}");
}

#[tokio::test]
async fn a_missing_note_and_oversized_words_are_refused() {
    let f = fixture();
    let none = f.tool.execute(stage_args(json!({}))).await.unwrap_err();
    assert!(none.to_string().contains("write it first"));
    write(&f, "Notebooks/Staging/q4.md", "# Q4\n");
    let long = "x".repeat(handoff::MAX_ASSUMPTION + 1);
    let err = f
        .tool
        .execute(stage_args(json!({"assumptions": [long]})))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("assumption"));
    let kind = f
        .tool
        .execute(stage_args(json!({"kind": "invoice"})))
        .await
        .unwrap_err();
    assert!(kind.to_string().contains("document, research or email"));
}

#[tokio::test]
async fn too_many_waiting_stops_a_flood_but_not_a_new_version() {
    let f = fixture();
    write(&f, "Notebooks/Staging/q4.md", "# Q4\n");
    for i in 0..MAX_STAGED {
        f.tool
            .execute(stage_args(json!({"key": format!("k{i}")})))
            .await
            .unwrap();
    }
    let over = f
        .tool
        .execute(stage_args(json!({"key": "new"})))
        .await
        .unwrap_err();
    assert!(over.to_string().contains("already wait"));
    f.tool
        .execute(stage_args(json!({"key": "k3"})))
        .await
        .unwrap();
    assert_eq!(items(&f).len() as i64, MAX_STAGED);
}

#[tokio::test]
async fn list_and_withdraw() {
    let f = fixture();
    write(&f, "Notebooks/Staging/q4.md", "# Q4\n");
    let out = f
        .tool
        .execute(stage_args(json!({"key": "q4", "project": "kitende"})))
        .await
        .unwrap();
    let id = out["id"].as_str().unwrap().to_string();
    let listed = f.tool.execute(json!({"action": "list"})).await.unwrap();
    assert_eq!(listed["waiting"][0]["id"], id.as_str());
    assert_eq!(listed["waiting"][0]["project"], "kitende");
    let gone = f
        .tool
        .execute(json!({"action": "withdraw", "id": id}))
        .await
        .unwrap();
    assert_eq!(gone["withdrawn"], true);
    assert!(items(&f).is_empty(), "the card is retired with it");
    let again = f
        .tool
        .execute(json!({"action": "withdraw", "id": id}))
        .await
        .unwrap();
    assert_eq!(again["withdrawn"], false);
}

fn email_args(extra: Value) -> Value {
    let mut base = json!({
        "action": "stage",
        "kind": "email",
        "title": "Reply to Amina about the quote",
        "summary": "Draft reply with the revised quote.",
        "to": ["amina@example.com"],
        "subject": "Revised quote",
        "body": "Hello Amina,\nThe revised quote is attached.\n",
        "assumptions": ["Used the 18% VAT figure from the profile"],
    });
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

#[tokio::test]
async fn an_email_shows_its_recipients_and_whole_body_and_stages_no_note() {
    let f = fixture();
    let out = f
        .tool
        .execute(email_args(json!({"cc": ["Bo@example.com"]})))
        .await
        .unwrap();
    let h = handoff_of(&f, out["id"].as_str().unwrap());
    assert_eq!(h.kind, Kind::Email);
    assert!(h.staged_path.is_none() && h.target_path.is_none());
    assert_eq!(h.payload["to"], json!(["amina@example.com"]));
    let item = items(&f).pop().unwrap();
    assert!(
        item.body
            .contains("To: amina@example.com\nCc: Bo@example.com\nSubject: Revised quote")
    );
    assert!(item.body.contains("The revised quote is attached."));
    assert!(item.body.contains("Assumptions made:"));
    assert!(item.body.contains("HQ does not send it"));
    assert!(item.owner_only);
    assert!(item.artifact_path.is_none());
}

#[tokio::test]
async fn an_email_that_could_add_a_recipient_or_header_is_refused() {
    let f = fixture();
    for bad in [
        json!({"to": ["a@example.com, b@example.com"]}),
        json!({"to": ["a@example.com\nBcc: x@example.com"]}),
        json!({"to": []}),
        json!({"subject": "hi\u{7}there"}),
        json!({"body": ""}),
        json!({"body": "x".repeat(hq_core::handoff::MAX_EMAIL_BODY + 1)}),
    ] {
        assert!(
            f.tool.execute(email_args(bad.clone())).await.is_err(),
            "{bad}"
        );
    }
    assert!(items(&f).is_empty());
}

#[tokio::test]
async fn staging_an_email_again_under_its_key_replaces_the_older_card() {
    let f = fixture();
    f.tool
        .execute(email_args(json!({"key": "amina"})))
        .await
        .unwrap();
    f.tool
        .execute(email_args(json!({"key": "amina", "body": "Shorter."})))
        .await
        .unwrap();
    assert_eq!(items(&f).len(), 1);
}

#[tokio::test]
async fn a_subject_with_line_breaks_is_folded_to_one_line() {
    let f = fixture();
    let out = f
        .tool
        .execute(email_args(json!({"subject": "Hi\r\nBcc: x@example.com"})))
        .await
        .unwrap();
    let h = handoff_of(&f, out["id"].as_str().unwrap());
    assert_eq!(h.payload["subject"], "Hi Bcc: x@example.com");
    let m = super::email::build_message(&h.payload).unwrap();
    let head = m.split("\r\n\r\n").next().unwrap();
    assert!(!head.lines().any(|l| l.starts_with("Bcc:")), "{head}");
}
