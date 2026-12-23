//! Picture slots, and the lint that goes with parts.
//!
//! A slot is an ordinary markdown picture, `![what the picture shows](path)`, whose file is not
//! in the vault yet. The alt text is the brief (it is also what a screen reader says, so it has to
//! be written anyway), and the path says where the file will land. Every writer already degrades a
//! picture it cannot find to its alt text, so a slot that never fills still exports cleanly; the
//! check names it so it is not forgotten. No syntax was added to the note.
//!
//! The lint here is deterministic and costs no tokens: pictures with no alt text, slots that never
//! filled, and a section with a heading and nothing under it.

use std::path::Path;

use hq_suite_md::{Document, NodeKind};
use serde_json::{Value, json};

use crate::parts::{Part, parts_of};

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

/// One picture a note links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// The link as written.
    pub src: String,
    /// The vault-relative path it resolves to from the note's folder, when it is a local one.
    pub path: Option<String>,
    pub alt: String,
    /// The part it is in (`section:Budget`), when it is in one.
    pub part: Option<String>,
    /// The file is there and is a picture.
    pub filled: bool,
}

/// The pictures in one piece of markdown, as `(alt, src)`. The destination ends at the first space,
/// so a title after it (`![a](p.png "t")`) is not part of the path.
pub fn images_in(markdown: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = markdown;
    while let Some(at) = rest.find("![") {
        let after = &rest[at + 2..];
        let Some(alt_end) = after.find("](") else {
            break;
        };
        let (alt, tail) = (&after[..alt_end], &after[alt_end + 2..]);
        let Some(url_end) = tail.find(')') else {
            break;
        };
        let dest = tail[..url_end].trim();
        let src = dest.split_whitespace().next().unwrap_or_default();
        if !alt.contains('\n') && !src.is_empty() {
            out.push((alt.trim().to_string(), src.to_string()));
        }
        rest = &tail[url_end + 1..];
    }
    out
}

/// Where a link points inside the vault, as a vault-relative path, or `None` for a remote link, an
/// absolute one, one that climbs out of the vault or a file type that is not a picture.
pub fn resolve(note_rel: &str, src: &str) -> Option<String> {
    let dir = note_rel.rsplit_once('/').map_or("", |(d, _)| d);
    let rebased = hq_suite_docs::rebase_pictures(&format!("![]({src})"), dir);
    let rel = rebased.strip_prefix("![](")?.strip_suffix(')')?;
    if rel == src && (src.contains("://") || src.starts_with(['/', '#']) || src.starts_with("..")) {
        return None;
    }
    let ext = rel.rsplit_once('.')?.1.to_ascii_lowercase();
    IMAGE_EXTS.contains(&ext.as_str()).then(|| rel.to_string())
}

fn part_at(parts: &[Part], node: usize) -> Option<&Part> {
    parts
        .iter()
        .find(|p| (p.head..p.end).contains(&node) && !(p.keeps_head && node == p.head))
}

/// Every picture a note links, in order. Code blocks are not read.
pub fn scan(vault: &Path, note_rel: &str, doc: &Document) -> Vec<Slot> {
    let parts = parts_of(doc);
    let mut out = Vec::new();
    for (i, n) in doc.nodes().iter().enumerate() {
        if !matches!(
            n.kind(),
            NodeKind::Paragraph | NodeKind::List { .. } | NodeKind::Quote | NodeKind::Table
        ) {
            continue;
        }
        for (alt, src) in images_in(n.src()) {
            let mut path = resolve(note_rel, &src);
            if path.as_deref().is_some_and(|p| !vault.join(p).is_file())
                && hq_suite_docs::from_the_root(vault, &src)
            {
                path = Some(src.clone());
            }
            let filled = path.as_deref().is_some_and(|p| vault.join(p).is_file());
            out.push(Slot {
                src,
                path,
                alt,
                part: part_at(&parts, i).map(|p| p.key.clone()),
                filled,
            });
        }
    }
    out
}

/// One line for each picture the note links that is not there, so an export never leaves one out
/// without saying so.
pub fn missing(vault: &Path, note_rel: &str, text: &str) -> Vec<String> {
    scan(vault, note_rel, &Document::parse(text))
        .into_iter()
        .filter(|s| s.path.is_some() && !s.filled)
        .map(|s| {
            format!(
                "The picture `{}` (\"{}\") was not found, so the file does not hold it.",
                s.src, s.alt
            )
        })
        .collect()
}

/// `office_edit`'s `slots` action: the pictures a note links and which are not in place yet.
pub fn list(vault: &Path, note_rel: &str, doc: &Document) -> Value {
    let rows: Vec<Value> = scan(vault, note_rel, doc)
        .into_iter()
        .map(|s| {
            json!({
                "path": s.path.clone().unwrap_or(s.src),
                "alt": s.alt,
                "part": s.part,
                "filled": s.filled,
            })
        })
        .collect();
    let open = rows.iter().filter(|r| r["filled"] == false).count();
    json!({"revision": doc.revision(), "open": open, "slots": rows})
}

