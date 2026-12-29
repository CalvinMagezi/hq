//! Export a note that lives in a vault: resolve, clean, render.
//!
//! This is the seam the CLI, the agent tool and the web route share, so a note
//! is prepared and styled the same way whichever door it came through.

use std::path::Path;

use hq_convert::brand::BrandKit;
use hq_convert::note_pdf::prepare_note_with;

use crate::brand_look::BrandLook;
use crate::doc::Document;
use crate::error::ExportError;
use crate::formats::{ExportOptions, Format, Output, export};
use crate::render::RenderOptions;
use crate::theme::Theme;

/// A finished export of a vault note.
#[derive(Debug, Clone)]
pub struct NoteExport {
    pub title: String,
    pub output: Output,
}

/// Whether `HQ_PDF_ENGINE` asks for one of the older external PDF engines
/// (`chromium`, `weasyprint`, `xelatex`) instead of the built-in renderer.
fn legacy_pdf_engine_requested() -> bool {
    std::env::var("HQ_PDF_ENGINE").is_ok_and(|v| !v.trim().is_empty())
}

/// Export `note_abs` (a file inside `vault`) in `format`.
///
/// Rendering is CPU work and runs on a blocking thread. `languages` only
/// matters for [`Format::Code`].
pub async fn export_note(
    vault: &Path,
    note_abs: &Path,
    format: Format,
    brand: Option<&BrandKit>,
    languages: &[String],
) -> Result<NoteExport, ExportError> {
    if format == Format::Pdf && legacy_pdf_engine_requested() {
        return legacy_pdf(vault, note_abs, brand).await;
    }
    let (vault, note_abs) = (vault.to_path_buf(), note_abs.to_path_buf());
    let (brand, languages) = (brand.cloned(), languages.to_vec());
    // A note that trips the renderer fails its export; it does not end HQ.
    tokio::task::spawn_blocking(move || {
        hq_panics::guarded(|| {
            export_note_blocking(&vault, &note_abs, format, brand.as_ref(), &languages)
        })
    })
    .await
    .map_err(|e| ExportError::Render(format!("export task failed: {e}")))?
}

/// How a PDF or a page picture of a note is drawn beyond what the note says: pages on their side
/// (a sheet), and a brand colour in place of the house blue.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageLook {
    pub landscape: bool,
    /// Six hex digits, as [`crate::hex6`] gives them.
    pub accent: Option<String>,
    /// A cover page (`suite_cover`): the lines under the title, separated by `|`; empty for a
    /// cover with the title alone. `None` for no cover.
    pub cover: Option<String>,
    /// A table of contents after the title (`suite_toc`).
    pub toc: bool,
    /// Plain text at the top of every page (`suite_header`). Empty for none.
    pub header: String,
    /// A letter, a one-pager or an ordinary document (`suite_layout`).
    pub layout: crate::Layout,
}

impl PageLook {
    fn theme(&self, base: Theme) -> Theme {
        Theme {
            landscape: self.landscape,
            cover: self.cover.clone(),
            toc: self.toc,
            header: self.header.clone(),
            layout: self.layout,
            accent: self
                .accent
                .as_deref()
                .and_then(crate::hex6)
                .map_or(base.accent.clone(), |c| format!("#{c}")),
            ..base
        }
    }
}

/// The theme for a note: the kit the caller names, else the brand the note says it is for.
fn brand_theme(vault: &Path, raw: &str, brand: Option<&BrandKit>) -> Result<Theme, ExportError> {
    if let Some(kit) = brand {
        return Ok(Theme::from_brand(kit));
    }
    BrandLook::of_note(vault, raw)
        .map(|look| look.map(Theme::branded).unwrap_or_default())
        .map_err(|e| ExportError::Unsupported(e.to_string()))
}

/// The synchronous form of [`export_note`], for callers already off the
/// async runtime.
pub fn export_note_blocking(
    vault: &Path,
    note_abs: &Path,
    format: Format,
    brand: Option<&BrandKit>,
    languages: &[String],
) -> Result<NoteExport, ExportError> {
    let raw = std::fs::read_to_string(note_abs)?;
    export_note_text(vault, note_abs, &raw, format, brand, languages)
}

