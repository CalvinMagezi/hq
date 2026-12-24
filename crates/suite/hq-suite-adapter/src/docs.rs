//! `hq suite docx`, `hq suite pptx` and `hq suite check`: a record as a Word file, a slides note as
//! a PowerPoint file, and the check that the suite's own render reads back as the same record.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use hq_suite_md::{Document, frontmatter};
use hq_suite_store::{SuitePaths, fsx};

use crate::shrink::vault_relative;

/// The largest file `hq suite check` reads, the same cap the shrink applies to a document.
const MAX_CHECK_BYTES: u64 = 64 * 1024 * 1024;

/// A note read for rendering: where it is, its title and its body without the frontmatter.
struct NoteForRender {
    rel: String,
    title: String,
    body: String,
    /// What the frontmatter asks of a Word file (`suite_toc`, `suite_header`, `suite_brand`).
    docx: hq_suite_docs::DocxOptions,
}

fn read_note(vault: &Path, note: &Path) -> Result<NoteForRender> {
    let rel = vault_relative(vault, note)?;
    if !rel.ends_with(".md") {
        bail!("{rel} is not a note (a .md file)");
    }
    let paths = SuitePaths::new(vault);
    let text = std::fs::read_to_string(paths.resolve(&rel)?)
        .with_context(|| format!("{rel} cannot be read"))?;
    let doc = Document::parse(&text);
    let title = frontmatter::get(doc.frontmatter(), "title").unwrap_or_else(|| {
        rel.rsplit('/')
            .next()
            .unwrap_or(&rel)
            .trim_end_matches(".md")
            .to_string()
    });
    // Review comments never reach a rendered file, and `[[Projects/Kitende]]` reads as "Kitende".
    let body = plain_links(vault, &rel, &hq_suite_md::strip_comments(body_of(&text)));
    let docx = hq_suite_docs::DocxOptions {
        brand: hq_export::BrandLook::of_note(vault, &text)?,
        ..hq_suite_docs::DocxOptions::from_frontmatter(doc.frontmatter())
    };
    Ok(NoteForRender {
        rel,
        title,
        body,
        docx,
    })
}

fn plain_links(vault: &Path, rel: &str, body: &str) -> String {
    let dir = rel.rsplit_once('/').map_or("", |(d, _)| d);
    hq_convert::note_pdf::plain_links(body, &vault.join(dir), vault)
}

/// Where a render goes: the path asked for, or beside the note with the extension changed. Never a
/// file that is already there.
fn target_for(vault: &Path, rel: &str, out: Option<&Path>, extension: &str) -> Result<PathBuf> {
    let target = match out {
        Some(p) => p.to_path_buf(),
        None => SuitePaths::new(vault)
            .resolve(&format!("{}.{extension}", rel.trim_end_matches(".md")))?,
    };
    if target.exists() {
        bail!(
            "{} already exists; choose another name with --out",
            target.display()
        );
    }
    Ok(target)
}

/// `hq suite docx <note> [--out file]`: the note as a Word file, pictures included. Without `out`
/// the file is written beside the note, named after it, and never replaces one that is there.
pub fn render(vault: &Path, note: &Path, out: Option<&Path>) -> Result<PathBuf> {
    let n = read_note(vault, note)?;
    let dir = n.rel.rsplit_once('/').map_or("", |(d, _)| d);
    // Sheets, tiles and plots are written out as tables, numbers and charts, as the PDF does it.
    let body = if n.body.contains("```") || n.body.contains("~~~") {
        let shown = crate::snapshot::prepare(vault, &n.rel)?.text;
        plain_links(vault, &n.rel, body_of(&shown))
    } else {
        n.body.clone()
    };
    let rebased = hq_suite_docs::rebase_pictures_in(&body, dir, vault);
    let bytes = hq_suite_docs::render_docx_with(&n.title, &rebased, Some(vault), &n.docx)?;
    let target = target_for(vault, &n.rel, out, "docx")?;
    fsx::atomic_write(&target, &bytes)?;
    Ok(target)
}

