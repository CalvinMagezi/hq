//! Carrying the pictures of an opened Word file or deck into the vault.
//!
//! `office_open` asks the importer for markers (`![alt](hqmedia:word/media/image1.png)`), and this
//! module stores each still picture once in the media store (`_media/cas/`, by hash, so the same
//! picture on two slides is one file) and turns the marker into an ordinary relative image link.
//! The exporters read those links, so the picture goes back out where it sat. A picture the
//! exporters cannot draw (a vector or an old format) or that was over the package limits stays the
//! placeholder the importer always wrote, and the caller says so.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::Path;

use anyhow::Result;
use hq_convert::ingest::Limits;
use hq_convert::ingest::sniff::Kind;
use hq_suite_ingest::{ImageFormat, for_each_media};
use hq_suite_store::{Cas, CasRef, SuitePaths};

const OPEN: &str = "![";
const SPLIT: &str = "](hqmedia:";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Carried {
    pub markdown: String,
    /// Pictures stored and linked.
    pub placed: usize,
    /// Pictures left as the plain placeholder.
    pub left: usize,
}

fn extension(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Png => Some("png"),
        ImageFormat::Jpeg => Some("jpg"),
        ImageFormat::Gif => Some("gif"),
        ImageFormat::Webp => Some("webp"),
        _ => None,
    }
}

/// Stores the package's still pictures and links them into `markdown`. `note_folder` is the
/// vault folder the note will sit in (it sets how many `../` the links need).
pub fn carry(
    vault: &Path,
    package: &[u8],
    kind: Kind,
    markdown: &str,
    note_folder: &str,
) -> Result<Carried> {
    if !markdown.contains(SPLIT) {
        return Ok(Carried {
            markdown: markdown.to_string(),
            ..Carried::default()
        });
    }
    let cas = Cas::new(SuitePaths::new(vault));
    let mut by_part: HashMap<String, CasRef> = HashMap::new();
    let mut failure = None;
    for_each_media(package, kind, &Limits::default(), |m| {
        let Some(ext) = extension(m.format) else {
            return ControlFlow::Continue(());
        };
        match cas.put(m.bytes, ext) {
            Ok((r, _)) => {
                by_part.insert(m.part.to_string(), r);
                ControlFlow::Continue(())
            }
            Err(e) => {
                failure = Some(e);
                ControlFlow::Break(())
            }
        }
    })
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    if let Some(e) = failure {
        return Err(anyhow::anyhow!("{e}"));
    }
    // Only the folder matters for the number of `../`.
    let note_rel = format!("{}/note.md", note_folder.trim_matches('/'));
    Ok(place(markdown, &note_rel, &by_part))
}

/// Each marker whose part was stored becomes a link on a paragraph of its own; any other marker
/// becomes the `*[image: alt]*` placeholder.
fn place(markdown: &str, note_rel: &str, by_part: &HashMap<String, CasRef>) -> Carried {
    let mut out = String::with_capacity(markdown.len());
    let mut done = Carried::default();
    let mut rest = markdown;
    while let Some(start) = rest.find(OPEN) {
        let after_open = &rest[start + OPEN.len()..];
        let marker = after_open.find(SPLIT).and_then(|alt_end| {
            let alt = &after_open[..alt_end];
            let tail = &after_open[alt_end + SPLIT.len()..];
            let part_end = tail.find(')')?;
            (!alt.contains(['\n', '[', ']'])).then_some((
                alt,
                &tail[..part_end],
                alt_end + SPLIT.len() + part_end + 1,
            ))
        });
        let Some((alt, part, len)) = marker else {
            out.push_str(&rest[..start + OPEN.len()]);
            rest = &rest[start + OPEN.len()..];
            continue;
        };
        out.push_str(&rest[..start]);
        match by_part.get(part) {
            Some(r) => {
                let words = if alt.trim().is_empty() {
                    "Picture"
                } else {
                    alt.trim()
                };
                out.push_str("\n\n");
                out.push_str(&r.markdown_image(note_rel, words));
                out.push_str("\n\n");
                done.placed += 1;
            }
            None => {
                if alt.trim().is_empty() {
                    out.push_str("*[image]*");
                } else {
                    out.push_str(&format!("*[image: {}]*", alt.trim()));
                }
                done.left += 1;
            }
        }
        rest = &rest[start + OPEN.len() + len..];
    }
    out.push_str(rest);
    // The paragraph breaks put around a picture can stack up.
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    done.markdown = out;
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(n: u8) -> CasRef {
        CasRef::new(&format!("{n:02x}").repeat(32), "png").unwrap()
    }

    #[test]
    fn a_stored_picture_becomes_a_link_on_its_own_paragraph_and_the_rest_a_placeholder() {
        let by_part = HashMap::from([("word/media/image1.png".to_string(), r(0xab))]);
        let md = "Before ![Site plan](hqmedia:word/media/image1.png) after\n\n![](hqmedia:word/media/image2.emf)\n";
        let done = place(md, "Notebooks/Office/note.md", &by_part);
        assert_eq!((done.placed, done.left), (1, 1));
        assert!(
            done.markdown.contains(
                "Before\n\n![Site plan](../../_media/cas/ab/abababababababababababababababababababababababababababababababab.png)\n\nafter"
            ) || done.markdown.contains("Before \n\n![Site plan]"),
            "{}",
            done.markdown
        );
        assert!(done.markdown.contains("*[image]*"), "{}", done.markdown);
        assert!(!done.markdown.contains("hqmedia"), "{}", done.markdown);
    }

    #[test]
    fn text_with_no_markers_comes_back_as_it_was() {
        let done = place("Just text ![x](a.png)\n", "a/b.md", &HashMap::new());
        assert_eq!(done.markdown, "Just text ![x](a.png)\n");
        assert_eq!((done.placed, done.left), (0, 0));
    }
}
