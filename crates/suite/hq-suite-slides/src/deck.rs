//! A slides note as cards.
//!
//! A slides note is ordinary markdown (`docs/suite/HQMD.md`, "Docs and slides"): the level 1
//! heading is the deck's title and each level 2 heading starts a card. A line `<!-- layout: NAME -->`
//! under a card's heading picks its layout. Text between the title and the first card is the title
//! card's subtitle. A horizontal rule splits a two-column card. Comments under a card's heading, or
//! before the first card for the whole deck, set its look: `<!-- transition: fade slow -->`,
//! `<!-- background: #1F3A5F -->` and `<!-- color: #FFFFFF -->`. A card's own comment wins.

use hq_export::doc::{Block, Document, Inline, ListItem, plain_text};

/// Most cards one deck may hold, so a hostile note cannot ask for unbounded memory.
pub const MAX_CARDS: usize = 500;
/// Deepest list nesting a card shows.
const MAX_LEVEL: u8 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Content,
    TwoColumn,
}

impl Layout {
    /// The layout a name picks, or `None` for a name the suite does not have.
    pub fn named(name: &str) -> Option<Layout> {
        match name.trim().to_ascii_lowercase().as_str() {
            "content" | "title" => Some(Layout::Content),
            "two-column" | "two-columns" => Some(Layout::TwoColumn),
            _ => None,
        }
    }
}

/// How a card moves in. `None` cancels a deck-wide transition for one card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    None,
    Fade,
    Push,
    Wipe,
    Split,
    Cover,
    Dissolve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Speed {
    Slow,
    #[default]
    Medium,
    Fast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transition {
    pub kind: Kind,
    pub speed: Speed,
}

/// The names `<!-- transition: NAME [slow|medium|fast] -->` takes.
pub const TRANSITION_NAMES: &str = "fade, push, wipe, split, cover, dissolve, none";

impl Transition {
    /// The transition a comment's text picks (`fade`, `push slow`), or `None` for text the suite
    /// does not know.
    pub fn parse(text: &str) -> Option<Transition> {
        let mut words = text.split_whitespace();
        let kind = match words.next()?.to_ascii_lowercase().as_str() {
            "none" => Kind::None,
            "fade" => Kind::Fade,
            "push" => Kind::Push,
            "wipe" => Kind::Wipe,
            "split" => Kind::Split,
            "cover" => Kind::Cover,
            "dissolve" => Kind::Dissolve,
            _ => return None,
        };
        let speed = match words.next().map(str::to_ascii_lowercase).as_deref() {
            None | Some("medium") | Some("med") => Speed::Medium,
            Some("slow") => Speed::Slow,
            Some("fast") => Speed::Fast,
            _ => return None,
        };
        words.next().is_none().then_some(Transition { kind, speed })
    }
}

/// A colour as six uppercase hex digits, from `#1F3A5F`, `1f3a5f` or `#fff`.
pub fn parse_color(text: &str) -> Option<String> {
    let hex = text.trim().trim_start_matches('#');
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => Some(hex.to_ascii_uppercase()),
        3 => Some(
            hex.chars()
                .flat_map(|c| [c, c])
                .collect::<String>()
                .to_ascii_uppercase(),
        ),
        _ => None,
    }
}

/// What a card looks like beyond its words. Each part is unset until a comment sets it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Look {
    pub transition: Option<Transition>,
    /// Six uppercase hex digits.
    pub background: Option<String>,
    /// The text colour, six uppercase hex digits.
    pub color: Option<String>,
}

impl Look {
    /// This look with `base` filling every part it leaves unset.
    fn over(&self, base: &Look) -> Look {
        Look {
            transition: self.transition.or(base.transition),
            background: self.background.clone().or_else(|| base.background.clone()),
            color: self.color.clone().or_else(|| base.color.clone()),
        }
    }
}

