use super::super::tests::{NARROW, Rig, ok, rig};
use super::*;
use wiremock::matchers::{body_string_contains, method, path, query_param_contains};
use wiremock::{Mock, ResponseTemplate};

const NOTE: &str = "Notebooks/Projects/Northwind/Pump offer.md";
const DOC: &str = "application/vnd.google-apps.document";

/// Stands in for `office_export`: a file with the format's name in it.
struct Export(PathBuf);

#[async_trait]
impl HqTool for Export {
    fn name(&self) -> &str {
        "office_export"
    }
    fn description(&self) -> &str {
        ""
    }
    fn parameters(&self) -> Value {
        json!({})
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let rel = format!("Exports/offer.{}", arg_str(&args, "format"));
        std::fs::create_dir_all(self.0.join("Exports"))?;
        std::fs::write(self.0.join(&rel), format!("made as {}", args["format"]))?;
        Ok(json!({"files": [{"path": rel}], "checked": true}))
    }
}

struct Saving {
    rig: Rig,
    tool: DriveSaveTool,
}

/// A note with `front` in its frontmatter, and a sign-in called `name`.
async fn saving(name: &str, scopes: &str, front: &str) -> Saving {
    let rig = rig(name, scopes).await;
    let vault = rig.tool.vault.clone();
    let abs = vault.join(NOTE);
    std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
    std::fs::write(
        abs,
        format!("---\nsuite_kind: doc\n{front}---\n\n# Offer\n"),
    )
    .unwrap();
    let tool = DriveSaveTool::new(vault.clone(), Box::new(Export(vault)));
    Saving { rig, tool }
}

impl Saving {
    async fn save(&self, more: Value) -> Result<Value> {
        let mut args = json!({"path": NOTE});
        for (k, v) in more.as_object().unwrap() {
            args[k] = v.clone();
        }
        let r = &self.rig;
        self.tool
            .save_with(
                &args,
                shared_files(&args),
                &r.lockbox,
                &r.service,
                &r.server.uri(),
            )
            .await
    }
    fn front(&self, key: &str) -> Option<String> {
        front(&self.tool.vault, NOTE).unwrap().get(key).cloned()
    }
    /// What is there at Google under `id`.
    async fn has(&self, id: &str, kind: &str, changed: &str, shared: bool) {
        let file = json!({"id": id, "name": format!("Offer {id}"), "mimeType": kind,
            "modifiedTime": changed, "shared": shared, "trashed": false});
        Mock::given(method("GET"))
            .and(path(format!("/drive/v3/files/{id}")))
            .respond_with(ok(file))
            .mount(&self.rig.server)
            .await;
    }
    async fn takes_a_new_version(&self, id: &str, kind: &str, times: u64) {
        let saved = json!({"id": id, "mimeType": kind, "modifiedTime": "2026-05-02T09:00:00Z",
            "webViewLink": format!("https://docs.example.com/{id}")});
        self.rig
            .answers(
                "PATCH",
                &format!("/upload/drive/v3/files/{id}"),
                times,
                ok(saved),
            )
            .await;
    }
    async fn creates(&self, marked: &str, at: &str, answer: Value) {
        Mock::given(method("POST"))
            .and(path(at))
            .and(body_string_contains(marked))
            .respond_with(ok(answer))
            .expect(1)
            .mount(&self.rig.server)
            .await;
    }
    async fn lists(&self, name: &str, files: Value) {
        Mock::given(method("GET"))
            .and(path("/drive/v3/files"))
            .and(query_param_contains("q", name))
            .respond_with(ok(json!({"files": files})))
            .mount(&self.rig.server)
            .await;
    }
    async fn changes_sent(&self) -> usize {
        let all = self.rig.server.received_requests().await.unwrap();
        all.iter().filter(|r| r.method.as_str() != "GET").count()
    }
}

const SAVED: &str = "drive_id: d1\ndrive_pdf_id: p1\ndrive_link: https://docs.example.com/d1\ndrive_saved: '2026-05-01T09:00:00Z'\n";

