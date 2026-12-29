//! A note as the pages a person would see: PNGs of its slides, pages or sheet, drawn locally by the
//! same engine that writes the PDF. This is what `office_export` returns for `png` on a deck, a
//! document or a sheet: the owner sees the result on a phone with no Office app, and an agent that
//! can read a picture (Claude Code, Codex) opens the files and checks the layout before it sends
//! anything on. It is a close look, not the pixels Word, Excel or PowerPoint draw.

use std::path::Path;

use anyhow::{Context, Result};
use hq_suite_md::{Document, frontmatter};
use hq_suite_store::SuitePaths;

/// What a look at a note found.
#[derive(Debug)]
pub struct Looked {
    /// `slides`, `doc` or `sheet`.
    pub kind: String,
    /// The first pages, as PNG bytes.
    pub images: Vec<Vec<u8>>,
    /// Pages in all (slides, printed pages).
    pub pages: usize,
    /// Faults the layout measured (a slide that did not fit).
    pub warnings: Vec<String>,
}

/// How the PDF and the page pictures of a note are drawn: the brand colour its frontmatter names
/// (`suite_accent`), and landscape pages when asked.
pub fn page_look(text: &str, landscape: bool) -> hq_export::PageLook {
    let doc = Document::parse(text);
    let (meta, _) = hq_suite_md::SuiteMeta::read(doc.frontmatter());
    hq_export::PageLook {
        landscape,
        accent: meta.accent,
        cover: meta.cover,
        toc: meta.toc.unwrap_or(false),
        header: meta.header.unwrap_or_default(),
        layout: meta
            .layout
            .map(|l| hq_export::Layout::parse(l.as_str()))
            .unwrap_or_default(),
    }
}

/// The `suite_kind` a note declares, as written.
pub fn declared_kind(text: &str) -> Option<String> {
    let doc = Document::parse(text);
    frontmatter::get(doc.frontmatter(), "suite_kind")
}

/// The kind a note declares, with `doc` for a note that declares none.
pub fn kind_of(text: &str) -> String {
    let doc = Document::parse(text);
    match frontmatter::get(doc.frontmatter(), "suite_kind").as_deref() {
        Some("slides") => "slides".into(),
        Some("sheet" | "dashboard") => "sheet".into(),
        _ => "doc".into(),
    }
}

/// Renders up to `max_pages` pages of the note at `note_rel`.
pub fn render(vault: &Path, note_rel: &str, max_pages: usize) -> Result<Looked> {
    let paths = SuitePaths::new(vault);
    let abs = paths.resolve(note_rel)?;
    let text =
        std::fs::read_to_string(&abs).with_context(|| format!("{note_rel} cannot be read"))?;
    let kind = kind_of(&text);
    let (images, pages, mut warnings) = match kind.as_str() {
        "slides" => crate::docs::slides_pngs(vault, &abs, max_pages)?,
        "sheet" => {
            let prepared = crate::snapshot::prepare(vault, note_rel)?;
            let (images, pages) = hq_export::note_pages_png(
                vault,
                &abs,
                &prepared.text,
                &page_look(&text, prepared.landscape),
                1.4,
                max_pages,
            )
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            (images, pages, Vec::new())
        }
        _ => {
            let (images, pages) = hq_export::note_pages_png(
                vault,
                &abs,
                &text,
                &page_look(&text, false),
                1.4,
                max_pages,
            )
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            (images, pages, Vec::new())
        }
    };
    if kind != "slides"
        && let Some(brand) = hq_export::BrandLook::of_note(vault, &text)?
    {
        warnings.extend(brand.gaps(true));
    }
    if pages > images.len() {
        warnings.push(format!(
            "Only the first {} of {pages} pages are shown.",
            images.len()
        ));
    }
    Ok(Looked {
        kind,
        images,
        pages,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault_with(rel: &str, text: &str) -> tempfile::TempDir {
        let v = tempfile::tempdir().unwrap();
        let path = v.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        v
    }

    fn is_png(b: &[u8]) -> bool {
        b.starts_with(&[0x89, b'P', b'N', b'G'])
    }

    #[test]
    fn a_deck_is_a_picture_per_slide_a_document_a_picture_per_page_and_a_sheet_one_landscape_page()
    {
        let deck = "---\ntitle: D\nsuite_kind: slides\n---\n\n## One\n\n- a\n\n## Two\n\n- b\n";
        let v = vault_with("Notebooks/Office/D.md", deck);
        let l = render(v.path(), "Notebooks/Office/D.md", 6).unwrap();
        assert_eq!((l.kind.as_str(), l.pages, l.images.len()), ("slides", 3, 3));
        assert!(l.images.iter().all(|i| is_png(i)) && l.warnings.is_empty());

        let doc = "---\ntitle: R\nsuite_kind: doc\n---\n\n## Intro\n\nHello there.\n";
        let v = vault_with("Notebooks/Office/R.md", doc);
        let l = render(v.path(), "Notebooks/Office/R.md", 6).unwrap();
        assert_eq!((l.kind.as_str(), l.pages), ("doc", 1));
        assert!(is_png(&l.images[0]));

        let sheet = "---\ntitle: S\nsuite_kind: sheet\n---\n\n```sheet name=Stock types=\"text,int\"\n| item | qty |\n|---|---|\n| Sugar | 4 |\n```\n";
        let v = vault_with("Notebooks/Office/S.md", sheet);
        let l = render(v.path(), "Notebooks/Office/S.md", 6).unwrap();
        assert_eq!(l.kind, "sheet");
        let (w, h) = {
            let d = image::load_from_memory(&l.images[0]).unwrap();
            (d.width(), d.height())
        };
        assert!(w > h, "a sheet is printed on its side: {w}x{h}");
    }

    #[test]
    fn pages_beyond_the_limit_are_counted_not_drawn() {
        let slides: String = (0..5).map(|i| format!("## S{i}\n\n- x\n\n")).collect();
        let v = vault_with(
            "Notebooks/Office/D.md",
            &format!("---\ntitle: D\nsuite_kind: slides\n---\n\n{slides}"),
        );
        let l = render(v.path(), "Notebooks/Office/D.md", 2).unwrap();
        assert_eq!((l.images.len(), l.pages), (2, 6));
        assert!(l.warnings[0].contains("first 2 of 6"), "{:?}", l.warnings);
    }
}