/// Largest picture file and decoded size a slide takes.
const MAX_PICTURE_BYTES: u64 = 25 * 1024 * 1024;
const MAX_PICTURE_PIXELS: u64 = 40_000_000;
const PICTURE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

/// A picture a slide links, as PNG: only a file inside the vault, only a known image type, size
/// and pixel caps, never anything remote. The suite's pictures are WebP, which PowerPoint does not
/// reliably open, so every picture is decoded and written as PNG.
fn load_picture(vault: &Path, note_dir: &str, src: &str) -> Option<hq_suite_slides::Picture> {
    if src.contains("://") || src.starts_with("data:") {
        return None;
    }
    let root = vault.canonicalize().ok()?;
    let rebased = hq_suite_docs::rebase_pictures_in(&format!("![]({src})"), note_dir, &root);
    let rel = rebased.strip_prefix("![](")?.strip_suffix(')')?;
    let path = root.join(rel).canonicalize().ok()?;
    if !hq_convert::vault_guard::readable_in_vault(&root, &path) {
        return None;
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !PICTURE_EXTENSIONS.contains(&ext.as_str())
        || std::fs::metadata(&path).ok()?.len() > MAX_PICTURE_BYTES
    {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PICTURE_PIXELS {
        return None;
    }
    let decoded = image::load_from_memory(&bytes).ok()?;
    let mut png = std::io::Cursor::new(Vec::new());
    decoded.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(hq_suite_slides::Picture {
        png: png.into_inner(),
        width: w,
        height: h,
    })
}

/// What `hq suite pptx` wrote and what it left out.
#[derive(Debug)]
pub struct SlidesMade {
    pub path: PathBuf,
    /// Cards after the title card.
    pub cards: usize,
    pub pictures_placed: usize,
    pub pictures_left_out: usize,
    pub unknown_layouts: Vec<String>,
    /// Sentences about a transition or colour that could not be used or is hard to read.
    pub look_problems: Vec<String>,
    /// What a person would see wrong in the deck at once (see `quality::deck`).
    pub warnings: Vec<String>,
}

/// `hq suite pptx <note> [--out file]`: the slides note as a native PowerPoint file. The level 1
/// heading is the deck title and each level 2 heading a card.
pub fn render_slides(vault: &Path, note: &Path, out: Option<&Path>) -> Result<SlidesMade> {
    let n = read_note(vault, note)?;
    let dir = n.rel.rsplit_once('/').map_or("", |(d, _)| d).to_string();
    let load = |src: &str| load_picture(vault, &dir, src);
    let (deck, bytes, report) = hq_suite_slides::pptx_for_brand(
        &n.title,
        &n.body,
        n.docx.accent.as_deref(),
        n.docx.brand.clone(),
        &load,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    let target = target_for(vault, &n.rel, out, "pptx")?;
    fsx::atomic_write(&target, &bytes)?;
    Ok(SlidesMade {
        path: target,
        cards: deck.cards.len(),
        pictures_placed: report.pictures_placed,
        pictures_left_out: report.pictures_left_out,
        warnings: crate::quality::deck(&deck),
        unknown_layouts: deck.unknown_layouts,
        look_problems: deck.look_problems,
    })
}

/// The deck note laid out as slides (see `slide_pages`): the cards of `note` as a landscape PDF,
/// one page per slide, and the warnings the layout found (a card that did not fit).
pub fn slides_pdf(vault: &Path, note: &Path) -> Result<(Vec<u8>, Vec<String>)> {
    let (deck, load) = deck_of(vault, note)?;
    crate::slide_pages::pdf(&deck, &*load).map_err(|e| anyhow::anyhow!("{e}"))
}

/// The first `max_pages` slides of the deck note as PNGs, the slide count and the warnings.
pub fn slides_pngs(
    vault: &Path,
    note: &Path,
    max_pages: usize,
) -> Result<crate::slide_pages::SlidePngs> {
    let (deck, load) = deck_of(vault, note)?;
    crate::slide_pages::pngs(&deck, &*load, max_pages).map_err(|e| anyhow::anyhow!("{e}"))
}

type Loader = Box<dyn Fn(&str) -> Option<hq_suite_slides::Picture>>;

fn deck_of(vault: &Path, note: &Path) -> Result<(hq_suite_slides::Deck, Loader)> {
    let n = read_note(vault, note)?;
    let dir = n.rel.rsplit_once('/').map_or("", |(d, _)| d).to_string();
    let mut deck = hq_suite_slides::Deck::from_markdown(&n.title, &n.body);
    deck.accent = n.docx.accent.clone();
    deck.brand = n.docx.brand.clone();
    let root = vault.to_path_buf();
    let load: Loader = Box::new(move |src| load_picture(&root, &dir, src));
    Ok((deck, load))
}

/// What a person would see wrong in the deck note at once (`quality::deck`), without writing a file.
pub fn deck_warnings(vault: &Path, note: &Path) -> Result<Vec<String>> {
    let (deck, _) = deck_of(vault, note)?;
    Ok(crate::quality::deck(&deck))
}

pub fn slides_text(m: &SlidesMade) -> String {
    let mut out = format!(
        "Wrote {} ({} after the title).\n",
        m.path.display(),
        crate::edit_plan::plural(m.cards, "card", "cards")
    );
    if m.pictures_placed > 0 {
        out.push_str(&format!(
            "{} in the file.\n",
            crate::edit_plan::plural(m.pictures_placed, "picture", "pictures")
        ));
    }
    if m.pictures_left_out > 0 {
        out.push_str(&format!(
            "{} could not be placed (not a picture inside the vault, too large, or damaged).\n",
            crate::edit_plan::plural(m.pictures_left_out, "picture", "pictures")
        ));
    }
    for name in &m.unknown_layouts {
        out.push_str(&format!(
            "The layout `{name}` is not one of content or two-column, so that card uses content.\n"
        ));
    }
    for problem in &m.look_problems {
        out.push_str(problem);
        out.push('\n');
    }
    out
}

/// The note without its frontmatter block.
pub(crate) fn body_of(text: &str) -> &str {
    let parsed = Document::parse(text);
    let front = parsed.frontmatter();
    text.strip_prefix(front).unwrap_or(text)
}

/// `hq suite check <file>`: read a Word file into a record, render it, read the render, compare.
pub async fn check(file: &Path) -> Result<hq_suite_docs::Regenerated> {
    let meta =
        std::fs::metadata(file).with_context(|| format!("{} cannot be read", file.display()))?;
    if meta.len() > MAX_CHECK_BYTES {
        bail!("{} is too large to check", file.display());
    }
    let bytes = std::fs::read(file)?;
    Ok(hq_suite_docs::regenerate_check(&bytes).await?)
}

pub fn check_text(r: &hq_suite_docs::Regenerated) -> String {
    if r.equal {
        return format!(
            "The render reads back as the same record: {} blocks, with the same text, tables, lists, links and pictures.\n",
            r.blocks
        );
    }
    let mut out = String::from("The render does not read back as the same record:\n");
    for d in &r.differences {
        out.push_str(&format!("  {d}\n"));
    }
    out
}

#[cfg(test)]
mod slides_tests {
    use super::*;

    const DECK: &str = "---\ntitle: Board review\nsuite_kind: slides\n---\n\n# Board review\n\nPrepared for the board.\n\n## Results\n<!-- notes: Open with the revenue number. Then Uganda. -->\n\n- Revenue **up** 12%\n  - Uganda strongest\n- Costs flat\n\n## Numbers\n\n| item | qty |\n|---|---|\n| Sugar | 40 |\n\n## Odd\n<!-- layout: carousel -->\n\nSomething ![pic](x.png)\n\n![real](pic.png)\n";

    fn vault_with_deck() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("Notebooks")).unwrap();
        std::fs::write(d.path().join("Notebooks/deck.md"), DECK).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(80, 40)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(d.path().join("Notebooks/pic.png"), png.into_inner()).unwrap();
        d
    }

    #[tokio::test]
    async fn a_slides_note_becomes_a_powerpoint_file_the_suite_reads_back_as_the_same_cards() {
        let d = vault_with_deck();
        let made = render_slides(d.path(), &d.path().join("Notebooks/deck.md"), None).unwrap();
        assert_eq!(made.path, d.path().join("Notebooks/deck.pptx"));
        assert_eq!(made.cards, 3);
        assert_eq!((made.pictures_placed, made.pictures_left_out), (1, 1));
        assert_eq!(made.unknown_layouts, vec!["carousel".to_string()]);
        let bytes = std::fs::read(&made.path).unwrap();
        let read = hq_convert::ingest::convert_bytes(
            bytes,
            "pptx",
            None,
            &hq_convert::ingest::ConvertOptions::default(),
        )
        .await
        .unwrap();
        assert_eq!(read.title.as_deref(), Some("Board review"));
        for wanted in [
            "Board review",
            "Prepared for the board.",
            "Results",
            "Revenue",
            "up",
            "Uganda strongest",
            "Costs flat",
            "Numbers",
            "Sugar",
            "40",
            "Odd",
        ] {
            assert!(
                read.markdown.contains(wanted),
                "the file reads back without `{wanted}`:\n{}",
                read.markdown
            );
        }
        assert!(
            read.markdown.contains("real") || read.markdown.contains("pic"),
            "the picture is read back: {}",
            read.markdown
        );
        assert!(
            read.markdown
                .contains("Open with the revenue number. Then Uganda."),
            "the speaker notes are read back: {}",
            read.markdown
        );
        let text = slides_text(&made);
        assert!(
            text.contains("1 picture in the file")
                && text.contains("1 picture could not")
                && text.contains("carousel")
        );
    }

    #[test]
    fn an_existing_file_is_never_replaced_and_a_non_note_is_refused() {
        let d = vault_with_deck();
        let note = d.path().join("Notebooks/deck.md");
        render_slides(d.path(), &note, None).unwrap();
        assert!(
            render_slides(d.path(), &note, None).is_err(),
            "the second run must not replace it"
        );
        std::fs::write(d.path().join("Notebooks/x.txt"), "x").unwrap();
        assert!(render_slides(d.path(), &d.path().join("Notebooks/x.txt"), None).is_err());
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    #[test]
    fn only_a_picture_inside_the_vault_is_loaded_and_it_comes_out_as_png() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("Notebooks")).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(10, 6)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(d.path().join("Notebooks/in.png"), png.into_inner()).unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("out.png"), b"x").unwrap();
        let v = d.path();
        let pic = load_picture(v, "Notebooks", "in.png").unwrap();
        assert_eq!((pic.width, pic.height), (10, 6));
        assert_eq!(&pic.png[1..4], b"PNG");
        assert!(load_picture(v, "Notebooks", "https://example.com/a.png").is_none());
        assert!(load_picture(v, "Notebooks", "data:image/png;base64,AAAA").is_none());
        assert!(load_picture(v, "Notebooks", "../../../etc/passwd").is_none());
        assert!(
            load_picture(
                v,
                "Notebooks",
                &outside.path().join("out.png").display().to_string()
            )
            .is_none()
        );
        assert!(load_picture(v, "Notebooks", "missing.png").is_none());
        std::fs::write(d.path().join("Notebooks/bad.png"), b"not an image").unwrap();
        assert!(load_picture(v, "Notebooks", "bad.png").is_none());
    }
}

