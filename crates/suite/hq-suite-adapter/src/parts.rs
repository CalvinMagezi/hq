//! Parts: the pieces of a note that different writers can fill at the same time.
//!
//! A part is a run of blocks addressed by a key made from what it is and what it is called, never
//! by where it sits. That is what lets two helpers work on one document: inserting, deleting or
//! moving another part changes no index this part's key depends on, so their edits do not shift
//! each other the way block numbers do. Each part also has a `hash` of its text; a write quotes
//! the hash it read, so a part somebody else changed since is refused and nothing is written.
//!
//! | Note       | Parts                                                                 | Key                          |
//! |------------|-----------------------------------------------------------------------|------------------------------|
//! | doc        | the text before the first `## `, then each `## ` section with its body | `intro`, `section:Budget`    |
//! | slides     | each card (a `## ` heading and what follows it)                        | `card:Q3 results`            |
//! | sheet      | each named sheet block                                                 | `sheet:Stock`                |
//! | dashboard  | each tile or plot that has an `id=`                                    | `block:rev-by-month`         |
//!
//! Two parts with the same title are told apart with `(2)`, `(3)`. Nothing here changes the note's
//! format: a note made before parts existed has them.

use anyhow::{Context, Result, bail};
use hq_suite_md::hash::block_hash;
use hq_suite_md::{BlockType, Document, NodeKind, Op, SuiteKind, TypedBlock};
use serde_json::{Value, json};

use crate::edit_plan::{Planned, addr, patch, req_str};

/// Longest part text one write may carry, in characters.
pub const MAX_PART_CHARS: usize = 40_000;

/// What a part holds, as far as a writer needs to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Nothing under the heading yet.
    Empty,
    /// Only the word `_drafting_` (the outline an author leaves while writing).
    Drafting,
    Filled,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Empty => "empty",
            State::Drafting => "drafting",
            State::Filled => "filled",
        }
    }
}

/// One part of a note.
#[derive(Debug, Clone)]
pub struct Part {
    /// `kind:title`, or `intro`. Stable while the part keeps its title.
    pub key: String,
    pub kind: &'static str,
    pub title: String,
    /// First block of the part. For a part with no block yet (an empty intro) this is where the
    /// first block would go.
    pub head: usize,
    /// One past the last block.
    pub end: usize,
    /// Whether the first block is a heading the part keeps (sections and cards).
    pub keeps_head: bool,
}

fn node_text(doc: &Document, from: usize, to: usize) -> String {
    let nodes = doc.nodes();
    let mut text = String::new();
    for (k, n) in nodes[from..to].iter().enumerate() {
        if k > 0 {
            text.push_str(n.lead());
        }
        text.push_str(n.src());
    }
    text
}

/// The hash a write quotes: every block of the part and the blank space between them.
pub fn hash_of(doc: &Document, p: &Part) -> String {
    block_hash(&node_text(doc, p.head, p.end))
}

/// The part's text, with the heading line first for a section or a card.
pub fn text_of(doc: &Document, p: &Part) -> String {
    node_text(doc, p.head, p.end)
}

fn body_of(doc: &Document, p: &Part) -> String {
    let from = if p.keeps_head { p.head + 1 } else { p.head };
    node_text(doc, from.min(p.end), p.end)
}

fn state_of(body: &str) -> State {
    if body.trim().is_empty() {
        State::Empty
    } else if crate::quality::has_drafting_mark(body) && body.trim().lines().count() <= 1 {
        State::Drafting
    } else {
        State::Filled
    }
}

fn is_section_head(doc: &Document, i: usize) -> bool {
    let n = &doc.nodes()[i];
    matches!(n.kind(), NodeKind::Heading { level: 2 }) && n.src().starts_with("## ")
}

fn unique(key: String, seen: &mut Vec<String>) -> String {
    let mut out = key.clone();
    let mut n = 2;
    while seen.contains(&out) {
        out = format!("{key} ({n})");
        n += 1;
    }
    seen.push(out.clone());
    out
}

fn typed(doc: &Document, i: usize) -> Option<TypedBlock> {
    doc.typed(i)?.ok()
}

/// The parts of a note, in order.
pub fn parts_of(doc: &Document) -> Vec<Part> {
    let nodes = doc.nodes();
    let kind = doc.meta().0.kind;
    let mut seen = Vec::new();
    let mut out = Vec::new();
    match kind {
        Some(SuiteKind::Sheet) | Some(SuiteKind::Dashboard) => {
            for i in 0..nodes.len() {
                let Some(b) = typed(doc, i) else { continue };
                let (label, title) = match b.ty {
                    BlockType::Sheet => match b.info.get("name") {
                        Some(name) if !name.trim().is_empty() => ("sheet", name.trim().to_string()),
                        _ => continue,
                    },
                    BlockType::Tile | BlockType::Plot => match b.info.id() {
                        Some(id) => ("block", id.to_string()),
                        None => continue,
                    },
                    _ => continue,
                };
                out.push(Part {
                    key: unique(format!("{label}:{title}"), &mut seen),
                    kind: label_kind(label),
                    title,
                    head: i,
                    end: i + 1,
                    keeps_head: false,
                });
            }
        }
        _ => {
            let label = if kind == Some(SuiteKind::Slides) {
                "card"
            } else {
                "section"
            };
            let heads: Vec<usize> = (0..nodes.len())
                .filter(|&i| is_section_head(doc, i))
                .collect();
            if label == "section" {
                // The text before the first section, leaving a leading title (`# `) where it is.
                let first = heads.first().copied().unwrap_or(nodes.len());
                let start = usize::from(
                    nodes
                        .first()
                        .is_some_and(|n| matches!(n.kind(), NodeKind::Heading { level: 1 })),
                )
                .min(first);
                out.push(Part {
                    key: unique("intro".into(), &mut seen),
                    kind: "intro",
                    title: "intro".into(),
                    head: start,
                    end: first,
                    keeps_head: false,
                });
            }
            for (k, &head) in heads.iter().enumerate() {
                let title = nodes[head].src()[3..].trim().to_string();
                out.push(Part {
                    key: unique(format!("{label}:{title}"), &mut seen),
                    kind: label_kind(label),
                    title,
                    head,
                    end: heads.get(k + 1).copied().unwrap_or(nodes.len()),
                    keeps_head: true,
                });
            }
        }
    }
    out
}