#[tokio::test]
async fn a_first_save_makes_the_folders_and_both_files_and_keeps_their_ids() {
    let s = saving("save-first", NARROW, "").await;
    let folders = "/drive/v3/files";
    // The owner's own folder of that name is not HQ's.
    s.lists(
        TOP_FOLDER,
        json!([{"id": "own", "name": TOP_FOLDER, "shared": false}]),
    )
    .await;
    s.lists("Northwind", json!([])).await;
    s.creates("HQ documents", folders, json!({"id": "top"}))
        .await;
    s.creates("Northwind", folders, json!({"id": "nw"})).await;
    s.has("top", FOLDER_KIND, "2026-05-01T09:00:00Z", false)
        .await;
    s.has("nw", FOLDER_KIND, "2026-05-01T09:00:00Z", false)
        .await;
    let upload = "/upload/drive/v3/files";
    s.creates(
        "made as \"docx\"",
        upload,
        json!({"id": "d1", "mimeType": DOC, "modifiedTime": "2026-05-01T09:00:00Z",
            "webViewLink": "https://docs.example.com/d1"}),
    )
    .await;
    s.creates(
        "made as \"pdf\"",
        upload,
        json!({"id": "p1", "mimeType": "application/pdf", "webViewLink": "https://docs.example.com/p1"}),
    )
    .await;

    // The note passed its check, and saving it does not undo that.
    let abs = s.tool.vault.join(NOTE);
    let text = std::fs::read_to_string(&abs).unwrap();
    let receipt = office_qa::Receipt {
        note: NOTE.into(),
        hash: office_qa::content_hash(&text),
        verdict: office_qa::PASS.into(),
        issues: 0,
        pictures_shown: 0,
        checked_at: String::new(),
    };
    office_qa::write(&s.tool.vault, &receipt).unwrap();

    let out = s.save(json!({})).await.unwrap();
    assert_eq!(out["link"], "https://docs.example.com/d1", "{out}");
    assert_eq!(out["pdf_link"], "https://docs.example.com/p1");
    assert_eq!(out["folder"], "HQ documents, Northwind");
    assert_eq!(out["who_can_open"], "only the owner");
    assert_eq!(out["updated"], false);
    assert_eq!(s.front("drive_id").as_deref(), Some("d1"));
    assert_eq!(s.front("drive_pdf_id").as_deref(), Some("p1"));
    assert_eq!(
        s.front("drive_saved").as_deref(),
        Some("2026-05-01T09:00:00Z")
    );
    assert!(office_qa::unchecked(&s.tool.vault, [NOTE]).is_empty());
    assert!(!s.tool.vault.join("Exports/offer.pdf").exists());

    let sent = s.rig.server.received_requests().await.unwrap();
    let doc = sent
        .iter()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .find(|b| b.contains("made as \"docx\""))
        .unwrap();
    assert!(doc.contains(DOC) && doc.contains("\"nw\""), "{doc}");
    assert!(doc.contains("\"name\":\"Pump offer\""), "{doc}");
}

#[tokio::test]
async fn saving_again_updates_the_same_files() {
    let s = saving("save-again", NARROW, SAVED).await;
    // Google finished setting the file up a few seconds after it answered.
    s.has("d1", DOC, "2026-05-01T09:00:20Z", false).await;
    s.has("p1", "application/pdf", "2026-05-01T09:00:03Z", false)
        .await;
    s.takes_a_new_version("d1", DOC, 1).await;
    s.takes_a_new_version("p1", "application/pdf", 1).await;
    let out = s.save(json!({})).await.unwrap();
    assert_eq!(
        (&out["updated"], &out["link"]),
        (&json!(true), &json!("https://docs.example.com/d1"))
    );
    assert_eq!(
        s.front("drive_saved").as_deref(),
        Some("2026-05-02T09:00:00Z")
    );
    assert_eq!(s.changes_sent().await, 2);
}

#[tokio::test]
async fn what_somebody_wrote_in_google_is_not_written_over_unasked() {
    let s = saving("save-edited", NARROW, SAVED).await;
    s.has("d1", DOC, "2026-05-01T15:30:00Z", false).await;
    s.has("p1", "application/pdf", "2026-05-01T09:00:03Z", false)
        .await;
    s.takes_a_new_version("d1", DOC, 1).await;
    s.takes_a_new_version("p1", "application/pdf", 1).await;
    let e = s.save(json!({})).await.unwrap_err().to_string();
    assert!(
        e.contains("1 May at 15:30") && e.contains("replace_edits"),
        "{e}"
    );
    assert_eq!(s.changes_sent().await, 0);
    s.save(json!({"replace_edits": true})).await.unwrap();
}

