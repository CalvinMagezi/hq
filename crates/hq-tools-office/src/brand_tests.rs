//! A brand named in a call reaches every file made from the note. The brands are made up.

use std::io::Read as _;
use std::path::Path;

use serde_json::{Value, json};

use super::*;

/// Northwind has both logos and left titles. Contoso has one logo, centred titles and a line.
fn vault() -> tempfile::TempDir {
    let vault = tempfile::tempdir().unwrap();
    let kit = |name: &str, settings: &str, logos: &[&str]| {
        let dir = vault
            .path()
            .join(format!("Notebooks/Projects/{name}/Branding"));
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        std::fs::write(
            dir.join("brand-kit.md"),
            format!("# The {name} kit\n\nHow it is used.\n\n```yaml\n{settings}```\n"),
        )
        .unwrap();
        for (i, logo) in logos.iter().enumerate() {
            let ink = image::Rgba([10, 120, 60 + i as u8, 255]);
            image::RgbaImage::from_pixel(300, 100, ink)
                .save(dir.join("Assets").join(logo))
                .unwrap();
        }
    };
    kit(
        "Northwind",
        "brand: northwind\nname: Northwind Traders\nprimary_color: \"#30B040\"\nsecondary_colors: [\"#E0F5E3\", \"#207A2C\"]\nfont: Poppins\nlogo_light: Assets/logo.png\nlogo_dark: Assets/white.png\n",
        &["logo.png", "white.png"],
    );
    kit(
        "Contoso",
        "brand: contoso\nprimary_color: \"#0A7F8C\"\nsecondary_colors: [\"#D8F1F3\"]\nfont: Poppins\nlogo_light: Assets/logo.png\ntitle_rule: \"#D9A441\"\ntitle_align: center\n",
        &["logo.png"],
    );
    kit(
        "Bare",
        "brand: bare\nprimary_color: \"#0A7F8C\"\nfont: No Such Font\n",
        &[],
    );
    vault
}

async fn create(vault: &Path, args: Value) -> Result<Value> {
    let tools = create_author_tools(vault.to_path_buf(), None);
    tools[0].execute(args).await
}

async fn export(vault: &Path, args: Value) -> Result<Value> {
    let tools = create_author_tools(vault.to_path_buf(), None);
    tools[1].execute(args).await
}

fn file(vault: &Path, out: &Value) -> Vec<u8> {
    std::fs::read(vault.join(out["files"][0]["path"].as_str().unwrap())).unwrap()
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    zip.by_name(name)
        .unwrap_or_else(|_| panic!("no {name}"))
        .read_to_string(&mut text)
        .unwrap();
    text
}

fn names(bytes: &[u8]) -> Vec<String> {
    let zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    zip.file_names().map(|n| n.unwrap().into_owned()).collect()
}

const DOC: &str = "## Scope\n\nTwo cohorts.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |\n";

#[tokio::test]
async fn a_word_file_carries_the_logo_font_and_colours_of_the_brand_the_note_names() {
    let vault = vault();
    let v = vault.path();
    let doc = create(
        v,
        json!({"kind": "doc", "title": "Brief", "content": DOC, "brand": "Northwind"}),
    )
    .await
    .unwrap();
    let rel = doc["note"].as_str().unwrap();
    let text = std::fs::read_to_string(v.join(rel)).unwrap();
    assert!(text.contains("suite_brand: northwind"), "{text}");

    let out = export(v, json!({"path": rel, "format": "docx"}))
        .await
        .unwrap();
    assert!(out["warnings"].is_null(), "{out}");
    let bytes = file(v, &out);
    let header = names(&bytes)
        .into_iter()
        .filter(|n| n.starts_with("word/header") && n.ends_with(".xml"))
        .map(|n| part(&bytes, &n))
        .collect::<String>();
    assert!(
        header.contains("<a:blip"),
        "the logo is in the page header: {header}"
    );
    let styles = part(&bytes, "word/styles.xml");
    assert!(styles.contains("Poppins"), "{styles}");
    assert!(
        styles.contains("30B040") && styles.contains("207A2C"),
        "the title in the brand's own colour, headings in the one that reads well: {styles}"
    );
    let body = part(&bytes, "word/document.xml");
    assert!(
        body.contains("207A2C") && body.contains("E0F5E3"),
        "the table's header and its second row: {body}"
    );
    let footer = names(&bytes)
        .into_iter()
        .filter(|n| n.starts_with("word/footer") && n.ends_with(".xml"))
        .map(|n| part(&bytes, &n))
        .collect::<String>();
    assert!(footer.contains("Northwind Traders"), "{footer}");

    let pdf = export(v, json!({"path": rel, "format": "pdf"}))
        .await
        .unwrap();
    assert!(pdf["warnings"].is_null(), "{pdf}");
    assert!(
        String::from_utf8_lossy(&file(v, &pdf)).contains("Poppins"),
        "the font is in the PDF"
    );
}