fn label_kind(label: &str) -> &'static str {
    match label {
        "sheet" => "sheet",
        "card" => "card",
        "section" => "section",
        _ => "block",
    }
}

/// The part `key` names, or an error that lists the keys there are.
pub fn find<'a>(parts: &'a [Part], key: &str) -> Result<&'a Part> {
    let key = key.trim();
    parts.iter().find(|p| p.key == key).with_context(|| {
        let keys: Vec<&str> = parts.iter().map(|p| p.key.as_str()).collect();
        format!(
            "there is no part `{key}`; the parts are: {}",
            keys.join(", ")
        )
    })
}

fn row(doc: &Document, p: &Part) -> Value {
    let body = body_of(doc, p);
    json!({
        "key": p.key,
        "kind": p.kind,
        "title": p.title,
        "hash": hash_of(doc, p),
        "state": state_of(&body).as_str(),
        "chars": body.chars().count(),
    })
}

/// A note's parts for `office_edit`'s `parts` action. A line per part, no text.
pub fn list(doc: &Document) -> Value {
    let rows: Vec<Value> = parts_of(doc).iter().map(|p| row(doc, p)).collect();
    json!({"revision": doc.revision(), "parts": rows})
}

/// One part's text and hash for `office_edit`'s `part` action.
pub fn read(doc: &Document, key: &str) -> Result<Value> {
    let parts = parts_of(doc);
    let p = find(&parts, key)?;
    let mut out = row(doc, p);
    out["markdown"] = json!(text_of(doc, p));
    out["revision"] = json!(doc.revision());
    Ok(out)
}

fn keys_of(doc: &Document) -> Vec<String> {
    parts_of(doc).into_iter().map(|p| p.key).collect()
}

/// Replaces what is under a part's heading (or the whole block of a sheet, tile or plot) with
/// `markdown`, if the part still hashes to `hash`. A section or card keeps its heading line, so its
/// key does not change; the new text may not carry a heading of its own that would start another
/// part.
pub fn replace_part(doc: &Document, args: &Value) -> Result<Planned> {
    let key = req_str(args, "part")?;
    let hash = req_str(args, "hash")?;
    let markdown = req_str(args, "markdown")?;
    if markdown.chars().count() > MAX_PART_CHARS {
        bail!("a part write holds at most {MAX_PART_CHARS} characters");
    }
    let parts = parts_of(doc);
    let p = find(&parts, key)?;
    if hash_of(doc, p) != hash {
        bail!(
            "part `{}` changed since you read it; read it again and retry (what you wrote is not lost: keep it and merge)",
            p.key
        );
    }
    let before = keys_of(doc);
    let body = markdown.trim();
    let new = if p.keeps_head {
        let mut ops = Vec::new();
        for k in p.head + 1..p.end {
            ops.push(Op::Delete {
                at: addr(doc, k, None)?,
            });
        }
        if !body.is_empty() {
            ops.push(Op::InsertAfter {
                at: Some(addr(doc, p.head, None)?),
                markdown: body.to_string(),
            });
        }
        if ops.is_empty() {
            bail!("part `{}` is empty and the new text is empty", p.key);
        }
        patch(doc, ops)?
    } else if p.kind == "intro" {
        let mut ops = Vec::new();
        for k in p.head..p.end {
            ops.push(Op::Delete {
                at: addr(doc, k, None)?,
            });
        }
        if body.is_empty() && ops.is_empty() {
            bail!("the intro is empty and the new text is empty");
        }
        if !body.is_empty() {
            let at = if p.head == 0 {
                None
            } else {
                Some(addr(doc, p.head - 1, None)?)
            };
            ops.push(Op::InsertAfter {
                at,
                markdown: body.to_string(),
            });
        }
        patch(doc, ops)?
    } else {
        // A sheet, tile or plot is one block: the new text is the whole block.
        if body.is_empty() {
            bail!(
                "a {} part cannot be emptied; delete the block instead",
                p.kind
            );
        }
        patch(
            doc,
            vec![Op::Replace {
                at: addr(doc, p.head, None)?,
                markdown: body.to_string(),
            }],
        )?
    };
    if keys_of(&new) != before {
        bail!(
            "that text would change the note's parts (a `## ` heading of its own, or a different sheet name or id); write one part per call and keep the part's own name"
        );
    }
    let after = parts_of(&new);
    let np = find(&after, &p.key)?;
    let extra = json!({"part": row(&new, np)});
    Ok(Planned::new(new, format!("Wrote part `{}`", p.key)).with(extra))
}

#[cfg(test)]
#[path = "parts_tests.rs"]
mod tests;
