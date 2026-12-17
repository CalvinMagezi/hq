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

fn part_at<'a>(parts: &'a [Part], node: usize) -> Option<&'a Part> {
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
            let path = resolve(note_rel, &src);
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

#[cfg(test)]
#[path = "slots_tests.rs"]
mod tests;
