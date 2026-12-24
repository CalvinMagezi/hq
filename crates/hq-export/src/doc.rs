//! The document model every writer consumes.
//!
//! A note is parsed once into [`Document`]; PDF, HTML, DOCX, XLSX and the rest
//! then walk the same tree, so a fix to how a table or a callout is understood
//! lands in every format at once.

use crate::chart::Chart;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

/// A parsed note: a title plus a list of blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub title: String,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading {
        level: u8,
        content: Vec<Inline>,
    },
    Paragraph(Vec<Inline>),
    Quote(Vec<Block>),
    /// An Obsidian-style `> [!kind] Title` block. `kind` is lowercased.
    Callout {
        kind: String,
        title: Option<String>,
        body: Vec<Block>,
    },
    List {
        ordered: bool,
        start: u64,
        items: Vec<ListItem>,
    },
    Code {
        lang: Option<String>,
        text: String,
    },
    Table(Table),
    /// A chart or drawing written as inline SVG, already sanitised by
    /// [`crate::svg::extract_svgs`]. Only the HTML and Markdown writers draw it.
    Svg(String),
    /// A fenced `chart` block (`docs/CHART_BLOCKS.md`). PDF, PNG, SVG and HTML draw the kinds
    /// [`Chart::drawable`] accepts; every other writer, and every other kind, shows its table.
    Chart(Chart),
    Rule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    /// `Some` for task-list items (`- [ ]` / `- [x]`).
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub aligns: Vec<Align>,
    pub header: Vec<Vec<Inline>>,
    pub rows: Vec<Vec<Vec<Inline>>>,
}

impl Table {
    /// Number of columns, taken from the widest row so ragged tables stay safe.
    pub fn columns(&self) -> usize {
        self.rows
            .iter()
            .map(Vec::len)
            .chain([self.header.len(), self.aligns.len()])
            .max()
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Emph(Vec<Inline>),
    Strong(Vec<Inline>),
    Strike(Vec<Inline>),
    /// `==words==`, a highlight as Obsidian writes it.
    Mark(Vec<Inline>),
    Code(String),
    Link {
        url: String,
        content: Vec<Inline>,
    },
    Image {
        alt: String,
        src: String,
    },
    SoftBreak,
    HardBreak,
}

/// `<br>`, `<br/>` or `<br />`, in any case.
fn is_line_break(tag: &str) -> bool {
    tag.strip_prefix('<')
        .and_then(|t| t.strip_suffix('>'))
        .map(|t| t.trim_end_matches('/').trim())
        .is_some_and(|t| t.eq_ignore_ascii_case("br"))
}

/// Flatten inline content to plain text, the way a cell or a title wants it.
pub fn plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(t) | Inline::Code(t) => out.push_str(t),
            Inline::Emph(c) | Inline::Strong(c) | Inline::Strike(c) | Inline::Mark(c) => {
                out.push_str(&plain_text(c))
            }
            Inline::Link { content, .. } => out.push_str(&plain_text(content)),
            Inline::Image { alt, .. } => out.push_str(alt),
            Inline::SoftBreak => out.push(' '),
            Inline::HardBreak => out.push('\n'),
        }
    }
    out
}

impl Document {
    /// Parse already-prepared Markdown (see `hq_convert::note_pdf::prepare_note`).
    pub fn from_markdown(title: impl Into<String>, markdown: &str) -> Self {
        Document {
            title: title.into(),
            blocks: parse_blocks(markdown),
        }
    }

