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
