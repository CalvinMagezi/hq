//! Written templates through `office_create` and `office_export`. The companies are made up.

use std::path::Path;

use serde_json::{Value, json};

use super::*;

const LETTER: &str = "The Head Teacher\nExample Primary School\nKampala\n\nDear Sir or Madam,\n\n**School visit in March**\n\nWe would like to visit on Tuesday 2 March to set up the new register.\n\nYours faithfully,\n\nA. Sample\nDirector";

fn vault() -> tempfile::TempDir {
    let vault = tempfile::tempdir().unwrap();
    let dir = vault.path().join("Notebooks/Projects/Northwind/Branding");
    std::fs::create_dir_all(dir.join("Assets")).unwrap();
    std::fs::create_dir_all(dir.join("Templates")).unwrap();
    std::fs::write(
        dir.join("brand-kit.md"),
        "```yaml\nbrand: northwind\nname: Northwind Traders\nprimary_color: \"#207A2C\"\nfont: Poppins\nlogo_light: Assets/logo.png\ncontact:\n  - Plot 1, Example Road, Kampala\n  - hello@example.com\n```\n",
    )
    .unwrap();
    image::RgbaImage::from_pixel(600, 200, image::Rgba([10, 120, 60, 255]))
        .save(dir.join("Assets/logo.png"))
        .unwrap();
    vault
}

async fn create(vault: &Path, args: Value) -> Result<Value> {
    create_author_tools(vault.to_path_buf(), None)[0]
        .execute(args)
        .await
}

async fn export(vault: &Path, note: &Value, format: &str) -> (Value, Vec<u8>) {
    let out = create_author_tools(vault.to_path_buf(), None)[1]
        .execute(json!({"path": note, "format": format}))
        .await
        .unwrap();
    let file = std::fs::read(vault.join(out["files"][0]["path"].as_str().unwrap())).unwrap();
    (out, file)
}

/// Every part of a Word file whose name starts with `start`, one after the other.
fn parts(docx: &[u8], start: &str) -> Vec<String> {
    use std::io::Read as _;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(docx)).unwrap();
    (0..zip.len())
        .filter_map(|i| {
            let mut f = zip.by_index(i).unwrap();
            let name = f.name().unwrap().into_owned();
            (name.starts_with(start) && name.ends_with(".xml")).then(|| {
                let mut text = String::new();
                f.read_to_string(&mut text).unwrap();
                text
            })
        })
        .collect()
}

#[tokio::test]
async fn a_letter_has_the_letterhead_its_date_and_no_title() {
    let v = vault();
    let made = create(
        v.path(),
        json!({"template": "letter", "title": "Visit letter", "brand": "northwind", "content": LETTER}),
    )
    .await
    .unwrap();
    assert!(made["not_in_content"].is_null(), "{made}");
    let (out, docx) = export(v.path(), &made["note"], "docx").await;
    assert!(out["warnings"].is_null() && out["checked"] == true, "{out}");
    let body = &parts(&docx, "word/document")[0];
    assert!(!body.contains("Visit letter"), "a letter prints no title");
    assert!(body.contains(&chrono::Local::now().format("%-d %B %Y").to_string()));
    assert!(body.contains("w:titlePg"), "{body}");
    let head = parts(&docx, "word/header")
        .into_iter()
        .find(|h| h.contains("hello@example.com"))
        .expect("the contact lines are in a header");
    assert!(head.contains("<a:blip"), "beside the logo: {head}");
    let (out, pdf) = export(v.path(), &made["note"], "pdf").await;
    assert!(
        out["warnings"].is_null() && pdf.starts_with(b"%PDF"),
        "{out}"
    );
}

#[tokio::test]
async fn an_outline_says_what_to_write_and_is_refused_until_it_is_written() {
    let v = vault();
    let made = create(
        v.path(),
        json!({"template": "proposal", "title": "Forms for a school"}),
    )
    .await
    .unwrap();
    let first = &made["to_write"][1];
    assert_eq!(first["part"], "Summary", "{made}");
    assert!(first["write"].as_str().unwrap().contains("sentences"));
    assert_eq!(made["standard_text"], json!(["Agreement"]));
    let (out, _) = export(v.path(), &made["note"], "pdf").await;
    assert_eq!(out["checked"], false, "{out}");
    let text = std::fs::read_to_string(v.path().join(made["note"].as_str().unwrap())).unwrap();
    assert!(text.contains("suite_cover: "), "{text}");

    let plain = create(
        v.path(),
        json!({"template": "proposal", "title": "No cover", "cover": false, "content": "## Summary\n\nA short one."}),
    )
    .await
    .unwrap();
    let text = std::fs::read_to_string(v.path().join(plain["note"].as_str().unwrap())).unwrap();
    assert!(!text.contains("suite_cover"), "{text}");
    assert!(
        plain["not_in_content"]
            .as_array()
            .unwrap()
            .contains(&json!("Price"))
    );
}

#[tokio::test]
async fn a_company_template_is_offered_used_and_its_guidance_is_not_quoted() {
    let v = vault();
    let dir = v
        .path()
        .join("Notebooks/Projects/Northwind/Branding/Templates");
    std::fs::write(
        dir.join("quotation.md"),
        "---\nsuite_layout: one-pager\n---\n## Items\n\n<!-- write: Secret guidance. -->\n\n## Payment\n\nHalf on signing.\n",
    )
    .unwrap();
    let tools = create_author_tools(v.path().to_path_buf(), None);
    let offered = tools[0].parameters()["properties"]["template"]["enum"].clone();
    assert!(
        offered.as_array().unwrap().contains(&json!("quotation")),
        "{offered}"
    );
    let made = create(
        v.path(),
        json!({"template": "quotation", "title": "Pumps", "brand": "northwind"}),
    )
    .await
    .unwrap();
    assert_eq!(made["to_write"], json!(["Items"]), "{made}");
    assert!(!made.to_string().contains("Secret guidance"), "{made}");
    assert!(
        made["template_note"]
            .as_str()
            .unwrap()
            .ends_with("quotation.md")
    );
}

#[tokio::test]
async fn a_one_pager_that_runs_over_is_named() {
    let v = vault();
    let long = format!(
        "## Where things stand\n\n{}",
        "Words that go on and on. ".repeat(260)
    );
    let short = "## Where things stand\n\n- Two schools use it.";
    for (content, fits) in [(short.to_string(), true), (long, false)] {
        let made = create(
            v.path(),
            json!({"template": "one-pager", "title": "Forms", "brand": "northwind", "content": content}),
        )
        .await
        .unwrap();
        let (out, docx) = export(v.path(), &made["note"], "docx").await;
        assert_eq!(out["checked"], fits, "{out}");
        assert_eq!(
            out["warnings"].to_string().contains("one-pager"),
            !fits,
            "{out}"
        );
        let foot = parts(&docx, "word/footer").concat();
        assert!(
            foot.contains("Example Road") && foot.contains("hello@example.com"),
            "{foot}"
        );
    }
}