/// Contrast ratio below which a card's colours are reported (WCAG's bar for large text).
const MIN_CONTRAST: f64 = 3.0;
/// The slide background and text colour the theme gives a card that sets neither.
const THEME_BACKGROUND: &str = "FFFFFF";
const THEME_TEXT: &str = "000000";

fn luminance(hex: &str) -> f64 {
    let channel = |i: usize| {
        let v = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0)) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(0) + 0.7152 * channel(2) + 0.0722 * channel(4)
}

/// The contrast ratio of two six-digit colours, 1 (none) to 21.
pub fn contrast(a: &str, b: &str) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// A run of text with its emphasis.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Bullet {
        level: u8,
        runs: Vec<Run>,
    },
    Number {
        level: u8,
        runs: Vec<Run>,
    },
    Paragraph(Vec<Run>),
    Code(String),
    Table(Vec<Vec<String>>),
    /// A linked picture, by the path the note wrote. Placed only if the caller can supply it.
    Picture {
        src: String,
        alt: String,
    },
    /// A chart the file can draw (bar, line, pie, donut), placed as a picture like a linked one.
    Chart(hq_export::chart::Chart),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Card {
    pub title: String,
    pub layout: Layout,
    /// One column, or two when the layout is `two-column` (split at the first rule).
    pub columns: Vec<Vec<Item>>,
    /// Speaker notes, one paragraph each: `<!-- notes: ... -->` under the card's heading.
    pub notes: Vec<String>,
    /// The card's own look over the deck's.
    pub look: Look,
}

impl Deck {
    /// The dark colour of table headers, bars and charts, six hex digits: the note's own colour,
    /// else the brand's, else the house blue.
    pub fn accent_color(&self) -> String {
        self.accent
            .as_deref()
            .and_then(hq_export::hex6)
            .or_else(|| self.brand.as_ref().map(|b| b.strong.clone()))
            .unwrap_or_else(|| crate::pptx::DEFAULT_ACCENT.to_string())
    }