#[tokio::test]
async fn a_file_others_can_open_waits_for_the_owner_and_one_yes_covers_only_what_it_named() {
    let s = saving("save-shared", NARROW, SAVED).await;
    s.has("d1", DOC, "2026-05-01T09:00:00Z", true).await;
    s.has("p1", "application/pdf", "2026-05-01T09:00:00Z", true)
        .await;
    s.takes_a_new_version("d1", DOC, 1).await;
    s.takes_a_new_version("p1", "application/pdf", 1).await;
    let e = s.save(json!({})).await.unwrap_err().to_string();
    assert!(e.contains(r#"`shared_files`: ["d1","p1"]"#), "{e}");
    let one = json!({"shared_files": ["d1"]});
    assert!(s.save(one).await.is_err());
    assert_eq!(s.changes_sent().await, 0);

    let both = json!({"path": NOTE, "shared_files": ["d1", "p1"]});
    assert!(needs_owner(&both) && !needs_owner(&json!({"path": NOTE})));
    assert!(
        needs_owner(&json!({"shared_files": "d1"})),
        "said wrongly still asks"
    );
    let card = describe(&both).unwrap();
    assert!(
        card.contains("Offer d1 (d1)") && card.contains("Offer p1 (p1)"),
        "{card}"
    );
    let refused = s.tool.execute(both.clone()).await.unwrap_err().to_string();
    assert_eq!(refused, owner_attestation::REFUSED);
    let out = s.save(both).await.unwrap();
    assert_ne!(out["who_can_open"], "only the owner");
}

#[tokio::test]
async fn a_sign_in_that_reaches_every_file_asks_before_it_changes_one() {
    let s = saving("save-wide", "https://www.googleapis.com/auth/drive", SAVED).await;
    s.has("d1", DOC, "2026-05-01T09:00:00Z", false).await;
    s.has("p1", "application/pdf", "2026-05-01T09:00:00Z", false)
        .await;
    let e = s.save(json!({})).await.unwrap_err().to_string();
    assert!(
        e.contains(r#"["d1","p1"]"#) && !e.contains("shared_place"),
        "{e}"
    );
    assert_eq!(s.changes_sent().await, 0);
}

#[tokio::test]
async fn a_file_that_is_gone_or_a_shared_folder_does_not_stop_a_save() {
    let s = saving("save-gone", NARROW, SAVED).await;
    s.rig
        .answers("GET", "/drive/v3/files/d1", 1, ResponseTemplate::new(404))
        .await;
    s.has("p1", "application/pdf", "2026-05-01T09:00:00Z", false)
        .await;
    let folder =
        |id: &str, shared: bool| json!([{"id": id, "description": FOLDER_MARK, "shared": shared}]);
    s.lists(TOP_FOLDER, folder("top", false)).await;
    s.lists("Northwind", folder("nw", true)).await;
    s.has("top", FOLDER_KIND, "2026-05-01T09:00:00Z", false)
        .await;
    s.creates(
        "\"parents\":[\"top\"]",
        "/upload/drive/v3/files",
        json!({"id": "d2", "mimeType": DOC, "modifiedTime": "2026-05-03T09:00:00Z",
            "webViewLink": "https://docs.example.com/d2"}),
    )
    .await;
    s.takes_a_new_version("p1", "application/pdf", 1).await;
    let out = s.save(json!({})).await.unwrap();
    assert_eq!(out["folder"], TOP_FOLDER);
    assert!(out["folder_note"].as_str().unwrap().contains("Northwind"));
    assert_eq!(s.front("drive_id").as_deref(), Some("d2"));
}

#[tokio::test]
async fn only_a_note_outside_the_private_folders_is_saved() {
    let s = saving("save-private", NARROW, "").await;
    std::fs::create_dir_all(s.tool.vault.join("_data")).unwrap();
    std::fs::write(s.tool.vault.join("_data/books.md"), "x").unwrap();
    for bad in ["_data/books.md", "../x.md", "Files/plan.pdf", ""] {
        assert!(s.tool.note(&json!({"path": bad})).is_err(), "{bad}");
    }
}

#[test]
fn each_kind_of_note_becomes_its_own_files() {
    assert_eq!(made_of("doc", false).0.kind(), DOC);
    assert!(made_of("doc", true).0.kind().contains("wordprocessingml"));
    assert!(made_of("slides", false).0.kind().ends_with(".presentation"));
    assert_eq!(made_of("sheet", false).0.format, "xlsx");
    assert!(!made_of("sheet", false).1);
    assert_eq!(made_of("dashboard", false), (PDF, false));
    assert_eq!(made_of("", false).0.format, "docx");
}