    /// Every table in the document, in reading order, with the nearest
    /// preceding heading as its name. Used by the tabular writers.
    pub fn tables(&self) -> Vec<(Option<String>, &Table)> {
        fn walk<'a>(
            blocks: &'a [Block],
            heading: &mut Option<String>,
            out: &mut Vec<(Option<String>, &'a Table)>,
        ) {
            for block in blocks {
                match block {
                    Block::Heading { content, .. } => *heading = Some(plain_text(content)),
                    Block::Table(t) => out.push((heading.clone(), t)),
                    Block::Chart(c) => {
                        out.push((c.title.clone().or_else(|| heading.clone()), c.table()))
                    }
                    Block::Quote(b) | Block::Callout { body: b, .. } => walk(b, heading, out),
                    Block::List { items, .. } => {
                        for item in items {
                            walk(&item.blocks, heading, out);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.blocks, &mut None, &mut out);
        out
    }

    /// Every fenced code block, in reading order.
    pub fn code_blocks(&self) -> Vec<(Option<&str>, &str)> {
        fn walk<'a>(blocks: &'a [Block], out: &mut Vec<(Option<&'a str>, &'a str)>) {
            for block in blocks {
                match block {
                    Block::Code { lang, text } => out.push((lang.as_deref(), text.as_str())),
                    Block::Quote(b) | Block::Callout { body: b, .. } => walk(b, out),
                    Block::List { items, .. } => {
                        for item in items {
                            walk(&item.blocks, out);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.blocks, &mut out);
        out
    }
}

enum Span {
    Emph,
    Strong,
    Strike,
}

enum Frame {
    Root(Vec<Block>),
    Para(Vec<Inline>),
    Heading(u8, Vec<Inline>),
    Quote(Vec<Block>),
    List {
        ordered: bool,
        start: u64,
        items: Vec<ListItem>,
    },
    Item {
        checked: Option<bool>,
        blocks: Vec<Block>,
        inlines: Vec<Inline>,
    },
    Code {
        lang: Option<String>,
        text: String,
    },
    Table {
        aligns: Vec<Align>,
        header: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
        row: Vec<Vec<Inline>>,
    },
    Cell(Vec<Inline>),
    Footnote(String, Vec<Block>),
    Span(Span, Vec<Inline>),
    Link {
        url: String,
        content: Vec<Inline>,
    },
    Image {
        src: String,
        alt: String,
    },
    /// Containers with no model equivalent (footnote bodies, raw HTML, ...).
    Ignore,
}

fn push_text(target: &mut Vec<Inline>, text: &str) {
    if let Some(Inline::Text(last)) = target.last_mut() {
        last.push_str(text);
    } else {
        target.push(Inline::Text(text.to_owned()));
    }
}

/// `==words==` inside a piece of text as a highlight. The marks must hug the words, so a
/// comparison (`a == b`) stays text.
fn with_marks(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(inlines.len());
    for inline in inlines {
        let Inline::Text(text) = inline else {
            out.push(match inline {
                Inline::Emph(c) => Inline::Emph(with_marks(c)),
                Inline::Strong(c) => Inline::Strong(with_marks(c)),
                other => other,
            });
            continue;
        };
        let mut rest = text.as_str();
        while let Some((before, words, after)) = next_mark(rest) {
            if !before.is_empty() {
                out.push(Inline::Text(before.to_owned()));
            }
            out.push(Inline::Mark(vec![Inline::Text(words.to_owned())]));
            rest = after;
        }
        if !rest.is_empty() {
            out.push(Inline::Text(rest.to_owned()));
        }
    }
    out
}

/// The first `==words==` of `text`: what is before it, the words, what is after it.
fn next_mark(text: &str) -> Option<(&str, &str, &str)> {
    let mut from = 0;
    while let Some(at) = text[from..].find("==").map(|i| i + from) {
        let inner = &text[at + 2..];
        let hugs = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace() && c != '=');
        let stands_alone = !text[..at].ends_with(|c: char| c.is_alphanumeric() || c == '=');
        if stands_alone
            && hugs(inner.chars().next())
            && let Some(end) = inner.find("==")
            && hugs(inner[..end].chars().next_back())
        {
            return Some((&text[..at], &inner[..end], &inner[end + 2..]));
        }
        from = at + 2;
    }
    None
}

fn flush_item_inlines(blocks: &mut Vec<Block>, inlines: &mut Vec<Inline>) {
    if !inlines.is_empty() {
        blocks.push(Block::Paragraph(with_marks(std::mem::take(inlines))));
    }
}

fn push_block(stack: &mut [Frame], block: Block) {
    match stack.last_mut() {
        Some(Frame::Root(blocks))
        | Some(Frame::Quote(blocks))
        | Some(Frame::Footnote(_, blocks)) => blocks.push(block),
        Some(Frame::Item {
            blocks, inlines, ..
        }) => {
            flush_item_inlines(blocks, inlines);
            blocks.push(block);
        }
        _ => {}
    }
}

fn push_inline(stack: &mut [Frame], inline: Inline) {
    let target = match stack.last_mut() {
        Some(Frame::Para(v))
        | Some(Frame::Heading(_, v))
        | Some(Frame::Cell(v))
        | Some(Frame::Span(_, v)) => v,
        Some(Frame::Link { content, .. }) => content,
        Some(Frame::Item { inlines, .. }) => inlines,
        Some(Frame::Image { alt, .. }) => {
            // Image alt text is plain text by definition.
            alt.push_str(&plain_text(&[inline]));
            return;
        }
        _ => return,
    };
    match inline {
        Inline::Text(t) => push_text(target, &t),
        other => target.push(other),
    }
}

/// Most quotes and lists kept one inside another, and most emphasis marks. The writers and the
/// page layout call themselves once for each level, so a long email thread with a quote mark for
/// every reply could end the process. Deeper text moves up a level; nothing is lost but its indent.
const MAX_NESTED_BLOCKS: usize = 12;
const MAX_NESTED_SPANS: usize = 8;

/// Whether `stack` already holds as many quotes and lists as are kept.
fn blocks_are_full(stack: &[Frame]) -> bool {
    stack
        .iter()
        .filter(|f| matches!(f, Frame::Quote(_) | Frame::List { .. }))
        .nth(MAX_NESTED_BLOCKS - 1)
        .is_some()
}

fn spans_are_full(stack: &[Frame]) -> bool {
    stack
        .iter()
        .rev()
        .take_while(|f| matches!(f, Frame::Span(..) | Frame::Link { .. }))
        .nth(MAX_NESTED_SPANS - 1)
        .is_some()
}

fn is_span(end: &TagEnd) -> bool {
    matches!(
        end,
        TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough
    )
}

fn parse_blocks(markdown: &str) -> Vec<Block> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    // Footnotes are numbered in the order they are first pointed at and listed at the end.
    let mut numbered: Vec<String> = Vec::new();
    let mut notes: Vec<(String, Vec<Block>)> = Vec::new();

    let mut stack = vec![Frame::Root(Vec::new())];
    // Raw HTML is dropped, except that inline `<svg>` charts are rebuilt from
    // an allowlist (`svg.rs`). `html` gathers a block of HTML; `svg_raw` gathers
    // an `<svg>` that sits inside a paragraph, text and all, up to `</svg>`.
    let mut html = String::new();
    let mut svg_raw: Option<String> = None;
    let mut charts: Vec<String> = Vec::new();
    // Emphasis marks open past the most that are kept: their text goes to the last one kept.
    let mut spans_past = 0usize;
    for event in Parser::new_ext(markdown, options) {
        if !matches!(event, Event::Html(_)) && !html.is_empty() {
            charts.extend(crate::svg::extract_svgs(&std::mem::take(&mut html)));
        }
        if let Some(raw) = svg_raw.as_mut() {
            match &event {
                Event::InlineHtml(t) | Event::Html(t) => {
                    raw.push_str(t);
                    if t.to_ascii_lowercase().contains("</svg") {
                        charts.extend(crate::svg::extract_svgs(raw));
                        svg_raw = None;
                    }
                }
                Event::Text(t) | Event::Code(t) => raw.push_str(t),
                Event::SoftBreak | Event::HardBreak => raw.push('\n'),
                Event::End(_) => {
                    // The paragraph ended before the svg did: give up on it.
                    svg_raw = None;
                }
                _ => {}
            }
            if svg_raw.is_some() {
                continue;
            }
        }
        match event {
            Event::Html(t) => html.push_str(&t),
            Event::InlineHtml(t) if t.len() >= 4 && t[..4].eq_ignore_ascii_case("<svg") => {
                if t.to_ascii_lowercase().contains("</svg") {
                    charts.extend(crate::svg::extract_svgs(&t));
                } else {
                    svg_raw = Some(t.into_string());
                }
            }
            // The only way to write two lines in a table cell.
            Event::InlineHtml(t) if is_line_break(&t) => push_inline(&mut stack, Inline::HardBreak),
            Event::Start(tag) if is_span(&tag.to_end()) && spans_are_full(&stack) => {
                spans_past += 1;
            }
            Event::End(end) if is_span(&end) && spans_past > 0 => spans_past -= 1,
            Event::Start(tag) => start(&mut stack, tag),
            Event::End(TagEnd::FootnoteDefinition) => {
                if let Some(Frame::Footnote(label, blocks)) = stack.pop() {
                    notes.push((label, blocks));
                }
            }
            Event::End(end) => {
                finish(&mut stack, end);
                drain_charts(&mut stack, &mut charts);
            }
            Event::Text(t) => match stack.last_mut() {
                Some(Frame::Code { text, .. }) => text.push_str(&t),
                _ => push_inline(&mut stack, Inline::Text(t.into_string())),
            },
            Event::Code(c) => push_inline(&mut stack, Inline::Code(c.into_string())),
            Event::SoftBreak => push_inline(&mut stack, Inline::SoftBreak),
            Event::HardBreak => push_inline(&mut stack, Inline::HardBreak),
            Event::Rule => push_block(&mut stack, Block::Rule),
            Event::TaskListMarker(done) => {
                // In a list with blank lines between its items the box sits in a paragraph.
                let item = stack.iter_mut().rev().find_map(|f| match f {
                    Frame::Item { checked, .. } => Some(checked),
                    _ => None,
                });
                if let Some(checked) = item {
                    *checked = Some(done);
                }
            }
            Event::FootnoteReference(label) => {
                let n = match numbered.iter().position(|l| l == label.as_ref()) {
                    Some(i) => i + 1,
                    None => {
                        numbered.push(label.into_string());
                        numbered.len()
                    }
                };
                push_inline(&mut stack, Inline::Text(format!("[{n}]")))
            }
            // Other raw HTML never reaches a shareable document.
            _ => {}
        }
        drain_charts(&mut stack, &mut charts);
    }
    charts.extend(crate::svg::extract_svgs(&html));
    drain_charts(&mut stack, &mut charts);
    let mut blocks = match stack.pop() {
        Some(Frame::Root(blocks)) => blocks,
        _ => Vec::new(),
    };
    append_notes(&mut blocks, &numbered, notes);
    blocks
}

/// The footnotes as a numbered list under a "Notes" heading, in the order the text points at them.
fn append_notes(
    blocks: &mut Vec<Block>,
    numbered: &[String],
    mut notes: Vec<(String, Vec<Block>)>,
) {
    if notes.is_empty() {
        return;
    }
    // A note nothing points at goes last: its words are still the writer's.
    notes.sort_by_key(|(label, _)| {
        numbered
            .iter()
            .position(|l| l == label)
            .unwrap_or(usize::MAX)
    });
    blocks.push(Block::Heading {
        level: 2,
        content: vec![Inline::Text("Notes".into())],
    });
    blocks.push(Block::List {
        ordered: true,
        start: 1,
        items: notes
            .into_iter()
            .map(|(_, blocks)| ListItem {
                checked: None,
                blocks,
            })
            .collect(),
    });
}

/// Put gathered charts into the document once the top frame can hold blocks.
fn drain_charts(stack: &mut [Frame], charts: &mut Vec<String>) {
    if charts.is_empty()
        || !matches!(
            stack.last(),
            Some(Frame::Root(_) | Frame::Quote(_) | Frame::Item { .. })
        )
    {
        return;
    }
    for svg in std::mem::take(charts) {
        push_block(stack, Block::Svg(svg));
    }
}

fn start(stack: &mut Vec<Frame>, tag: Tag<'_>) {
    let frame = match tag {
        Tag::FootnoteDefinition(label) => Frame::Footnote(label.into_string(), Vec::new()),
        Tag::Paragraph => Frame::Para(Vec::new()),
        Tag::Heading { level, .. } => Frame::Heading(level as u8, Vec::new()),
        Tag::BlockQuote(_) => Frame::Quote(Vec::new()),
        Tag::List(start) => Frame::List {
            ordered: start.is_some(),
            start: start.unwrap_or(1),
            items: Vec::new(),
        },
        Tag::Item => Frame::Item {
            checked: None,
            blocks: Vec::new(),
            inlines: Vec::new(),
        },
        Tag::CodeBlock(kind) => Frame::Code {
            lang: match kind {
                CodeBlockKind::Fenced(l) => l
                    .split_whitespace()
                    .next()
                    .map(str::to_owned)
                    .filter(|l| !l.is_empty()),
                CodeBlockKind::Indented => None,
            },
            text: String::new(),
        },
        Tag::Table(aligns) => Frame::Table {
            aligns: aligns
                .into_iter()
                .map(|a| match a {
                    Alignment::Right => Align::Right,
                    Alignment::Center => Align::Center,
                    _ => Align::Left,
                })
                .collect(),
            header: Vec::new(),
            rows: Vec::new(),
            row: Vec::new(),
        },
        // Header and body rows are folded into the Table frame.
        Tag::TableHead | Tag::TableRow => return,
        Tag::TableCell => Frame::Cell(Vec::new()),
        Tag::Emphasis => Frame::Span(Span::Emph, Vec::new()),
        Tag::Strong => Frame::Span(Span::Strong, Vec::new()),
        Tag::Strikethrough => Frame::Span(Span::Strike, Vec::new()),
        Tag::Link { dest_url, .. } => Frame::Link {
            url: dest_url.into_string(),
            content: Vec::new(),
        },
        Tag::Image { dest_url, .. } => Frame::Image {
            src: dest_url.into_string(),
            alt: String::new(),
        },
        _ => Frame::Ignore,
    };
    stack.push(frame);
}

fn finish(stack: &mut Vec<Frame>, end: TagEnd) {
    match end {
        TagEnd::TableHead => {
            if let Some(Frame::Table { header, row, .. }) = stack.last_mut() {
                *header = std::mem::take(row);
            }
            return;
        }
        TagEnd::TableRow => {
            if let Some(Frame::Table { rows, row, .. }) = stack.last_mut() {
                rows.push(std::mem::take(row));
            }
            return;
        }
        _ => {}
    }
    let Some(frame) = stack.pop() else { return };
    match frame {
        Frame::Para(content) if content.is_empty() => {}
        Frame::Para(content) => push_block(stack, Block::Paragraph(with_marks(content))),
        Frame::Heading(level, content) => push_block(
            stack,
            Block::Heading {
                level,
                content: with_marks(content),
            },
        ),
        Frame::Quote(blocks) if blocks_are_full(stack) => {
            for block in blocks {
                push_block(stack, block);
            }
        }
        Frame::Quote(blocks) => push_block(stack, into_quote_or_callout(blocks)),
        Frame::List { items, .. } if blocks_are_full(stack) => {
            for block in items.into_iter().flat_map(|item| item.blocks) {
                push_block(stack, block);
            }
        }
        Frame::List {
            ordered,
            start,
            items,
        } => push_block(
            stack,
            Block::List {
                ordered,
                start,
                items,
            },
        ),
        Frame::Item {
            checked,
            mut blocks,
            mut inlines,
        } => {
            flush_item_inlines(&mut blocks, &mut inlines);
            if let Some(Frame::List { items, .. }) = stack.last_mut() {
                items.push(ListItem { checked, blocks });
            }
        }
        Frame::Code { lang, text } => {
            let chart = (lang.as_deref() == Some("chart"))
                .then(|| Chart::parse(&text))
                .flatten();
            push_block(
                stack,
                match chart {
                    Some(c) => Block::Chart(c),
                    None => Block::Code {
                        lang,
                        text: text.trim_end_matches('\n').to_owned(),
                    },
                },
            )
        }
        Frame::Table {
            aligns,
            header,
            rows,
            ..
        } => push_block(
            stack,
            Block::Table(Table {
                aligns,
                header,
                rows,
            }),
        ),
        Frame::Cell(content) => {
            if let Some(Frame::Table { row, .. }) = stack.last_mut() {
                row.push(with_marks(content));
            }
        }
        Frame::Span(kind, content) => push_inline(
            stack,
            match kind {
                Span::Emph => Inline::Emph(content),
                Span::Strong => Inline::Strong(content),
                Span::Strike => Inline::Strike(content),
            },
        ),
        Frame::Link { url, content } => push_inline(stack, Inline::Link { url, content }),
        Frame::Image { src, alt } => push_inline(stack, Inline::Image { alt, src }),
        Frame::Root(_) | Frame::Footnote(..) | Frame::Ignore => {}
    }
}

/// A quote whose first line is `[!kind] Title` is a callout.
fn into_quote_or_callout(mut blocks: Vec<Block>) -> Block {
    let Some(Block::Paragraph(first)) = blocks.first() else {
        return Block::Quote(blocks);
    };
    let Some(Inline::Text(lead)) = first.first() else {
        return Block::Quote(blocks);
    };
    // Owned, so the borrow of `blocks` ends before the paragraph is taken out.
    let lead = lead.clone();
    let Some(rest) = lead.strip_prefix("[!") else {
        return Block::Quote(blocks);
    };
    let Some(close) = rest.find(']') else {
        return Block::Quote(blocks);
    };
    let kind = rest[..close].trim().to_lowercase();
    if kind.is_empty() || !kind.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Block::Quote(blocks);
    }
    // `[!tip]+` and `[!tip]-` mark foldable callouts in Obsidian; folding means
    // nothing on paper.
    let after = rest[close + 1..].trim_start_matches(['+', '-']);

    let Block::Paragraph(inlines) = blocks.remove(0) else {
        unreachable!("checked above")
    };
    let split = inlines
        .iter()
        .position(|i| matches!(i, Inline::SoftBreak | Inline::HardBreak));
    let (title_part, body_part) = match split {
        Some(i) => (&inlines[..i], &inlines[i + 1..]),
        None => (&inlines[..], &inlines[inlines.len()..]),
    };
    let mut title_inlines: Vec<Inline> = Vec::new();
    push_text(&mut title_inlines, after);
    title_inlines.extend(title_part.iter().skip(1).cloned());
    let title = plain_text(&title_inlines).trim().to_owned();

    let mut body = Vec::new();
    if !body_part.is_empty() {
        body.push(Block::Paragraph(body_part.to_vec()));
    }
    body.extend(blocks);
    Block::Callout {
        kind,
        title: (!title.is_empty()).then_some(title),
        body,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(md: &str) -> Vec<Block> {
        Document::from_markdown("t", md).blocks
    }

    /// How many levels the blocks go down, quotes, callouts and lists each counting one.
    fn levels(blocks: &[Block]) -> usize {
        let below = |b: &Block| match b {
            Block::Quote(b) | Block::Callout { body: b, .. } => 1 + levels(b),
            Block::List { items, .. } => {
                1 + items.iter().map(|i| levels(&i.blocks)).max().unwrap_or(0)
            }
            _ => 0,
        };
        blocks.iter().map(below).max().unwrap_or(0)
    }

    #[test]
    fn a_long_thread_of_replies_keeps_every_word_and_only_so_many_levels() {
        let thread: String = (1..=40)
            .map(|n| format!("{} reply {n}\n{}\n", ">".repeat(n), ">".repeat(n)))
            .collect();
        let list: String = (1..=40)
            .map(|n| format!("{}- item {n}\n", "  ".repeat(n - 1)))
            .collect();
        for (md, word) in [(thread, "reply"), (list, "item")] {
            let doc = Document::from_markdown("T", &md);
            assert_eq!(levels(&doc.blocks), MAX_NESTED_BLOCKS);
            let text = crate::markdown::to_markdown(&doc);
            let mut from = 0;
            for n in 1..=40 {
                let at = text[from..].find(&format!("{word} {n}"));
                from += at.unwrap_or_else(|| panic!("{word} {n} is missing or out of order"));
            }
        }
        // As deep as is kept, nothing changes.
        let twelve = format!("{}words", "> ".repeat(MAX_NESTED_BLOCKS));
        assert_eq!(levels(&parse(&twelve)), MAX_NESTED_BLOCKS);
    }

    #[test]
    fn emphasis_inside_emphasis_without_end_keeps_its_words() {
        let md = format!("{}middle{} after", "**a *b ".repeat(50), "* c**".repeat(50));
        let blocks = parse(&md);
        let Block::Paragraph(line) = &blocks[0] else {
            panic!("not a paragraph");
        };
        let text = plain_text(line);
        assert_eq!(text.matches('a').count(), 51);
        assert!(text.contains("middle") && text.ends_with(" after"));
        fn deep(line: &[Inline]) -> usize {
            let below = |i: &Inline| match i {
                Inline::Emph(c) | Inline::Strong(c) => 1 + deep(c),
                _ => 0,
            };
            line.iter().map(below).max().unwrap_or(0)
        }
        assert_eq!(deep(line), MAX_NESTED_SPANS);
    }

    #[test]
    fn footnotes_are_numbered_and_listed_at_the_end_not_printed_as_markup() {
        let md = "Rain fell[^src] and again[^two], see[^src].\n\n[^two]: A second note.\n\n[^src]: Weather office, **2026**.\n\nAfter.\n";
        let doc = Document::from_markdown("T", md);
        let text = |b: &Block| match b {
            Block::Paragraph(i) => plain_text(i),
            _ => String::new(),
        };
        assert_eq!(text(&doc.blocks[0]), "Rain fell[1] and again[2], see[1].");
        assert_eq!(text(&doc.blocks[1]), "After.");
        assert!(
            matches!(&doc.blocks[2], Block::Heading { content, .. } if plain_text(content) == "Notes")
        );
        let Block::List {
            ordered: true,
            items,
            ..
        } = &doc.blocks[3]
        else {
            panic!("{:?}", doc.blocks);
        };
        assert_eq!(text(&items[0].blocks[0]), "Weather office, 2026.");
        assert_eq!(text(&items[1].blocks[0]), "A second note.");
    }

    #[test]
    fn headings_paragraphs_and_inline_styles() {
        let blocks = parse("## Hi\n\nSome **bold** and *it* and `code` and ~~gone~~.\n");
        assert!(matches!(&blocks[0], Block::Heading { level: 2, .. }));
        let Block::Paragraph(p) = &blocks[1] else {
            panic!("expected paragraph")
        };
        assert!(p.iter().any(|i| matches!(i, Inline::Strong(_))));
        assert!(p.iter().any(|i| matches!(i, Inline::Emph(_))));
        assert!(p.contains(&Inline::Code("code".into())));
        assert!(p.iter().any(|i| matches!(i, Inline::Strike(_))));
    }

    #[test]
    fn tight_list_items_become_paragraphs() {
        let blocks = parse("- one\n- two\n  - nested\n");
        let Block::List { ordered, items, .. } = &blocks[0] else {
            panic!("expected list")
        };
        assert!(!ordered);
        assert_eq!(items.len(), 2);
        assert!(matches!(items[0].blocks[0], Block::Paragraph(_)));
        assert!(matches!(items[1].blocks[1], Block::List { .. }));
    }

    #[test]
    fn ordered_list_keeps_its_start_number() {
        let blocks = parse("3. c\n4. d\n");
        assert!(matches!(
            &blocks[0],
            Block::List {
                ordered: true,
                start: 3,
                ..
            }
        ));
    }

    #[test]
    fn task_items_carry_their_state() {
        let blocks = parse("- [x] done\n- [ ] todo\n");
        let Block::List { items, .. } = &blocks[0] else {
            panic!()
        };
        assert_eq!(items[0].checked, Some(true));
        assert_eq!(items[1].checked, Some(false));
    }

    #[test]
    fn tables_keep_alignment_header_and_rows() {
        let blocks = parse("| a | b |\n|:--|--:|\n| 1 | 2 |\n| 3 | 4 |\n");
        let Block::Table(t) = &blocks[0] else {
            panic!("expected table")
        };
        assert_eq!(t.aligns, vec![Align::Left, Align::Right]);
        assert_eq!(plain_text(&t.header[0]), "a");
        assert_eq!(t.rows.len(), 2);
        assert_eq!(plain_text(&t.rows[1][1]), "4");
        assert_eq!(t.columns(), 2);
    }

    #[test]
    fn callouts_are_recognised_with_title_and_body() {
        let blocks = parse("> [!tip] Remember\n> Bring the forms.\n");
        let Block::Callout { kind, title, body } = &blocks[0] else {
            panic!("expected callout, got {:?}", blocks[0])
        };
        assert_eq!(kind, "tip");
        assert_eq!(title.as_deref(), Some("Remember"));
        assert_eq!(body.len(), 1);
    }

    #[test]
    fn foldable_callout_without_title_is_still_a_callout() {
        let blocks = parse("> [!warning]-\n> Careful.\n");
        let Block::Callout { kind, title, body } = &blocks[0] else {
            panic!("expected callout")
        };
        assert_eq!(kind, "warning");
        assert!(title.is_none());
        assert_eq!(body.len(), 1);
    }

    #[test]
    fn ordinary_quotes_stay_quotes() {
        assert!(matches!(&parse("> just a quote\n")[0], Block::Quote(_)));
        assert!(matches!(&parse("> [not a callout]\n")[0], Block::Quote(_)));
    }

    #[test]
    fn code_blocks_keep_language_and_text() {
        let blocks = parse("```rust\nfn main() {}\n```\n");
        assert_eq!(
            blocks[0],
            Block::Code {
                lang: Some("rust".into()),
                text: "fn main() {}".into()
            }
        );
    }

    #[test]
    fn images_and_links_survive() {
        let blocks = parse("![alt text](pic.png) and [site](https://example.com)\n");
        let Block::Paragraph(p) = &blocks[0] else {
            panic!()
        };
        assert!(p.contains(&Inline::Image {
            alt: "alt text".into(),
            src: "pic.png".into()
        }));
        assert!(
            p.iter()
                .any(|i| matches!(i, Inline::Link { url, .. } if url == "https://example.com"))
        );
    }

    #[test]
    fn raw_html_is_dropped() {
        let blocks = parse("before <b>x</b> after\n\n<div>gone</div>\n");
        assert!(!format!("{blocks:?}").contains("div"));
    }

    #[test]
    fn inline_svg_becomes_a_chart_block() {
        for md in [
            "intro\n\n<div><svg viewBox=\"0 0 9 9\"><rect width=\"4\" height=\"4\"/></svg></div>\n\nafter\n",
            "intro\n\n<svg viewBox=\"0 0 9 9\"><text>bar chart</text></svg>\n\nafter\n",
            "intro\n<svg viewBox=\"0 0 9 9\"><text>bar chart</text></svg>\nafter\n",
        ] {
            let blocks = parse(md);
            let n = blocks.iter().filter(|b| matches!(b, Block::Svg(_))).count();
            assert_eq!(n, 1, "{md}: {blocks:?}");
            assert!(!format!("{blocks:?}").contains("div"), "{blocks:?}");
        }
    }

    #[test]
    fn tables_and_code_are_found_through_nesting() {
        let doc = Document::from_markdown(
            "t",
            "## Sites\n\n| a |\n|---|\n| 1 |\n\n> [!note]\n> ```py\n> x = 1\n> ```\n",
        );
        let tables = doc.tables();
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].0.as_deref(), Some("Sites"));
        assert_eq!(doc.code_blocks()[0].0, Some("py"));
    }
}
