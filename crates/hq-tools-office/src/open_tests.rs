use super::*;
use crate::author::create_author_tools;

fn tool_named<'a>(tools: &'a [Box<dyn HqTool>], name: &str) -> &'a dyn HqTool {
    tools.iter().find(|t| t.name() == name).unwrap().as_ref()
}

/// Makes a note with `office_create`, exports it as `format`, and moves the file to `_media/` the
/// way an upload would arrive: a real file nothing in the vault refers to.
async fn arrive(vault: &Path, args: Value, format: &str, as_name: &str) -> String {
    let tools = create_author_tools(vault.to_path_buf(), None);
    let made = tool_named(&tools, "office_create")
        .execute(args)
        .await
        .unwrap();
    let out = tool_named(&tools, "office_export")
        .execute(json!({"path": made["note"], "format": format}))
        .await
        .unwrap();
    let from = vault.join(out["files"][0]["path"].as_str().unwrap());
    std::fs::create_dir_all(vault.join("_media")).unwrap();
    std::fs::copy(&from, vault.join("_media").join(as_name)).unwrap();
    std::fs::remove_file(&from).unwrap();
    std::fs::remove_file(vault.join(made["note"].as_str().unwrap())).unwrap();
    format!("_media/{as_name}")
}

fn open_tool(vault: &Path) -> OfficeOpenTool {
    OfficeOpenTool {
        vault: vault.to_path_buf(),
    }
}

#[test]
fn a_deck_slide_loses_its_number_and_its_notes_become_a_comment() {
    let md = "## Slide 1: School meals\n\nKitende Fresh Foods\n\n## Slide 2: The problem (hidden)\n\n- Three middlemen\n\n### Notes\n\nSay the numbers slowly\n\n## Slide 3\n\n- bare\n";
    let (cards, hidden) = deck_cards(md);
    assert_eq!(hidden, 1);
    assert!(cards.contains("## School meals\n"), "{cards}");
    assert!(
        cards.contains("## The problem\n<!-- notes: Say the numbers slowly -->\n"),
        "{cards}"
    );
    assert!(
        cards.contains("## Slide 3\n"),
        "an untitled slide keeps a name: {cards}"
    );
    assert!(!cards.contains("### Notes"), "{cards}");
}

#[test]
fn a_note_that_ends_a_comment_cannot_break_out_of_it() {
    let (cards, _) = deck_cards("## Slide 1: A\n\n- x\n\n### Notes\n\nsay --> then more\n");
    assert!(!cards.contains("say -->"), "{cards}");
    assert!(cards.contains("say -> then more"), "{cards}");
}

#[test]
fn pictures_are_left_out_and_counted_by_name() {
    let (text, warnings) = drop_pictures("Intro\n\n*[image: Field photo]*\n\nEnd\n\n*[image]*\n");
    assert!(!text.contains("image"), "{text}");
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].starts_with("2 pictures"), "{warnings:?}");
    assert!(warnings[0].contains("Field photo"), "{warnings:?}");
}

#[tokio::test]
async fn a_workbook_from_elsewhere_keeps_its_formulas_and_can_be_edited_and_sent_back() {
    let vault = tempfile::tempdir().unwrap();
    let file = arrive(
        vault.path(),
        json!({"kind": "sheet", "title": "Sales", "sheets": [{
            "name": "Sales",
            "columns": [{"name": "Month"}, {"name": "Units", "type": "int"},
                        {"name": "Price", "type": "int"}, {"name": "Revenue", "type": "int"}],
            "rows": [["Jan", 100, 1150, "=B2*C2"], ["Feb", 110, 1150, "=B3*C3"]]
        }]}),
        "xlsx",
        "sales.xlsx",
    )
    .await;

    let opened = open_tool(vault.path())
        .execute(json!({"file": file}))
        .await
        .unwrap();
    assert_eq!(opened["kind"], "sheet");
    let note = opened["note"].as_str().unwrap().to_string();
    assert!(note.starts_with("Notebooks/Office/"), "{note}");
    let text = std::fs::read_to_string(vault.path().join(&note)).unwrap();
    assert!(text.contains("=B2*C2") && text.contains("=B3*C3"), "{text}");
    assert!(
        std::fs::metadata(vault.path().join(&file)).is_ok(),
        "the original stays"
    );

    // Change one cell with the edit tool and send the file back out: the formula still calculates.
    let edit = crate::edit::OfficeEditTool {
        vault: vault.path().to_path_buf(),
        seam: None,
    };
    edit.execute(json!({
        "action": "set_cell", "note": note, "sheet": 0, "row": 1, "col": 1,
        "text": "120", "expected": "100"
    }))
    .await
    .unwrap();
    let tools = create_author_tools(vault.path().to_path_buf(), None);
    let out = tool_named(&tools, "office_export")
        .execute(json!({"path": note, "format": "csv"}))
        .await
        .unwrap();
    let csv = std::fs::read_to_string(vault.path().join(out["files"][0]["path"].as_str().unwrap()))
        .unwrap();
    assert!(csv.contains("Jan,120,1150,138000"), "{csv}");
}