#[tokio::test]
async fn slides_carry_the_brand_and_never_put_the_ordinary_logo_on_a_dark_slide() {
    let vault = vault();
    let v = vault.path();
    let md = "## Costs\n\n- one\n\n## Thank you\n<!-- background: #102A20 -->\n<!-- text: #FFFFFF -->\n\n- end\n";
    let mut openings = Vec::new();
    for brand in ["northwind", "contoso"] {
        let deck = create(
            v,
            json!({"kind": "slides", "title": "Pitch", "content": md, "brand": brand}),
        )
        .await
        .unwrap();
        let out = export(v, json!({"path": deck["note"], "format": "pptx"}))
            .await
            .unwrap();
        let bytes = file(v, &out);
        let master = part(&bytes, "ppt/slideMasters/slideMaster1.xml");
        assert!(master.contains("<a:blip"), "{brand}: {master}");
        assert!(
            part(&bytes, "ppt/theme/theme1.xml").contains("typeface=\"Poppins\""),
            "{brand}"
        );
        assert_eq!(
            master.contains("D9A441"),
            brand == "contoso",
            "only a kit that asks for a line gets one"
        );
        let dark = part(&bytes, "ppt/slides/slide3.xml");
        assert!(dark.contains("102A20"), "{dark}");
        assert!(
            dark.contains("showMasterSp=\"0\""),
            "the master's logo is left off: {dark}"
        );
        assert_eq!(
            dark.contains("<a:blip"),
            brand == "northwind",
            "the logo for dark slides, or none: {dark}"
        );
        openings.push(part(&bytes, "ppt/slides/slide1.xml"));

        let pdf = export(v, json!({"path": deck["note"], "format": "pdf"}))
            .await
            .unwrap();
        assert!(file(v, &pdf).starts_with(b"%PDF"));
    }
    assert!(
        openings[0].contains("<p:bg>"),
        "a dark opening: {}",
        openings[0]
    );
    assert!(
        !openings[1].contains("<p:bg>") && openings[1].contains("<a:blip"),
        "no logo for dark slides, so the opening is white: {}",
        openings[1]
    );
}

#[tokio::test]
async fn a_brand_is_changed_or_taken_off_at_export_and_a_wrong_name_changes_nothing() {
    let vault = vault();
    let v = vault.path();
    let doc = create(
        v,
        json!({"kind": "doc", "title": "Brief", "content": DOC, "brand": "northwind"}),
    )
    .await
    .unwrap();
    let rel = doc["note"].as_str().unwrap();
    let read = || std::fs::read_to_string(v.join(rel)).unwrap();

    let before = read();
    let wrong = export(
        v,
        json!({"path": rel, "format": "docx", "brand": "fabrikam"}),
    )
    .await
    .unwrap_err();
    assert!(format!("{wrong:#}").contains("contoso"), "{wrong:#}");
    assert_eq!(read(), before);

    export(
        v,
        json!({"path": rel, "format": "docx", "brand": "contoso"}),
    )
    .await
    .unwrap();
    assert!(read().contains("suite_brand: contoso"), "{}", read());
    let plain = export(v, json!({"path": rel, "format": "docx", "brand": "none"}))
        .await
        .unwrap();
    assert!(!read().contains("suite_brand"), "{}", read());
    let bytes = file(v, &plain);
    assert!(!names(&bytes).iter().any(|n| n.starts_with("word/media/")));
}

