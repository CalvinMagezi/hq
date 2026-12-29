//! The page a document is laid out on: an ordinary document, a letter or a one-pager.
//!
//! A letter has the sender at its head and no big title. A one-pager is set small enough for a
//! page of A4 to hold a real summary. The Word and PDF writers take their sizes from here.

use std::borrow::Cow;

use crate::doc::{Block, Document, Inline, plain_text};

/// What `suite_layout` in a note's frontmatter asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Document,
    Letter,
    OnePager,
}

impl Layout {
    /// `letter` or `one-pager`; anything else is an ordinary document.
    pub fn parse(name: &str) -> Layout {
        match name {
            "letter" => Layout::Letter,
            "one-pager" => Layout::OnePager,
            _ => Layout::Document,
        }
    }

    /// Type sizes in half points, the unit a Word file takes.
    pub(crate) fn sizes(self) -> Sizes {
        match self {
            Layout::OnePager => Sizes {
                body: 19,
                title: 36,
                headings: [28, 24, 21, 20, 19, 19],
                line: 240,
                after: 80,
                before_heading: 180,
                after_heading: 60,
                after_item: 30,
            },
            _ => Sizes {
                body: 22,
                title: 48,
                headings: [40, 32, 28, 26, 24, 22],
                line: 276,
                after: 120,
                before_heading: 320,
                after_heading: 100,
                after_item: 60,
            },
        }
    }
}

/// Type sizes in half points, spacing in twentieths of a point.
pub(crate) struct Sizes {
    pub body: usize,
    pub title: usize,
    pub headings: [usize; 6],
    pub line: i32,
    pub after: u32,
    pub before_heading: u32,
    pub after_heading: u32,
    pub after_item: u32,
}

/// A line longer than this is prose that wraps, not a line of an address.
const ADDRESS_LINE: usize = 60;
/// Empty lines left for a signature.
const SIGNATURE_LINES: usize = 3;

/// The document as this layout reads it. In a letter an address keeps the lines it was typed in
/// (Markdown would run them together), and there is room to sign under the closing words.
pub(crate) fn settled(doc: &Document, layout: Layout) -> Cow<'_, Document> {
    if layout != Layout::Letter {
        return Cow::Borrowed(doc);
    }
    let mut blocks = Vec::with_capacity(doc.blocks.len() + 1);
    let mut rest = doc.blocks.iter().peekable();
    while let Some(block) = rest.next() {
        let Block::Paragraph(line) = block else {
            blocks.push(block.clone());
            continue;
        };
        let line = kept_lines(line);
        // The name may be in the closing's own paragraph or in the next one.
        let (closing, name) = split_first_line(&line);
        if is_closing(&plain_text(closing)) && (name.is_some() || rest.peek().is_some()) {
            blocks.push(Block::Paragraph(closing.to_vec()));
            blocks.push(signing_room());
            if let Some(name) = name {
                blocks.push(Block::Paragraph(name.to_vec()));
            }
        } else {
            blocks.push(Block::Paragraph(line));
        }
    }
    Cow::Owned(Document {
        title: doc.title.clone(),
        blocks,
    })
}

fn kept_lines(inlines: &[Inline]) -> Vec<Inline> {
    let short = inlines.contains(&Inline::SoftBreak)
        && inlines
            .split(|i| matches!(i, Inline::SoftBreak | Inline::HardBreak))
            .all(|l| plain_text(l).chars().count() <= ADDRESS_LINE);
    inlines
        .iter()
        .map(|i| match i {
            Inline::SoftBreak if short => Inline::HardBreak,
            other => other.clone(),
        })
        .collect()
}

fn split_first_line(line: &[Inline]) -> (&[Inline], Option<&[Inline]>) {
    match line.iter().position(|i| *i == Inline::HardBreak) {
        Some(at) => (&line[..at], Some(&line[at + 1..])),
        None => (line, None),
    }
}

/// `Yours sincerely,`, `Kind regards,`: a few words that end in a comma and greet nobody.
fn is_closing(text: &str) -> bool {
    const WORDS: [&str; 6] = [
        "yours",
        "sincerely",
        "faithfully",
        "regards",
        "respectfully",
        "wishes",
    ];
    let text = text.trim().to_lowercase();
    text.split_whitespace().count() <= 4
        && text.ends_with(',')
        && text
            .split(|c: char| !c.is_alphabetic())
            .any(|w| WORDS.contains(&w))
}

fn signing_room() -> Block {
    let mut lines = vec![Inline::Text("\u{a0}".into())];
    for _ in 1..SIGNATURE_LINES {
        lines.extend([Inline::HardBreak, Inline::Text("\u{a0}".into())]);
    }
    Block::Paragraph(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn letter(md: &str) -> Vec<Block> {
        settled(&Document::from_markdown("L", md), Layout::Letter)
            .into_owned()
            .blocks
    }

    fn text(b: &Block) -> String {
        match b {
            Block::Paragraph(p) => plain_text(p),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_address_keeps_its_lines_and_prose_still_wraps() {
        let long = "We write about the visit planned for next month, which we would\nlike to move to the first week of March if that suits you.";
        let got = letter(&format!(
            "The Head Teacher\nExample School\nKampala\n\nDear Sir or Madam,\n\n{long}\n"
        ));
        assert_eq!(text(&got[0]), "The Head Teacher\nExample School\nKampala");
        assert_eq!(text(&got[1]), "Dear Sir or Madam,");
        assert!(!text(&got[2]).contains('\n'), "{:?}", got[2]);
    }

    #[test]
    fn a_closing_leaves_room_to_sign_wherever_the_name_is() {
        for md in [
            "Yours sincerely,\n\nA. Sample\nDirector",
            "Yours sincerely,\nA. Sample\nDirector",
        ] {
            let got = letter(md);
            assert_eq!(got.len(), 3, "{got:?}");
            assert_eq!(text(&got[0]), "Yours sincerely,");
            assert!(text(&got[1]).trim().is_empty());
            assert_eq!(text(&got[2]), "A. Sample\nDirector");
        }
        assert_eq!(letter("Kind regards,").len(), 1, "nobody to sign");
        assert_eq!(letter("In short,\n\nyes.").len(), 2);
    }

    #[test]
    fn other_layouts_change_nothing() {
        let doc = Document::from_markdown("D", "One\nTwo\n\nYours sincerely,\n\nA");
        assert_eq!(*settled(&doc, Layout::Document), doc);
        assert_eq!(*settled(&doc, Layout::OnePager), doc);
        assert_eq!(Layout::parse("poster"), Layout::Document);
    }
}