#[tokio::test]
async fn a_word_file_from_elsewhere_opens_as_a_document_note() {
    let vault = tempfile::tempdir().unwrap();
    let file = arrive(
        vault.path(),
        json!({"kind": "doc", "title": "Supplier brief", "content":
            "## Terms\n\n- Weekly delivery\n- Fixed price\n\n| Item | Price |\n|---|---:|\n| Matooke | 1,150 |\n\nPay **within 48 hours**.\n"}),
        "docx",
        "brief.docx",
    )
    .await;
    let opened = open_tool(vault.path())
        .execute(json!({"file": file, "title": "Brief from a colleague"}))
        .await
        .unwrap();
    assert_eq!(opened["kind"], "doc");
    let note = opened["note"].as_str().unwrap();
    assert_eq!(note, "Notebooks/Office/Brief from a colleague.md");
    let text = std::fs::read_to_string(vault.path().join(note)).unwrap();
    assert!(text.contains("suite_kind: doc"), "{text}");
    for part in [
        "Terms",
        "- Weekly delivery",
        "Matooke",
        "**within 48 hours**",
    ] {
        assert!(text.contains(part), "{part} lost: {text}");
    }
    // The blocks can be read: it is a note the edit tool understands.
    let edit = crate::edit::OfficeEditTool {
        vault: vault.path().to_path_buf(),
        seam: None,
    };
    let read = edit
        .execute(json!({"action": "blocks", "note": note}))
        .await
        .unwrap();
    assert!(!read["blocks"].as_array().unwrap().is_empty());
    // Opening again makes a second note and replaces nothing.
    let again = open_tool(vault.path())
        .execute(json!({"file": file, "title": "Brief from a colleague"}))
        .await
        .unwrap();
    assert_eq!(
        again["note"],
        "Notebooks/Office/Brief from a colleague 2.md"
    );
}

#[tokio::test]
async fn a_deck_from_elsewhere_opens_as_cards_with_their_notes() {
    let vault = tempfile::tempdir().unwrap();
    let file = arrive(
        vault.path(),
        json!({"kind": "slides", "title": "Fees plan", "content":
            "## Why now\n\n- Fees rise in term two\n<!-- notes: Say the date first -->\n\n## The plan\n\n- Save weekly\n- Pay in two parts\n"}),
        "pptx",
        "fees.pptx",
    )
    .await;
    let opened = open_tool(vault.path())
        .execute(json!({"file": file}))
        .await
        .unwrap();
    assert_eq!(opened["kind"], "slides");
    let note = opened["note"].as_str().unwrap();
    let edit = crate::edit::OfficeEditTool {
        vault: vault.path().to_path_buf(),
        seam: None,
    };
    let cards = edit
        .execute(json!({"action": "cards", "note": note}))
        .await
        .unwrap();
    let list = cards["cards"].as_array().unwrap();
    assert!(list.len() >= 2, "{cards}");
    let text = std::fs::read_to_string(vault.path().join(note)).unwrap();
    assert!(
        text.contains("## Why now") && text.contains("## The plan"),
        "{text}"
    );
    assert!(!text.contains("Slide 1:"), "{text}");
    assert!(text.contains("notes: Say the date first"), "{text}");
}

#[tokio::test]
async fn files_outside_the_vault_or_of_another_kind_are_refused() {
    let vault = tempfile::tempdir().unwrap();
    std::fs::write(vault.path().join("notes.txt"), "hi").unwrap();
    let tool = open_tool(vault.path());
    for (file, why) in [
        ("../secret.xlsx", "inside the vault"),
        ("/etc/passwd", "inside the vault"),
        ("notes.txt", "reads .xlsx"),
        ("missing.xlsx", "no file"),
    ] {
        let err = tool.execute(json!({"file": file})).await.unwrap_err();
        assert!(err.to_string().contains(why), "{file}: {err}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_file_reached_through_a_link_is_refused() {
    let vault = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("a.xlsx"), "x").unwrap();
    std::os::unix::fs::symlink(outside.path(), vault.path().join("linked")).unwrap();
    let err = open_tool(vault.path())
        .execute(json!({"file": "linked/a.xlsx"}))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("link"), "{err}");
}

#[tokio::test]
async fn a_document_that_opens_with_a_heading_is_named_by_it() {
    let vault = tempfile::tempdir().unwrap();
    let file = arrive(
        vault.path(),
        json!({"kind": "doc", "title": "Supplier brief", "content": "# Supplier brief\n\n## Terms\n\nPay in 48 hours.\n"}),
        "docx",
        "scan0042.docx",
    )
    .await;
    let opened = open_tool(vault.path())
        .execute(json!({"file": file}))
        .await
        .unwrap();
    assert_eq!(opened["note"], "Notebooks/Office/Supplier brief.md");
}