/// Faults a person would see that need no model to find: a picture with no alt text, a picture that
/// never arrived, a section with a heading and nothing under it. Each is one sentence.
pub fn lint(vault: &Path, note_rel: &str, doc: &Document) -> Vec<String> {
    let mut out = Vec::new();
    let slots = scan(vault, note_rel, doc);
    let at = |s: &Slot| {
        s.part
            .as_deref()
            .map(|p| format!(" in {p}"))
            .unwrap_or_default()
    };
    for s in &slots {
        if s.alt.is_empty() {
            out.push(format!(
                "A picture{} (`{}`) has no alt text: say what it shows, in a sentence.",
                at(s),
                s.src
            ));
        }
        if s.path.is_some() && !s.filled {
            out.push(format!(
                "The picture `{}`{} is not in place yet (\"{}\"): fill it, or remove the picture.",
                s.src,
                at(s),
                s.alt
            ));
        }
    }
    let kind = doc.meta().0.kind;
    if matches!(kind, None | Some(hq_suite_md::SuiteKind::Doc)) {
        for p in parts_of(doc) {
            if p.kind == "section" {
                let body = crate::parts::text_of(doc, &p);
                if body.lines().skip(1).all(|l| l.trim().is_empty()) {
                    out.push(format!(
                        "The section \"{}\" has a heading and nothing under it: write it or remove it.",
                        p.title
                    ));
                }
            }
        }
    }
    out
}

/// Longest edge a stored slot picture keeps, in pixels. A larger one is scaled down: a slide or a
/// page never shows more, and the vault does not carry the extra.
pub const MAX_EDGE: u32 = 2400;
/// Most pixels a picture may have before it is refused outright (decoding it would cost too much).
const MAX_PIXELS: u64 = 40_000_000;

/// Puts `bytes` (a picture a helper made) where the note's slot `src` points, and returns that
/// vault-relative path. The slot must be a picture link in the note whose file is not there yet; a
/// path in a folder HQ keeps private, a link that leaves the vault or a slot that is already filled
/// is refused. The picture is decoded (a file that only claims to be one is refused), scaled to at
/// most [`MAX_EDGE`] and written in the format the slot's name asks for, `.png` or `.jpg`.
pub fn fill(vault: &Path, note_rel: &str, src: &str, bytes: &[u8]) -> anyhow::Result<String> {
    use anyhow::{Context, bail};
    let (_, doc) = crate::edit_plan::load(vault, note_rel)?;
    let slot = scan(vault, note_rel, &doc)
        .into_iter()
        .find(|s| s.src == src || s.path.as_deref() == Some(src))
        .with_context(|| format!("the note has no picture `{src}`"))?;
    let rel = slot
        .path
        .clone()
        .with_context(|| format!("`{src}` is not a picture inside the vault"))?;
    if slot.filled {
        bail!("`{rel}` is already in place; ask HQ to replace it");
    }
    if hq_vault::rel_path::protected_folder(&rel, hq_vault::rel_path::PRIVATE_FOLDERS)
        .map_or(true, |hit| hit.is_some())
    {
        bail!("that picture would go in a folder HQ keeps private");
    }
    let ext = rel
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
        bail!("a picture slot must end in .png or .jpg, not .{ext}");
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .context("the file could not be read as a picture")?;
    let (w, h) = reader
        .into_dimensions()
        .context("the file is not a picture HQ can read")?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        bail!("the picture is empty or larger than {MAX_PIXELS} pixels");
    }
    let mut img = image::load_from_memory(bytes).context("the picture is damaged")?;
    if img.width().max(img.height()) > MAX_EDGE {
        img = img.resize(MAX_EDGE, MAX_EDGE, image::imageops::FilterType::Lanczos3);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    if ext == "png" {
        img.write_to(&mut out, image::ImageFormat::Png)?;
    } else {
        let rgb = image::DynamicImage::ImageRgb8(img.to_rgb8());
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88);
        rgb.write_with_encoder(enc)?;
    }
    let file = hq_suite_store::SuitePaths::new(vault).resolve(&rel)?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    hq_suite_store::fsx::atomic_write(&file, &out.into_inner())
        .with_context(|| format!("{rel} could not be written"))?;
    Ok(rel)
}

/// The pictures of one part that are not in place yet, as `(src, alt)`.
pub fn open_in_part(
    vault: &Path,
    note_rel: &str,
    doc: &Document,
    part: &str,
) -> Vec<(String, String)> {
    scan(vault, note_rel, doc)
        .into_iter()
        .filter(|s| !s.filled && s.path.is_some() && s.part.as_deref() == Some(part))
        .map(|s| (s.src, s.alt))
        .collect()
}

#[cfg(test)]
#[path = "slots_tests.rs"]
mod tests;