#[tokio::test]
async fn an_unknown_brand_leaves_no_note_behind() {
    let vault = vault();
    let made = create(
        vault.path(),
        json!({"kind": "doc", "title": "Orphan", "content": DOC, "brand": "fabrikam"}),
    )
    .await;
    assert!(made.is_err());
    let office = vault.path().join("Notebooks/Office");
    let left = std::fs::read_dir(office).map_or(0, |d| d.count());
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_kit_with_no_logo_or_an_absent_font_is_named_in_the_warnings() {
    let vault = vault();
    let v = vault.path();
    let doc = create(
        v,
        json!({"kind": "doc", "title": "Brief", "content": DOC, "brand": "bare"}),
    )
    .await
    .unwrap();
    let out = export(v, json!({"path": doc["note"], "format": "pdf"}))
        .await
        .unwrap();
    let warned = out["warnings"].to_string();
    assert!(
        warned.contains("no logo") && warned.contains("No Such Font"),
        "{warned}"
    );
}

#[tokio::test]
async fn a_sheet_takes_the_brands_colours() {
    let vault = vault();
    let v = vault.path();
    let sheet = create(
        v,
        json!({"kind": "sheet", "title": "Budget", "brand": "northwind", "sheets": [{
            "name": "Costs",
            "columns": [{"name": "item"}, {"name": "cost", "type": "int"}],
            "rows": [["Sand", 1200]]
        }]}),
    )
    .await
    .unwrap();
    let out = export(v, json!({"path": sheet["note"], "format": "xlsx"}))
        .await
        .unwrap();
    let styles = part(&file(v, &out), "xl/styles.xml");
    assert!(styles.contains("207A2C"), "{styles}");
}

#[tokio::test]
async fn a_document_that_names_no_brand_gets_the_one_its_title_or_folder_points_at() {
    let v = vault();
    let by_title = create(
        v.path(),
        json!({"kind": "doc", "title": "Contoso impact report", "content": DOC}),
    )
    .await
    .unwrap();
    assert_eq!(by_title["brand"], "contoso", "{by_title}");
    assert!(by_title["brand_why"].as_str().unwrap().contains("`none`"));
    assert!(by_title["next"].as_str().unwrap().contains("office_export"));
    let note = std::fs::read_to_string(v.path().join(by_title["note"].as_str().unwrap())).unwrap();
    assert!(note.contains("suite_brand: contoso"), "{note}");

    let by_folder = create(
        v.path(),
        json!({"kind": "doc", "title": "March plan", "folder": "Notebooks/Projects/Northwind", "content": DOC}),
    )
    .await
    .unwrap();
    assert_eq!(by_folder["brand"], "northwind", "{by_folder}");

    let refused = create(
        v.path(),
        json!({"kind": "doc", "title": "Contoso gossip", "brand": "none", "content": DOC}),
    )
    .await
    .unwrap();
    assert!(refused.get("brand").is_none() && refused.get("brand_kits").is_none());
    let note = std::fs::read_to_string(v.path().join(refused["note"].as_str().unwrap())).unwrap();
    assert!(!note.contains("suite_brand"), "{note}");

    let own = create(
        v.path(),
        json!({"kind": "doc", "title": "Groceries", "content": DOC}),
    )
    .await
    .unwrap();
    assert!(own.get("brand").is_none());
    assert_eq!(own["brand_kits"], json!(["bare", "contoso", "northwind"]));
}
