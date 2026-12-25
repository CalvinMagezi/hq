use std::sync::Arc;

use hq_db::Database;
use serde_json::json;

use super::*;

/// A one-page PDF with a "name" text field and a "signature" field, built by hand so the test
/// reads what an outside file looks like.
fn form() -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Annots [4 0 R 5 0 R] >>",
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /Rect [120 700 320 720] /P 3 0 R >>",
        "<< /Type /Annot /Subtype /Widget /FT /Sig /T (signature) /Rect [120 600 320 640] /P 3 0 R >>",
    ];
    let mut out = b"%PDF-1.6\n".to_vec();
    let mut at = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        at.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    let n = objects.len() + 1;
    out.extend_from_slice(format!("xref\n0 {n}\n0000000000 65535 f \n").as_bytes());
    for offset in at {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {n} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    out
}

struct Setup {
    dir: tempfile::TempDir,
    db: Arc<Database>,
}

impl Setup {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Inbox")).unwrap();
        std::fs::write(dir.path().join("Inbox/membership.pdf"), form()).unwrap();
        Self {
            dir,
            db: Arc::new(Database::open_memory().unwrap()),
        }
    }

    fn tool(&self, name: &str) -> Box<dyn HqTool> {
        create_pdf_form_tools(self.dir.path().to_path_buf(), Some(self.db.clone()))
            .into_iter()
            .find(|t| t.name() == name)
            .unwrap()
    }

    fn read(&self, rel: &str) -> Vec<u8> {
        std::fs::read(self.dir.path().join(rel)).unwrap()
    }

    fn save_signature(&self) {
        let drawn = json!({
            "kind": "strokes", "width": 300.0, "height": 100.0,
            "strokes": [[[10.0, 80.0], [80.0, 20.0], [150.0, 70.0], [280.0, 30.0]]]
        });
        hq_db::owner_prefs::save_drawn_signature(&self.db, &drawn.to_string()).unwrap();
    }
}

#[tokio::test]
async fn look_lists_the_fields_and_shows_the_page() {
    let s = Setup::new();
    let out = s
        .tool(FORM_TOOL)
        .execute(json!({"action": "look", "file": "Inbox/membership.pdf"}))
        .await
        .unwrap();
    let names: Vec<&str> = out["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["name", "signature"]);
    let picture = out[hq_tool_api::pictures::KEY][0].as_str().unwrap();
    assert!(std::fs::metadata(picture).unwrap().len() > 0);
}

#[tokio::test]
async fn fill_writes_a_new_copy_each_time_and_leaves_the_original() {
    let s = Setup::new();
    let call = json!({
        "action": "fill", "file": "Inbox/membership.pdf",
        "values": {"name": "Jane Example"}, "keep_fields": true
    });
    let first = s.tool(FORM_TOOL).execute(call.clone()).await.unwrap();
    let saved = first["saved"].as_str().unwrap();
    assert_eq!(saved, "Exports/Forms/membership (filled).pdf");
    assert_eq!(s.read("Inbox/membership.pdf"), form());
    let filled = hq_convert::pdf_form::inspect(s.read(saved)).unwrap();
    assert_eq!(filled.fields[0].value, "Jane Example");
    // The reply offers the file.
    let cards = crate::deliver::files_from_tool_result(s.dir.path(), FORM_TOOL, &first.to_string());
    assert_eq!(cards[0]["path"], saved);
    let second = s.tool(FORM_TOOL).execute(call).await.unwrap();
    assert_eq!(second["saved"], "Exports/Forms/membership (filled) 2.pdf");
}

#[tokio::test]
async fn signing_needs_the_owners_saved_signature() {
    let s = Setup::new();
    let call = json!({"file": "Inbox/membership.pdf", "at": [{"field": "signature"}]});
    let out = s.tool(SIGN_TOOL).execute(call.clone()).await.unwrap();
    assert_eq!(out["settings_card"], "signature");
    assert!(
        !s.dir.path().join("Exports").exists(),
        "nothing was written"
    );
    assert_eq!(
        crate::settings_show::cards_in_result(SIGN_TOOL, &out.to_string(), &[]),
        Some("signature".to_string())
    );

    s.save_signature();
    let out = s.tool(SIGN_TOOL).execute(call).await.unwrap();
    let saved = out["saved"].as_str().unwrap();
    assert_eq!(saved, "Exports/Forms/membership (signed).pdf");
    assert_ne!(s.read(saved), form());
    assert!(
        out["picture_note"]
            .as_str()
            .unwrap()
            .contains("crossed box")
    );
}

#[test]
fn only_the_owners_own_turn_can_sign() {
    let s = Setup::new();
    assert!(s.tool(SIGN_TOOL).requires_live_user_turn());
    let entry = hq_core::self_management::entry(SIGN_TOOL).unwrap();
    assert!(!entry.withheld_on.is_empty());
}

#[tokio::test]
async fn a_private_folder_and_a_missing_file_are_refused() {
    let s = Setup::new();
    std::fs::create_dir_all(s.dir.path().join("_system")).unwrap();
    std::fs::write(s.dir.path().join("_system/x.pdf"), form()).unwrap();
    for file in ["_system/x.pdf", "Inbox/none.pdf", "../outside.pdf"] {
        let got = s
            .tool(FORM_TOOL)
            .execute(json!({"action": "look", "file": file}))
            .await;
        assert!(got.is_err(), "{file}");
    }
}

#[test]
fn a_saved_copy_is_named_after_what_the_file_was_called() {
    assert_eq!(
        clean_stem("_media/web/2026-12-24/1766600000000-0-tax form.pdf"),
        "tax form"
    );
    assert_eq!(clean_stem("Exports/Forms/lease (filled) 2.pdf"), "lease");
    assert_eq!(clean_stem("a/2024-10-report.pdf"), "2024-10-report");
    assert_eq!(clean_stem("a/_.pdf"), "form");
}