/// Like [`export_note_blocking`], for a note whose text the caller has already prepared (for
/// example with its typed blocks written out as tables). `note_abs` still says where the note
/// lives, so its title, relative links and pictures resolve as they would for the file.
pub fn export_note_text(
    vault: &Path,
    note_abs: &Path,
    raw: &str,
    format: Format,
    brand: Option<&BrandKit>,
    languages: &[String],
) -> Result<NoteExport, ExportError> {
    export_note_text_with(
        vault,
        note_abs,
        raw,
        format,
        brand,
        languages,
        &PageLook::default(),
    )
}

/// [`export_note_text`] with the PDF's pages on their side (`landscape`), for a sheet or any note
/// whose tables are wide.
pub fn export_note_text_with(
    vault: &Path,
    note_abs: &Path,
    raw: &str,
    format: Format,
    brand: Option<&BrandKit>,
    languages: &[String],
    look: &PageLook,
) -> Result<NoteExport, ExportError> {
    let stem = note_abs
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Note".to_owned());
    let note_dir = note_abs.parent().unwrap_or(vault);
    // Callouts are kept as written: this renderer draws them as real boxes.
    let prepared = prepare_note_with(raw, &stem, note_dir, vault, true);
    let doc = Document::from_markdown(prepared.title.clone(), &prepared.markdown);
    let opts = ExportOptions {
        render: RenderOptions {
            theme: look.theme(brand_theme(vault, raw, brand)?),
            asset_root: Some(vault.to_path_buf()),
            ..Default::default()
        },
        languages: languages.to_vec(),
    };
    let output = export(&doc, format, &opts)?;
    Ok(NoteExport {
        title: prepared.title,
        output,
    })
}

/// The note as the pages its PDF has, as PNGs: the first `max_pages` of them and the page count.
/// `raw` is prepared the way [`export_note_text_with`] prepares it. This is how a note looks
/// printed, so a caller that can look at a picture can check it before sending the PDF.
pub fn note_pages_png(
    vault: &Path,
    note_abs: &Path,
    raw: &str,
    look: &PageLook,
    pixels_per_pt: f64,
    max_pages: usize,
) -> Result<(Vec<Vec<u8>>, usize), ExportError> {
    let stem = note_abs
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Note".to_owned());
    let note_dir = note_abs.parent().unwrap_or(vault);
    let prepared = prepare_note_with(raw, &stem, note_dir, vault, true);
    let doc = Document::from_markdown(prepared.title.clone(), &prepared.markdown);
    let opts = crate::render::RenderOptions {
        theme: look.theme(brand_theme(vault, raw, None)?),
        asset_root: Some(vault.to_path_buf()),
        ..Default::default()
    };
    crate::render::pages_png(&doc, &opts, pixels_per_pt, max_pages)
}