    /// The pale fill behind a banded row.
    pub fn band_color(&self) -> String {
        match &self.brand {
            Some(b) => b.band.clone(),
            None => hq_export::tint(&self.accent_color(), 0.92),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Deck {
    /// The look every card has unless it says otherwise; the title card has it as it is.
    pub look: Look,
    /// The brand colour (six hex digits) the file's bars, table headers and theme use, in place
    /// of the house blue. Set by the caller from the note's `suite_accent`.
    pub accent: Option<String>,
    /// The brand the deck is for. Set by the caller from the note's `suite_brand`.
    pub brand: Option<std::sync::Arc<hq_export::BrandLook>>,
    /// Sentences about a transition or colour the suite could not use, or that is hard to read.
    pub look_problems: Vec<String>,
    pub title: String,
    /// The title card's subtitle, if the note has text between its title and its first card.
    pub subtitle: Vec<Vec<Run>>,
    pub cards: Vec<Card>,
    /// Layout names a card asked for that the suite does not have (the card uses `content`).
    pub unknown_layouts: Vec<String>,
}

fn runs(
    inlines: &[Inline],
    out: &mut Vec<Run>,
    bold: bool,
    italic: bool,
    pictures: &mut Vec<(String, String)>,
) {
    for i in inlines {
        match i {
            Inline::Text(t) => out.push(Run {
                text: t.clone(),
                bold,
                italic,
                code: false,
            }),
            Inline::Code(t) => out.push(Run {
                text: t.clone(),
                bold,
                italic,
                code: true,
            }),
            Inline::Strong(c) => runs(c, out, true, italic, pictures),
            Inline::Emph(c) => runs(c, out, bold, true, pictures),
            Inline::Strike(c) | Inline::Mark(c) => runs(c, out, bold, italic, pictures),
            Inline::Link { content, .. } => runs(content, out, bold, italic, pictures),
            Inline::Image { src, alt } => pictures.push((src.clone(), alt.clone())),
            Inline::SoftBreak => out.push(Run {
                text: " ".into(),
                bold,
                italic,
                code: false,
            }),
            Inline::HardBreak => out.push(Run {
                text: "\n".into(),
                bold,
                italic,
                code: false,
            }),
        }
    }
}

/// Puts the pictures found in a piece of text after it, as items of their own.
fn flush(pictures: &mut Vec<(String, String)>, out: &mut Vec<Item>) {
    for (src, alt) in pictures.drain(..) {
        out.push(Item::Picture { src, alt });
    }
}

fn run_list(inlines: &[Inline], pictures: &mut Vec<(String, String)>) -> Vec<Run> {
    let mut out = Vec::new();
    runs(inlines, &mut out, false, false, pictures);
    out
}

fn list_items(
    ordered: bool,
    items: &[ListItem],
    level: u8,
    out: &mut Vec<Item>,
    pictures: &mut Vec<(String, String)>,
) {
    for item in items {
        for block in &item.blocks {
            match block {
                Block::Paragraph(inlines) => {
                    let r = run_list(inlines, pictures);
                    out.push(if ordered {
                        Item::Number { level, runs: r }
                    } else {
                        Item::Bullet { level, runs: r }
                    });
                    flush(pictures, out);
                }
                Block::List {
                    ordered: inner,
                    items,
                    ..
                } => list_items(*inner, items, (level + 1).min(MAX_LEVEL), out, pictures),
                other => blocks_to_items(std::slice::from_ref(other), out, pictures),
            }
        }
    }
}

fn blocks_to_items(blocks: &[Block], out: &mut Vec<Item>, pictures: &mut Vec<(String, String)>) {
    for block in blocks {
        match block {
            Block::Paragraph(inlines) => {
                let r = run_list(inlines, pictures);
                if !r.is_empty() {
                    out.push(Item::Paragraph(r));
                }
                flush(pictures, out);
            }
            Block::Heading { content, .. } => {
                let r = run_list(content, pictures);
                if !r.is_empty() {
                    out.push(Item::Paragraph(
                        r.into_iter().map(|run| Run { bold: true, ..run }).collect(),
                    ));
                }
            }
            Block::List { ordered, items, .. } => list_items(*ordered, items, 0, out, pictures),
            Block::Quote(inner) => blocks_to_items(inner, out, pictures),
            Block::Callout { body, .. } => blocks_to_items(body, out, pictures),
            Block::Code { text, .. } => out.push(Item::Code(text.clone())),
            Block::Table(t) => {
                let mut rows = Vec::new();
                rows.push(t.header.iter().map(|c| plain_text(c)).collect());
                for r in &t.rows {
                    rows.push(r.iter().map(|c| plain_text(c)).collect());
                }
                out.push(Item::Table(rows));
            }
            // A chart the writer can draw is drawn; any other carries its numbers as a table.
            Block::Chart(c) if c.drawable() => out.push(Item::Chart(c.clone())),
            Block::Chart(c) => blocks_to_items(&c.as_blocks(), out, pictures),
            Block::Rule | Block::Svg(_) => {}
        }
    }
}

/// What a card's comments say: the layout name, the speaker notes and the markdown without them.
struct CardComments {
    layout: Option<String>,
    transition: Option<String>,
    background: Option<String>,
    color: Option<String>,
    notes: Vec<String>,
    markdown: String,
}

/// The look comments of one place (a card, or the deck's head), checked: what could be used, and a
/// sentence for each thing that could not.
fn look_of(c: &CardComments, place: &str, problems: &mut Vec<String>) -> Look {
    let transition = c.transition.as_deref().and_then(|t| {
        let parsed = Transition::parse(t);
        if parsed.is_none() {
            problems.push(format!(
                "{place}: `{t}` is not a transition. Use one of {TRANSITION_NAMES}, then slow, medium or fast if you like."
            ));
        }
        parsed
    });
    let mut color_of = |name: &str, text: &Option<String>| {
        text.as_deref().and_then(|t| {
            let parsed = parse_color(t);
            if parsed.is_none() {
                problems.push(format!(
                    "{place}: `{t}` is not a colour for {name}. Write it as #RRGGBB, for example #1F3A5F."
                ));
            }
            parsed
        })
    };
    let background = color_of("the background", &c.background);
    let color = color_of("the text", &c.color);
    Look {
        transition,
        background,
        color,
    }
}

/// A sentence when a card's text is hard to read on its background, with the theme's colours
/// standing in for whichever one the card leaves unset.
fn contrast_problem(place: &str, look: &Look) -> Option<String> {
    if look.background.is_none() && look.color.is_none() {
        return None;
    }
    let background = look.background.as_deref().unwrap_or(THEME_BACKGROUND);
    let text = look.color.as_deref().unwrap_or(THEME_TEXT);
    (contrast(background, text) < MIN_CONTRAST).then(|| {
        format!("{place}: the text (#{text}) is hard to read on the background (#{background}).")
    })
}

/// The layout and notes comments of a card (`<!-- layout: NAME -->`, `<!-- notes: text -->`, or a notes
/// comment that runs over several lines), and the markdown without them. Comments inside a code
/// fence are code, not comments.
fn take_comments(lines: &[&str]) -> CardComments {
    let mut out = CardComments {
        layout: None,
        transition: None,
        background: None,
        color: None,
        notes: Vec::new(),
        markdown: String::new(),
    };
    let mut kept = Vec::new();
    let mut in_fence = false;
    // The lines of a notes comment that has not closed yet.
    let mut open_notes: Option<Vec<String>> = None;
    for line in lines {
        let t = line.trim();
        if let Some(buf) = open_notes.as_mut() {
            match t.strip_suffix("-->") {
                Some(last) => {
                    buf.push(last.trim().to_string());
                    out.notes.extend(paragraphs(buf));
                    open_notes = None;
                }
                None => buf.push(t.to_string()),
            }
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
        }
        let inner = (!in_fence)
            .then(|| t.strip_prefix("<!--"))
            .flatten()
            .map(str::trim);
        let Some(inner) = inner else {
            kept.push(*line);
            continue;
        };
        if let Some(rest) = inner.strip_prefix("notes:") {
            match rest.strip_suffix("-->") {
                Some(done) => out.notes.extend(paragraphs(&[done.trim().to_string()])),
                None => open_notes = Some(vec![rest.trim().to_string()]),
            }
            continue;
        }
        let setting = inner
            .strip_suffix("-->")
            .map(str::trim)
            .and_then(|c| c.split_once(':'))
            .map(|(k, v)| (k.trim(), v.trim().to_string()));
        let slot = match setting.as_ref().map(|(k, _)| *k) {
            Some("layout") => Some(&mut out.layout),
            Some("transition") => Some(&mut out.transition),
            Some("background") => Some(&mut out.background),
            Some("color") => Some(&mut out.color),
            _ => None,
        };
        match (slot, setting) {
            (Some(slot), Some((_, value))) if slot.is_none() => *slot = Some(value),
            _ => kept.push(*line),
        }
    }
    // A notes comment that never closes is text the person wrote; it is not lost.
    if let Some(buf) = open_notes {
        out.notes.extend(paragraphs(&buf));
    }
    out.markdown = kept.join("\n");
    out
}

/// Notes lines as paragraphs: blank lines separate them, and a paragraph's lines are joined.
fn paragraphs(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for l in lines.iter().map(|l| l.trim()) {
        if l.is_empty() {
            if !current.is_empty() {
                out.push(current.join(" "));
                current.clear();
            }
        } else {
            current.push(l);
        }
    }
    if !current.is_empty() {
        out.push(current.join(" "));
    }
    out
}

/// Splits markdown into the title section and one section per level 2 heading, outside code fences.
fn sections(markdown: &str) -> (Vec<&str>, Vec<(String, Vec<&str>)>) {
    let mut head: Vec<&str> = Vec::new();
    let mut cards: Vec<(String, Vec<&str>)> = Vec::new();
    let mut in_fence = false;
    for line in markdown.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
        }
        if !in_fence && let Some(title) = line.strip_prefix("## ") {
            cards.push((title.trim().to_string(), Vec::new()));
            continue;
        }
        match cards.last_mut() {
            Some((_, body)) => body.push(line),
            None => head.push(line),
        }
    }
    (head, cards)
}

impl Deck {
    /// The deck a slides note's markdown (without its frontmatter) describes. `fallback_title`
    /// names a deck that has no level 1 heading.
    pub fn from_markdown(fallback_title: &str, markdown: &str) -> Deck {
        let (head, card_sections) = sections(markdown);
        let mut deck = Deck {
            title: fallback_title.to_string(),
            ..Deck::default()
        };
        let mut pictures: Vec<(String, String)> = Vec::new();
        let head_comments = take_comments(&head);
        deck.look = look_of(&head_comments, "The deck", &mut deck.look_problems);
        if let Some(p) = contrast_problem("The deck", &deck.look) {
            deck.look_problems.push(p);
        }
        let head_md = head_comments.markdown;
        let head_doc = Document::from_markdown(fallback_title, &head_md);
        let mut subtitle_blocks = Vec::new();
        let mut titled = false;
        for block in &head_doc.blocks {
            match block {
                Block::Heading { level: 1, content } if !titled => {
                    deck.title = plain_text(content);
                    titled = true;
                }
                other => subtitle_blocks.push(other.clone()),
            }
        }
        let mut sub_items = Vec::new();
        blocks_to_items(&subtitle_blocks, &mut sub_items, &mut pictures);
        deck.subtitle = sub_items
            .into_iter()
            .filter_map(|i| match i {
                Item::Paragraph(r)
                | Item::Bullet { runs: r, .. }
                | Item::Number { runs: r, .. } => Some(r),
                _ => None,
            })
            .collect();
        for (title, body) in card_sections.into_iter().take(MAX_CARDS) {
            let comments = take_comments(&body);
            let place = format!("Card \"{title}\"");
            let own = look_of(&comments, &place, &mut deck.look_problems);
            let look = own.over(&deck.look);
            if (own.background.is_some() || own.color.is_some())
                && let Some(p) = contrast_problem(&place, &look)
            {
                deck.look_problems.push(p);
            }
            let (layout_name, md, notes) = (comments.layout, comments.markdown, comments.notes);
            let layout = match layout_name.as_deref() {
                None => Layout::Content,
                Some(n) => Layout::named(n).unwrap_or_else(|| {
                    deck.unknown_layouts.push(n.to_string());
                    Layout::Content
                }),
            };
            let doc = Document::from_markdown(&title, &md);
            let mut columns: Vec<Vec<Item>> = vec![Vec::new()];
            for block in &doc.blocks {
                if matches!(block, Block::Rule) && layout == Layout::TwoColumn && columns.len() == 1
                {
                    columns.push(Vec::new());
                    continue;
                }
                let last = columns.last_mut().expect("one column at least");
                blocks_to_items(std::slice::from_ref(block), last, &mut pictures);
            }
            if layout == Layout::TwoColumn && columns.len() == 1 {
                columns.push(Vec::new());
            }
            deck.cards.push(Card {
                title,
                layout,
                columns,
                notes,
                look,
            });
        }
        deck
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "# Q4 review\n\nPrepared for the board.\n\n## Results\n\n- Revenue **up** 12%\n  - Uganda *strongest*\n- Costs flat\n\n## Plan\n<!-- layout: two-column -->\n\nFirst half\n\n---\n\n1. Hire\n2. Train\n\n## Numbers\n\n| item | qty |\n|---|---|\n| Sugar | 40 |\n\n```\ncode here\n```\n\n## Odd\n<!-- layout: carousel -->\n\nText ![pic](x.png)\n";

    #[test]
    fn a_note_becomes_a_title_card_and_one_card_per_heading() {
        let d = Deck::from_markdown("fallback", NOTE);
        assert_eq!(d.title, "Q4 review");
        assert_eq!(d.subtitle.len(), 1);
        assert_eq!(d.subtitle[0][0].text, "Prepared for the board.");
        let titles: Vec<&str> = d.cards.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Results", "Plan", "Numbers", "Odd"]);
    }

    #[test]
    fn bullets_nest_and_keep_their_emphasis() {
        let d = Deck::from_markdown("x", NOTE);
        let items = &d.cards[0].columns[0];
        assert!(
            matches!(&items[0], Item::Bullet { level: 0, runs } if runs.iter().any(|r| r.bold && r.text == "up"))
        );
        assert!(
            matches!(&items[1], Item::Bullet { level: 1, runs } if runs.iter().any(|r| r.italic))
        );
        assert!(matches!(&items[2], Item::Bullet { level: 0, .. }));
    }

    #[test]
    fn a_two_column_card_splits_at_the_rule_and_an_unknown_layout_is_reported() {
        let d = Deck::from_markdown("x", NOTE);
        let plan = &d.cards[1];
        assert_eq!(plan.layout, Layout::TwoColumn);
        assert_eq!(plan.columns.len(), 2);
        assert!(matches!(&plan.columns[0][0], Item::Paragraph(_)));
        assert!(matches!(&plan.columns[1][0], Item::Number { .. }));
        assert_eq!(d.unknown_layouts, ["carousel"]);
        assert_eq!(d.cards[3].layout, Layout::Content);
        assert!(matches!(&d.cards[3].columns[0][1], Item::Picture { src, .. } if src == "x.png"));
    }

    #[test]
    fn speaker_notes_are_read_from_one_or_several_lines_and_a_fenced_comment_is_code() {
        let md = "# T\n\n## A\n<!-- notes: Say this first. -->\n\n- point\n\n<!-- notes:\nThen this,\nover two lines.\n\nA second paragraph.\n-->\n\n## B\n\n```\n<!-- notes: not a note -->\n```\n\n## C\n<!-- notes: never closed\nstill kept\n";
        let d = Deck::from_markdown("x", md);
        assert_eq!(
            d.cards[0].notes,
            [
                "Say this first.",
                "Then this, over two lines.",
                "A second paragraph."
            ]
        );
        assert!(d.cards[1].notes.is_empty());
        assert!(matches!(&d.cards[1].columns[0][0], Item::Code(c) if c.contains("not a note")));
        assert_eq!(d.cards[2].notes, ["never closed still kept"]);
        assert!(
            matches!(&d.cards[0].columns[0][0], Item::Bullet { .. }),
            "the comments are not slide text"
        );
    }

    #[test]
    fn tables_and_code_are_kept_and_headings_inside_a_fence_do_not_split() {
        let d = Deck::from_markdown(
            "x",
            "# T\n\n## A\n\n```\n## not a card\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
        );
        assert_eq!(d.cards.len(), 1);
        let items = &d.cards[0].columns[0];
        assert!(matches!(&items[0], Item::Code(c) if c.contains("## not a card")));
        assert!(matches!(&items[1], Item::Table(rows) if rows.len() == 2 && rows[1] == ["1", "2"]));
    }

    #[test]
    fn a_note_with_no_title_uses_the_fallback_and_hostile_size_is_capped() {
        let many: String = (0..MAX_CARDS + 50)
            .map(|i| format!("## c{i}\n\ntext\n\n"))
            .collect();
        let d = Deck::from_markdown("Fallback", &many);
        assert_eq!(d.title, "Fallback");
        assert_eq!(d.cards.len(), MAX_CARDS);
    }
}
