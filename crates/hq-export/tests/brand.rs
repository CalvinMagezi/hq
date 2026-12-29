//! A note that names its brand is exported in it. The brand is made up.

use hq_export::{Format, export_note_text};

fn vault() -> tempfile::TempDir {
    let vault = tempfile::tempdir().unwrap();
    let dir = vault.path().join("Notebooks/Projects/Northwind/Branding");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("brand.yaml"),
        "brand: northwind\nprimary_color: \"#0B6E4F\"\nfont: Poppins\nlogo_light: logo.svg\ntitle_rule: \"#D9A441\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("logo.svg"),
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 80"><rect width="200" height="80" fill="#0b6e4f"/></svg>"##,
    )
    .unwrap();
    vault
}

fn run(vault: &std::path::Path, raw: &str, format: Format) -> Result<Vec<u8>, String> {
    let note = vault.join("Notebooks/Plan.md");
    export_note_text(vault, &note, raw, format, None, &[])
        .map(|e| e.output.bytes)
        .map_err(|e| e.to_string())
}

const NOTE: &str = "---\nsuite_brand: northwind\n---\n# Plan\n\nWords.\n";

#[test]
fn a_web_page_and_a_pdf_carry_the_brand_the_note_names() {
    let vault = vault();
    let html = String::from_utf8(run(vault.path(), NOTE, Format::Html).unwrap()).unwrap();
    assert!(html.contains("data:image/png;base64,"), "the logo: {html}");
    assert!(
        html.contains("Poppins") && html.contains("0B6E4F"),
        "{html}"
    );

    let pdf = run(vault.path(), NOTE, Format::Pdf).unwrap();
    let plain = run(vault.path(), "# Plan\n\nWords.\n", Format::Pdf).unwrap();
    let named = |pdf: &[u8]| String::from_utf8_lossy(pdf).contains("Poppins");
    assert!(named(&pdf) && !named(&plain));
}

#[test]
fn a_brand_that_cannot_be_read_stops_the_export_instead_of_making_a_plain_file() {
    let vault = vault();
    let raw = NOTE.replace("northwind", "fabrikam");
    let error = run(vault.path(), &raw, Format::Docx).unwrap_err();
    assert!(
        error.contains("fabrikam") && error.contains("northwind"),
        "{error}"
    );
}

/// Every header, footer and body part of a Word file, by name.
fn word_parts(docx: Vec<u8>) -> Vec<(String, String)> {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(docx)).unwrap();
    (0..zip.len())
        .filter_map(|i| {
            let mut f = zip.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            let wanted = ["word/header", "word/footer", "word/document"];
            wanted.iter().any(|w| name.starts_with(w)).then(|| {
                let mut s = String::new();
                f.read_to_string(&mut s).unwrap();
                (name, s)
            })
        })
        .collect()
}

#[test]
fn a_letter_has_its_letterhead_on_the_first_page_and_no_title_or_number_there() {
    let vault = vault();
    let kit = vault
        .path()
        .join("Notebooks/Projects/Northwind/Branding/brand.yaml");
    let yaml = std::fs::read_to_string(&kit).unwrap();
    std::fs::write(&kit, yaml + "contact:\n  - 1 Example Road\n").unwrap();
    let raw = NOTE.replace(
        "Words.",
        "The Head\nExample School\n\nYours faithfully,\n\nA. Sample",
    );
    let look = hq_export::PageLook {
        layout: hq_export::Layout::Letter,
        ..Default::default()
    };
    for (raw, branded) in [
        (raw.clone(), true),
        (raw.replace("suite_brand", "x"), false),
    ] {
        let made = hq_export::export_note_text_with(
            vault.path(),
            &vault.path().join("Notebooks/Plan.md"),
            &raw,
            Format::Docx,
            None,
            &[],
            &look,
        )
        .unwrap();
        let parts = word_parts(made.output.bytes);
        let body = &parts.iter().find(|p| p.0 == "word/document.xml").unwrap().1;
        assert!(body.contains("<w:titlePg"), "{body}");
        assert!(!body.contains(">Plan<"), "no title: {body}");
        assert!(body.contains("<w:br"), "line breaks are kept: {body}");
        let heads = parts.iter().filter(|p| p.0.starts_with("word/header"));
        assert_eq!(
            heads.filter(|p| p.1.contains("1 Example Road")).count(),
            usize::from(branded)
        );
        let feet: Vec<_> = parts
            .iter()
            .filter(|p| p.0.starts_with("word/footer"))
            .collect();
        let numbered = feet.iter().filter(|p| p.1.contains("PAGE")).count();
        assert_eq!((feet.len(), numbered), (2, 1), "{feet:?}");
    }
}
