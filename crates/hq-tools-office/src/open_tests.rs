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
fn an_untitled_slide_is_named_by_its_first_line_of_words_not_by_its_number() {
    let md = "## Slide 1\n\n**Milk that reaches town**\n\nThree farms, one cooler\n\n## Slide 2\n\n42%\n\nof it spoils\n\n## Slide 3\n\n1. first\n";
    let (cards, _) = deck_cards(md);
    assert!(cards.contains("## Milk that reaches town\n"), "{cards}");
    assert_eq!(
        cards.matches("Milk that reaches town").count(),
        1,
        "{cards}"
    );
    // A bare figure and a list item are content, not a headline.
    assert!(cards.contains("## Slide 2\n\n42%"), "{cards}");
    assert!(cards.contains("## Slide 3\n\n1. first"), "{cards}");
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

/// A 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn zip_file(path: &Path, parts: &[(&str, &[u8])]) {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let o = zip::write::SimpleFileOptions::default();
    for (name, data) in parts {
        z.start_file(*name, o).unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap();
}

#[tokio::test]
async fn pictures_in_a_word_file_and_a_deck_are_kept_where_they_sat() {
    let vault = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(vault.path().join("_media")).unwrap();
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;
    let doc = format!(
        r#"<w:document {ns}><w:body><w:p><w:r><w:t>Before</w:t></w:r></w:p><w:p><w:r><w:drawing><wp:inline><wp:docPr id="1" name="Picture 1" descr="Site plan"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rId5"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:p><w:r><w:t>After</w:t></w:r></w:p></w:body></w:document>"#
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#;
    zip_file(
        &vault.path().join("_media/plan.docx"),
        &[
            ("word/document.xml", doc.as_bytes()),
            ("word/_rels/document.xml.rels", rels.as_bytes()),
            ("word/media/image1.png", PNG),
        ],
    );
    let opened = open_tool(vault.path())
        .execute(json!({"file": "_media/plan.docx"}))
        .await
        .unwrap();
    let text =
        std::fs::read_to_string(vault.path().join(opened["note"].as_str().unwrap())).unwrap();
    assert!(
        text.contains("![Site plan](../../_media/cas/") && text.contains(".png)"),
        "{text}"
    );
    assert!(
        opened["summary"]
            .as_str()
            .unwrap()
            .contains("1 picture kept"),
        "{opened}"
    );
    assert!(
        opened["warnings"].as_array().unwrap().is_empty(),
        "{opened}"
    );
    let stored: Vec<_> = std::fs::read_dir(vault.path().join("_media/cas"))
        .unwrap()
        .collect();
    assert_eq!(stored.len(), 1, "the picture is stored once");

    // It goes back out: the exported document holds the picture.
    let tools = create_author_tools(vault.path().to_path_buf(), None);
    let out = tool_named(&tools, "office_export")
        .execute(json!({"path": opened["note"], "format": "docx"}))
        .await
        .unwrap();
    let exported = vault.path().join(out["files"][0]["path"].as_str().unwrap());
    let mut z = zip::ZipArchive::new(std::fs::File::open(exported).unwrap()).unwrap();
    let media: Vec<String> = (0..z.len())
        .map(|i| z.by_index(i).unwrap().name().unwrap().to_string())
        .filter(|n| n.starts_with("word/media/") && !n.ends_with('/'))
        .collect();
    assert_eq!(media.len(), 1, "{media:?}");
}

#[tokio::test]
async fn a_picture_of_a_kind_that_cannot_be_drawn_is_named_in_the_warnings() {
    let vault = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(vault.path().join("_media")).unwrap();
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing""#;
    let doc = format!(
        r#"<w:document {ns}><w:body><w:p><w:r><w:t>Text</w:t></w:r></w:p><w:p><w:r><w:drawing><wp:inline><wp:docPr id="1" name="P" descr="Logo"/><a:graphic><a:graphicData><a:blip r:embed="rId5"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId5" Target="media/image1.svg"/></Relationships>"#;
    zip_file(
        &vault.path().join("_media/logo.docx"),
        &[
            ("word/document.xml", doc.as_bytes()),
            ("word/_rels/document.xml.rels", rels.as_bytes()),
            (
                "word/media/image1.svg",
                b"<svg xmlns='http://www.w3.org/2000/svg'/>",
            ),
        ],
    );
    let opened = open_tool(vault.path())
        .execute(json!({"file": "_media/logo.docx"}))
        .await
        .unwrap();
    let warnings = opened["warnings"].to_string();
    assert!(
        warnings.contains("1 picture") && warnings.contains("Logo"),
        "{warnings}"
    );
    let text =
        std::fs::read_to_string(vault.path().join(opened["note"].as_str().unwrap())).unwrap();
    assert!(!text.contains("image"), "{text}");
}

#[tokio::test]
async fn a_word_header_is_kept_and_a_footer_is_named_in_the_warnings() {
    let vault = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(vault.path().join("_media")).unwrap();
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
    let doc = format!(
        r#"<w:document {ns}><w:body><w:p><w:r><w:t>Terms</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rId7"/><w:footerReference w:type="default" r:id="rId8"/></w:sectPr></w:body></w:document>"#
    );
    let header = format!(
        r#"<w:hdr {ns}><w:p><w:r><w:t>Acme Holdings</w:t></w:r><w:r><w:t xml:space="preserve">  Confidential</w:t></w:r></w:p></w:hdr>"#
    );
    let footer =
        format!(r#"<w:ftr {ns}><w:p><w:r><w:t>Draft for review</w:t></w:r></w:p></w:ftr>"#);
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId7" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="rId8" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#;
    zip_file(
        &vault.path().join("_media/terms.docx"),
        &[
            ("word/document.xml", doc.as_bytes()),
            ("word/_rels/document.xml.rels", rels.as_bytes()),
            ("word/header1.xml", header.as_bytes()),
            ("word/footer1.xml", footer.as_bytes()),
        ],
    );
    let opened = open_tool(vault.path())
        .execute(json!({"file": "_media/terms.docx"}))
        .await
        .unwrap();
    let text =
        std::fs::read_to_string(vault.path().join(opened["note"].as_str().unwrap())).unwrap();
    assert!(
        text.contains("suite_header: \"Acme Holdings Confidential\""),
        "{text}"
    );
    let warnings = opened["warnings"].to_string();
    assert!(warnings.contains("running header"), "{warnings}");
    assert!(
        warnings.contains("Draft for review") && warnings.contains("not carried"),
        "{warnings}"
    );
}

#[test]
fn a_title_slide_becomes_the_decks_title_block_and_a_content_slide_does_not() {
    let title = "## Annual strategy\n\nBoard session, December\n\n## Priorities\n\n- Grow\n";
    let out = title_slide_first(title);
    assert!(
        out.starts_with("# Annual strategy\n\nBoard session, December\n\n## Priorities"),
        "{out}"
    );
    // A first slide with bullets, a table or notes is a content slide: left as a card.
    for card in [
        "## Priorities\n\n- Grow\n- Pay\n",
        "## Numbers\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
        "## Intro\n<!-- notes: say hi -->\n\nHello\n",
        "## Long\n\nOne line.\n\nTwo lines.\n\nThree lines.\n",
    ] {
        assert_eq!(title_slide_first(card), card);
    }
}

#[tokio::test]
async fn a_csv_statement_becomes_a_typed_sheet_that_exports_with_real_numbers_and_dates() {
    let vault = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(vault.path().join("_media")).unwrap();
    // Semicolons, a byte order mark, a thousands comma in quotes, a phone number with its zero.
    std::fs::write(
        vault.path().join("_media/statement.csv"),
        "\u{feff}date;phone;amount;note\n2026-11-03;0770000001;\"15,000\";airtime\n2026-11-04;0770000002;250000;float\n",
    )
    .unwrap();
    let opened = open_tool(vault.path())
        .execute(json!({"file": "_media/statement.csv"}))
        .await
        .unwrap();
    assert_eq!(opened["kind"], "sheet", "{opened}");
    let text =
        std::fs::read_to_string(vault.path().join(opened["note"].as_str().unwrap())).unwrap();
    assert!(text.contains(r#"types="date,text,int,text""#), "{text}");
    assert!(
        text.contains("0770000001") && text.contains("15000"),
        "{text}"
    );
    assert!(!text.contains("15,000"), "{text}");
    assert!(
        opened["warnings"]
            .to_string()
            .contains("CSV holds text only"),
        "{opened}"
    );
    // It goes back out as a workbook with numbers and dates, not text.
    let tools = create_author_tools(vault.path().to_path_buf(), None);
    let out = tool_named(&tools, "office_export")
        .execute(json!({"path": opened["note"], "format": "xlsx"}))
        .await
        .unwrap();
    assert!(
        out["warnings"].as_array().is_none_or(Vec::is_empty),
        "{out}"
    );
    let exported = vault.path().join(out["files"][0]["path"].as_str().unwrap());
    let mut z = zip::ZipArchive::new(std::fs::File::open(exported).unwrap()).unwrap();
    let mut sheet = String::new();
    std::io::Read::read_to_string(
        &mut z.by_name("xl/worksheets/sheet1.xml").unwrap(),
        &mut sheet,
    )
    .unwrap();
    assert!(
        sheet.contains("<v>46329</v>") && sheet.contains("<v>15000</v>"),
        "{sheet}"
    );
}

#[tokio::test]
async fn a_cell_is_changed_in_a_copy_of_the_workbook_and_the_original_stays() {
    let vault = tempfile::tempdir().unwrap();
    let file = arrive(
        vault.path(),
        json!({"kind": "sheet", "title": "Stock", "sheets": [{
            "name": "Stock",
            "columns": [{"name": "Item"}, {"name": "Count", "type": "int"}, {"name": "Double", "type": "int"}],
            "rows": [["Milk", 4, "=B2*2"], ["Eggs", 6, "=B3*2"]]
        }]}),
        "xlsx",
        "stock.xlsx",
    )
    .await;
    let before = std::fs::read(vault.path().join(&file)).unwrap();
    let tool = open_tool(vault.path());

    let seen = tool
        .execute(json!({"file": file, "look": true}))
        .await
        .unwrap();
    assert_eq!(seen["tab"], "Stock", "{seen}");
    assert!(seen["cells"].to_string().contains(r#""=B2*2""#), "{seen}");
    let notes = || std::fs::read_dir(vault.path().join(DEFAULT_FOLDER)).map_or(0, Iterator::count);
    assert_eq!(notes(), 0, "no note made");

    // A cell that changed since it was looked at stops everything.
    let stale = tool
        .execute(json!({"file": file, "set": [
            {"cell": "B2", "value": 9},
            {"cell": "B3", "value": 1, "expected": 5},
        ]}))
        .await
        .unwrap_err()
        .to_string();
    assert!(stale.contains("nothing was changed"), "{stale}");

    let done = tool
        .execute(json!({"file": file, "set": [
            {"cell": "B2", "value": 9, "expected": 4},
            {"cell": "A4", "value": "Total"},
            {"cell": "B4", "value": "=SUM(B2:B3)"},
        ]}))
        .await
        .unwrap();
    assert_eq!(done["changed"].as_array().unwrap().len(), 3, "{done}");
    assert_eq!(
        done["warnings"],
        json!([]),
        "every total was worked out: {done}"
    );
    assert_eq!(std::fs::read(vault.path().join(&file)).unwrap(), before);
    let copy = done["files"][0]["path"].as_str().unwrap().to_string();
    assert!(
        copy.starts_with("Exports/") && copy.ends_with("stock.xlsx"),
        "{copy}"
    );

    // The copy is read the same way, from where it was written.
    std::fs::copy(
        vault.path().join(&copy),
        vault.path().join("_media/again.xlsx"),
    )
    .unwrap();
    let again = tool
        .execute(json!({"file": "_media/again.xlsx", "look": true}))
        .await
        .unwrap();
    let cells = again["cells"].to_string();
    // The saved results are the new ones, so a preview that works nothing out is right too.
    for want in [
        r#"["B2","9"]"#,
        r#"["C2","18","=B2*2"]"#,
        r#"["A4","Total"]"#,
        r#"["B4","15","=SUM(B2:B3)"]"#,
        r#""=B3*2""#,
    ] {
        assert!(cells.contains(want), "{want} in {cells}");
    }
    assert_eq!(notes(), 0, "no note made");
}

#[tokio::test]
async fn only_office_files_are_changed_where_they_are() {
    let vault = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(vault.path().join("_media")).unwrap();
    std::fs::write(vault.path().join("_media/list.csv"), "a,b\n1,2\n").unwrap();
    let tool = open_tool(vault.path());
    for args in [
        json!({"file": "_media/list.csv", "look": true}),
        json!({"file": "_media/list.csv", "set": [{"cell": "A1", "value": 1}]}),
        json!({"file": "_media/list.csv", "set": []}),
    ] {
        let err = tool.execute(args).await.unwrap_err().to_string();
        assert!(
            err.contains(".xlsx") || err.contains("list of changes"),
            "{err}"
        );
    }
}

#[tokio::test]
async fn words_are_changed_in_a_copy_of_a_document_and_a_deck() {
    for (kind, format, args) in [
        (
            "doc",
            "docx",
            json!({"content": "# Quote\n\nThe price is **1,800** a litre.\n\n| Item | Litres |\n|---|---|\n| Milk | 40 |\n"}),
        ),
        (
            "slides",
            "pptx",
            json!({"content": "## Quote\n\nThe price is **1,800** a litre.\n\n| Item | Litres |\n|---|---|\n| Milk | 40 |\n"}),
        ),
    ] {
        let vault = tempfile::tempdir().unwrap();
        let mut make = args.clone();
        make["kind"] = json!(kind);
        make["title"] = json!("Quote");
        let file = arrive(vault.path(), make, format, &format!("quote.{format}")).await;
        let before = std::fs::read(vault.path().join(&file)).unwrap();
        let tool = open_tool(vault.path());

        let seen = tool
            .execute(json!({"file": file, "look": true}))
            .await
            .unwrap();
        let all = seen["paragraphs"].as_array().unwrap();
        let price = all
            .iter()
            .find(|p| p[1] == "The price is 1,800 a litre.")
            .unwrap_or_else(|| panic!("{kind}: {seen}"))[0]
            .clone();

        let done = tool
            .execute(json!({"file": file, "set": [
                {"paragraph": price, "text": "The price is 2,000 a litre.", "expected": "The price is 1,800 a litre."},
                {"find": "40", "replace": "55"},
                {"after": price, "text": "Delivery is daily."},
            ]}))
            .await
            .unwrap();
        assert_eq!(std::fs::read(vault.path().join(&file)).unwrap(), before);
        let copy = done["files"][0]["path"].as_str().unwrap().to_string();
        assert!(copy.ends_with(&format!("quote.{format}")), "{copy}");
        std::fs::copy(
            vault.path().join(&copy),
            vault.path().join(format!("_media/again.{format}")),
        )
        .unwrap();
        let again = tool
            .execute(json!({"file": format!("_media/again.{format}"), "look": true}))
            .await
            .unwrap()["paragraphs"]
            .to_string();
        for want in [
            "The price is 2,000 a litre.",
            "Delivery is daily.",
            "\"55\"",
        ] {
            assert!(again.contains(want), "{kind}: {want} in {again}");
        }
        assert!(!again.contains("1,800"), "{again}");
    }
}