#[cfg(test)]
mod fidelity_tests {
    const SECRET: &str = "Ask finance before sending this";

    fn comment() -> String {
        format!("```comment on=2c3f0ef6ba07 by=Sam state=open\n{SECRET}\n```")
    }

    async fn read_back(bytes: Vec<u8>, ext: &str) -> String {
        hq_convert::ingest::convert_bytes(
            bytes,
            ext,
            None,
            &hq_convert::ingest::ConvertOptions::default(),
        )
        .await
        .unwrap()
        .markdown
    }

    fn vault_with(name: &str, text: &str) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("Notebooks")).unwrap();
        std::fs::write(d.path().join("Notebooks").join(name), text).unwrap();
        d
    }

    fn export(d: &tempfile::TempDir, name: &str, format: &str) -> Vec<u8> {
        let out = d.path().join(format!("out.{format}"));
        crate::author::export_note(d.path(), &format!("Notebooks/{name}"), format, &out).unwrap();
        std::fs::read(out).unwrap()
    }

    #[tokio::test]
    async fn review_comments_never_reach_a_word_file_and_the_note_asks_for_toc_and_header() {
        let note = format!(
            "---\ntitle: Plan\nsuite_kind: doc\nsuite_toc: true\nsuite_header: \"Draft for review\"\n---\n# Plan\n\nThe revenue figure is final.\n\n{}\n\n## Costs\n\nMore.\n",
            comment()
        );
        let d = vault_with("plan.md", &note);
        let docx = export(&d, "plan.md", "docx");
        let text = read_back(docx.clone(), "docx").await;
        assert!(
            !text.contains(SECRET) && !text.contains("comment"),
            "{text}"
        );
        assert!(text.contains("revenue figure") && text.contains("Costs"));
        let opts = hq_suite_docs::DocxOptions::from_frontmatter(
            hq_suite_md::frontmatter::split(&note).raw,
        );
        assert!(opts.toc && opts.header == "Draft for review");
        // The TOC and header parts make the package larger than the same body without them.
        let plain = hq_suite_docs::render_docx("Plan", "# Plan\n\n## Costs\n", None).unwrap();
        assert_ne!(docx.len(), plain.len());
    }

    #[tokio::test]
    async fn review_comments_never_reach_a_deck_or_a_workbook() {
        let deck = format!(
            "---\ntitle: Deck\nsuite_kind: slides\n---\n\n# Deck\n\n## One\n\n- point\n\n{}\n",
            comment()
        );
        let d = vault_with("deck.md", &deck);
        let text = read_back(export(&d, "deck.md", "pptx"), "pptx").await;
        assert!(!text.contains(SECRET), "{text}");
        assert!(text.contains("point"));

        let sheet = format!(
            "---\ntitle: Stock\nsuite_kind: sheet\n---\n# Stock\n\n```sheet name=Stock types=\"text,int\"\n| item | qty |\n|---|---|\n| Sugar | 40 |\n```\n\n{}\n",
            comment()
        );
        let d = vault_with("stock.md", &sheet);
        let text = read_back(export(&d, "stock.md", "xlsx"), "xlsx").await;
        assert!(!text.contains(SECRET), "{text}");
        assert!(text.contains("Sugar"));
    }
}