async fn legacy_pdf(
    vault: &Path,
    note_abs: &Path,
    brand: Option<&BrandKit>,
) -> Result<NoteExport, ExportError> {
    use hq_convert::types::ConvertError;
    let (info, bytes) = hq_convert::note_pdf::export_note_pdf_bytes(vault, note_abs, brand)
        .await
        .map_err(|e| match e {
            ConvertError::NoPdfEngine | ConvertError::PandocNotFound => {
                ExportError::Unavailable(e.to_string())
            }
            other => ExportError::Render(other.to_string()),
        })?;
    Ok(NoteExport {
        title: info.title,
        output: Output {
            bytes,
            mime: "application/pdf",
            extension: "pdf".to_owned(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault_with_note(body: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let v = tempfile::tempdir().unwrap();
        let dir = v.path().join("Notebooks/Inbox");
        std::fs::create_dir_all(&dir).unwrap();
        let note = dir.join("Plan.md");
        std::fs::write(&note, body).unwrap();
        (v, note)
    }

    const NOTE: &str = "---\ntitle: Quarterly plan\ntags: [a]\n---\n# Quarterly plan\n\nSee [[Other note|the other one]].\n\n> [!tip] Remember\n> Bring forms.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";

    #[test]
    fn html_export_cleans_the_note_and_keeps_callouts_as_boxes() {
        let (v, note) = vault_with_note(NOTE);
        let out = export_note_blocking(v.path(), &note, Format::Html, None, &[]).unwrap();
        assert_eq!(out.title, "Quarterly plan");
        let html = String::from_utf8(out.output.bytes).unwrap();
        assert!(!html.contains("tags:"), "frontmatter must be dropped");
        assert!(!html.contains("[["), "wikilinks become plain text");
        assert!(html.contains("the other one"));
        assert!(
            html.contains("class=\"callout\""),
            "callout must survive: {html}"
        );
        assert_eq!(
            html.matches("Quarterly plan").count(),
            2,
            "title once in <title>, once as h1"
        );
    }

    const CHART_NOTE: &str = "# Prices\n\n<div style=\"x\"><svg viewBox=\"0 0 100 50\" role=\"img\" aria-label=\"Bar chart\" onload=\"alert(1)\"><script>alert(1)</script><foreignObject><p>x</p></foreignObject><rect x=\"1\" y=\"2\" width=\"30\" height=\"40\" fill=\"#336\" style=\"fill:url(http://e.example/a)\"/><text x=\"2\" y=\"9\">bar chart</text><image href=\"https://e.example/i.png\"/></svg></div>\n\nAfter.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";

    #[test]
    fn html_export_keeps_an_inline_svg_chart_and_nothing_unsafe() {
        let (v, note) = vault_with_note(CHART_NOTE);
        let out = export_note_blocking(v.path(), &note, Format::Html, None, &[]).unwrap();
        let html = String::from_utf8(out.output.bytes).unwrap();
        assert!(
            html.contains("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 50\""),
            "{html}"
        );
        assert!(html.contains("<rect x=\"1\""), "{html}");
        assert!(html.contains("bar chart</text>"), "{html}");
        for bad in [
            "<script",
            "foreignObject",
            "onload",
            "url(",
            "e.example",
            "<image",
            "alert",
        ] {
            assert!(!html.contains(bad), "{bad} survived: {html}");
        }
        assert!(html.contains("<table>"), "other content is kept");
    }

    #[test]
    fn a_chart_note_still_exports_to_every_other_format() {
        let (v, note) = vault_with_note(CHART_NOTE);
        for format in [
            Format::Pdf,
            Format::Docx,
            Format::Md,
            Format::Csv,
            Format::Jira,
        ] {
            let out = export_note_blocking(v.path(), &note, format, None, &[]).unwrap();
            assert!(!out.output.bytes.is_empty(), "{format:?}");
        }
    }

    #[test]
    fn frontmatter_never_leaks_into_any_text_format() {
        let raw = "\n---\nnoteType: research\ntitle: X\nfileName: Y\ncreated: 2026-11-20\ncurrency: UGX\n---\n\n# Heading\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let (v, note) = vault_with_note(raw);
        for format in [
            Format::Html,
            Format::Md,
            Format::Docx,
            Format::Pdf,
            Format::Csv,
        ] {
            let out = export_note_blocking(v.path(), &note, format, None, &[]).unwrap();
            assert_eq!(out.title, "X", "{format:?}");
            let text = String::from_utf8_lossy(&out.output.bytes);
            assert!(!text.contains("noteType"), "{format:?} leaked frontmatter");
        }
    }

    #[test]
    fn table_export_reads_the_table() {
        let (v, note) = vault_with_note(NOTE);
        let out = export_note_blocking(v.path(), &note, Format::Csv, None, &[]).unwrap();
        assert_eq!(out.output.extension, "csv");
        assert_eq!(String::from_utf8(out.output.bytes).unwrap(), "a,b\n1,2\n");
    }

    #[test]
    fn images_outside_the_vault_are_never_embedded() {
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.png");
        std::fs::write(&secret, b"\x89PNGsecret").unwrap();
        let (v, note) = vault_with_note(&format!("![x]({})\n", secret.display()));
        let out = export_note_blocking(v.path(), &note, Format::Html, None, &[]).unwrap();
        let html = String::from_utf8(out.output.bytes).unwrap();
        assert!(!html.contains("data:image"), "{html}");
    }

    #[tokio::test]
    async fn async_export_matches_the_blocking_one() {
        let (v, note) = vault_with_note(NOTE);
        let out = export_note(v.path(), &note, Format::Md, None, &[])
            .await
            .unwrap();
        assert!(
            String::from_utf8(out.output.bytes)
                .unwrap()
                .starts_with("# Quarterly plan")
        );
    }

    #[tokio::test]
    async fn native_pdf_is_a_real_pdf() {
        let (v, note) = vault_with_note(NOTE);
        // Guard against a developer shell that forces a legacy engine.
        if legacy_pdf_engine_requested() {
            return;
        }
        let out = export_note(v.path(), &note, Format::Pdf, None, &[])
            .await
            .unwrap();
        assert!(out.output.bytes.starts_with(b"%PDF-"));
        assert_eq!(out.output.mime, "application/pdf");
    }
}