#[cfg(test)]
mod private_picture_tests {
    use super::*;

    #[test]
    fn the_picture_guard_and_the_vault_agree_on_the_private_folders() {
        let mut vault: Vec<&str> = hq_vault::rel_path::PRIVATE_FOLDERS.to_vec();
        vault.push(hq_vault::rel_path::TRASH_FOLDER);
        let mut guard: Vec<&str> = hq_convert::vault_guard::PRIVATE_FOLDERS.to_vec();
        vault.sort_unstable();
        guard.sort_unstable();
        assert_eq!(
            vault, guard,
            "a folder one list closes and the other leaves open"
        );
    }

    #[test]
    fn pictures_in_private_or_dot_folders_are_left_out() {
        let d = tempfile::tempdir().unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(4, 4)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let png = png.into_inner();
        for dir in [
            "Notebooks",
            "_data",
            "_system",
            "_threads",
            "_trash",
            ".git",
            "Notebooks/.hid",
            "_media/cas",
        ] {
            std::fs::create_dir_all(d.path().join(dir)).unwrap();
            std::fs::write(d.path().join(dir).join("s.png"), &png).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            d.path().join("_data/s.png"),
            d.path().join("Notebooks/link.png"),
        )
        .unwrap();
        let v = d.path();
        let abs = v.join("_system/s.png").display().to_string();
        let mut srcs = vec![
            "../_data/s.png",
            "../_DATA/s.png",
            "..//_threads/s.png",
            "./../_trash/s.png",
            "../.git/s.png",
            ".hid/s.png",
            "../Notebooks/.hid/s.png",
            &abs,
        ];
        #[cfg(unix)]
        srcs.push("link.png");
        for s in srcs {
            assert!(load_picture(v, "Notebooks", s).is_none(), "{s}");
        }
        assert!(load_picture(v, "Notebooks", "../_media/cas/s.png").is_some());
    }
}
