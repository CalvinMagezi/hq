//! Document model to Typst markup.
//!
//! Text goes through [`escape`], code and every other free-form string goes
//! through [`literal`] (a Typst string literal), so nothing a note says can
//! become Typst code. Images are read here, once, and handed to the engine as
//! in-memory files under generated names; the note never names a path the
//! engine resolves itself.

use std::fmt::Write as _;
use std::path::Path;

use crate::assets::AssetLoader;
use crate::doc::{Align, Block, Document, Inline, ListItem, Table};
use crate::layout::Layout;
use crate::theme::Theme;
use crate::util::{callout_color, capitalise, safe_url};

/// One page per sheet, or a single tall page (the natural shape for a PNG or
/// SVG of a whole note).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageMode {
    #[default]
    Paged,
    Single,
}

/// Typst does not wrap code, so a long line would run off the page.
const CODE_WRAP_COLUMNS: usize = 92;

/// The Typst source plus the image files it refers to.
pub struct Markup {
    pub source: String,
    pub assets: Vec<(String, Vec<u8>)>,
}

pub fn build(doc: &Document, theme: &Theme, mode: PageMode, asset_root: Option<&Path>) -> Markup {
    let mut w = Writer {
        assets: AssetLoader::new(asset_root),
        nested: 0,
        charts: Vec::new(),
        accent: theme.accent.clone(),
        brand: theme.brand.clone(),
        landscape: theme.landscape && matches!(mode, PageMode::Paged),
        char_twips: theme.char_twips(TABLE_TYPE.char, 11.0),
    };
    let doc = &*crate::layout::settled(doc, theme.layout);
    let body = w.blocks(&doc.blocks);
    let mut source = preamble(doc, theme, mode);
    source.push_str(&crate::typst_brand::page_layout(theme, mode));
    if theme.layout == Layout::Letter {
        if let Some(brand) = &theme.brand {
            source.push_str(&crate::typst_brand::set_up(theme, brand, mode));
            source.push_str(&crate::typst_brand::letterhead(theme, brand, mode));
        }
    } else if let Some(brand) = &theme.brand {
        source.push_str(&crate::typst_brand::set_up(theme, brand, mode));
        source.push_str(&crate::typst_brand::opening(&doc.title, theme, brand, mode));
    } else if theme.cover.is_some() && matches!(mode, PageMode::Paged) {
        // A page of its own: the title low in the upper half, a short rule, the cover lines.
        let _ = write!(
            source,
            "#page(header: none, footer: none)[\n  #v(1fr)\n  #text(size: 34pt, weight: \"bold\", fill: accent, {})\n  #v(10pt)\n  #line(length: 35%, stroke: 2pt + accent)\n  #v(10pt)\n",
            literal(&doc.title)
        );
        for line in theme.cover_lines() {
            let _ = writeln!(
                source,
                "  #block(below: 0.6em, text(size: 14pt, fill: luma(90), {}))",
                literal(&line)
            );
        }
        source.push_str("  #v(2fr)\n]\n\n");
    } else {
        let _ = write!(
            source,
            "#block(below: 1.3em)[#text(size: {}pt, weight: \"bold\", fill: accent, {})\n#v(3pt)\n#line(length: 100%, stroke: 1.2pt + accent)]\n\n",
            if theme.layout == Layout::OnePager {
                18
            } else {
                22
            },
            literal(&doc.title)
        );
    }
    if theme.toc && matches!(mode, PageMode::Paged) {
        source.push_str(
            "#block(below: 0.8em, text(size: 14pt, weight: \"bold\", fill: accent)[Contents])\n#[#show link: set text(fill: luma(25))\n#show link: it => it.body\n#outline(title: none, depth: 3, indent: 1.2em)]\n#v(1em)\n\n",
        );
    }
    source.push_str(&body);
    let mut assets: Vec<(String, Vec<u8>)> = w
        .assets
        .into_assets()
        .into_iter()
        .map(|a| (a.name, a.bytes))
        .collect();
    assets.extend(w.charts);
    if let Some(logo) = theme.brand.as_ref().and_then(|b| b.logo.as_ref()) {
        assets.push((crate::typst_brand::LOGO_FILE.to_owned(), logo.png.clone()));
    }
    Markup { source, assets }
}

fn preamble(doc: &Document, theme: &Theme, mode: PageMode) -> String {
    let mut fonts: Vec<String> = Vec::new();
    if let Some(f) = &theme.font {
        fonts.push(literal(f));
    }
    // Fonts listed after the first match are only reached for glyphs the first
    // lacks; anything still missing falls through to whatever else is installed.
    // Roboto is what an Android phone has, where the embedded Libertinus is left out.
    for f in ["Noto Sans", "Libertinus Serif", "DejaVu Sans", "Roboto"] {
        fonts.push(literal(f));
    }
    let page = match mode {
        PageMode::Paged => format!(
            "#set page(paper: \"a4\", flipped: {flipped}, margin: (x: {x}mm, top: 22mm, bottom: 24mm), {header}footer: context {{\n  set text(size: 8pt, fill: luma(120))\n  [{footer} #h(1fr) #counter(page).display() / #counter(page).final().first()]\n}})\n",
            header = theme.header_line().map_or_else(String::new, |h| format!(
                "header: text(size: 8pt, fill: luma(120), {}), ",
                literal(&h)
            )),
            footer = format_args!("#{}", literal(&theme.footer)),
            flipped = theme.landscape,
            x = if theme.landscape { 15 } else { 20 }
        ),
        PageMode::Single => {
            "#set page(width: 210mm, height: auto, margin: (x: 20mm, y: 16mm))\n".to_owned()
        }
    };
    format!(
        r##"#let accent = rgb({accent})
#set document(title: {title})
{page}#set text(font: ({fonts},), size: 11pt, fill: luma(25))
#set par(leading: 0.68em, spacing: 1.05em)
#set list(indent: 0.3em, body-indent: 0.55em)
#set enum(indent: 0.3em, body-indent: 0.55em)
#set heading(numbering: none)
#show heading: set text(fill: accent)
#show heading.where(level: 1): set text(size: 1.45em)
#show heading.where(level: 2): set text(size: 1.25em)
#show heading.where(level: 3): set text(size: 1.1em)
#show heading: set block(above: 1.4em, below: 0.7em)
#show link: set text(fill: accent)
#show link: underline
#show raw: set text(font: ("DejaVu Sans Mono", "Droid Sans Mono", "Cutive Mono"), size: 0.9em)
#show raw.where(block: false): box.with(fill: luma(242), inset: (x: 3pt), outset: (y: 3pt), radius: 2pt)
#show raw.where(block: true): block.with(fill: luma(245), inset: 9pt, radius: 3pt, width: 100%)
#show quote.where(block: true): it => block(width: 100%, inset: (left: 12pt, y: 5pt), stroke: (left: 2.5pt + accent), fill: luma(247), it.body)
#set table(stroke: 0.5pt + luma(190), inset: (x: 7pt, y: 5pt), fill: (x, y) => if y == 0 {{ luma(238) }})
#show table.cell.where(y: 0): strong
#let callout(color, label, body) = block(width: 100%, breakable: false, inset: 10pt, radius: 3pt, fill: color.lighten(88%), stroke: (left: 3pt + color))[
  #text(weight: "bold", fill: color)[#label]
  #if body != none [#v(-0.2em) #body]
]
#let mark(body) = highlight(fill: rgb("#fff2a8"), extent: 1pt, body)
#let todo(done) = box(width: 0.8em, height: 0.8em, baseline: 0.08em, radius: 1.5pt, stroke: 0.8pt + if done {{ accent }} else {{ luma(120) }}, fill: if done {{ accent }})[#if done {{ place(top + left, curve(stroke: 1.2pt + white, curve.move((0.17em, 0.42em)), curve.line((0.33em, 0.58em)), curve.line((0.63em, 0.22em)))) }}]
#let before-table(body) = context block(sticky: true, above: par.spacing, below: par.spacing, body)
#let breakable(most, body) = {{
  show regex("\\S{{" + str(most + 1) + ",}}"): w => w.text.clusters().join("\u{{200b}}")
  body
}}
#let fit-image(path, alt) = layout(size => {{
  let natural = image(path, alt: alt)
  if measure(natural).width > size.width {{ image(path, width: 100%, alt: alt) }} else {{ natural }}
}})
"##,
        accent = literal(&theme.accent),
        title = literal(&doc.title),
        fonts = fonts.join(", "),
    )
}

/// The width between the page margins, upright and on its side, in twentieths of a point.
const PAGE: usize = 9_638;
const PAGE_WIDE: usize = 15_137;
/// What a quote, a callout or a list takes off a table inside it.
const NEST_INSET: usize = 480;
/// Body text at 11 pt, stepping down to 7.5 pt for a table with a lot of long words.
const TABLE_TYPE: crate::table_fit::Type<'static> = crate::table_fit::Type {
    char: 121.0,
    pad: 300,
    scales: &[1.0, 0.88, 0.78, 0.68],
};

struct Writer {
    assets: AssetLoader,
    /// How many quotes, callouts and lists the block being written sits in.
    nested: usize,
    /// Drawn charts, as SVG files under generated names (`chart0.svg`).
    charts: Vec<(String, Vec<u8>)>,
    /// The theme's accent, which the charts are drawn in too.
    accent: String,
    /// The brand the charts take their font from.
    brand: Option<std::sync::Arc<crate::BrandLook>>,
    /// Pages on their side: a chart as wide as the page would be as tall as one too.
    landscape: bool,
    /// What a character of body text takes.
    char_twips: f64,
}

impl Writer {
    fn blocks(&mut self, blocks: &[Block]) -> String {
        let mut out = String::new();
        for (at, block) in blocks.iter().enumerate() {
            let text = self.block(block);
            match (block, blocks.get(at + 1)) {
                // The line that introduces a table goes to the next page with it.
                (Block::Paragraph(_), Some(Block::Table(t))) if self.one_piece(t) => {
                    let _ = write!(out, "#before-table[{}]\n\n", text.trim_end());
                }
                _ => out.push_str(&text),
            }
        }
        out
    }

    /// Whether a table is kept on one page. A slide is one page as it is.
    fn one_piece(&self, t: &Table) -> bool {
        !self.landscape && t.columns() > 0 && self.fit(t).one_piece
    }

    fn fit(&self, t: &Table) -> crate::table_fit::Fit {
        let across = if self.landscape { PAGE_WIDE } else { PAGE };
        crate::table_fit::fit(
            t,
            across.saturating_sub(self.nested * NEST_INSET),
            &crate::table_fit::Type {
                char: self.char_twips,
                ..TABLE_TYPE
            },
        )
    }

    /// Blocks that sit inside a quote or a callout, which leave less width.
    fn inside(&mut self, blocks: &[Block]) -> String {
        self.nested += 1;
        let out = self.blocks(blocks);
        self.nested -= 1;
        out
    }

    fn block(&mut self, block: &Block) -> String {
        match block {
            Block::Heading { level, content } => format!(
                "#heading(level: {})[{}]\n\n",
                (*level).clamp(1, 6),
                self.inlines(content)
            ),
            Block::Paragraph(content) => format!("{}\n\n", self.inlines(content)),
            Block::Quote(body) => format!("#quote(block: true)[{}]\n\n", self.inside(body)),
            Block::Callout { kind, title, body } => {
                let label = match title {
                    Some(t) => t.clone(),
                    None => capitalise(kind),
                };
                let body = if body.is_empty() {
                    "none".to_owned()
                } else {
                    format!("[{}]", self.inside(body))
                };
                format!(
                    "#callout(rgb({}), {}, {})\n\n",
                    literal(callout_color(kind)),
                    literal(&label),
                    body
                )
            }
            Block::List {
                ordered,
                start,
                items,
            } => self.list(*ordered, *start, items),
            Block::Code { lang, text } => {
                let lang = lang
                    .as_deref()
                    .filter(|l| {
                        l.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "+-#_.".contains(c))
                    })
                    .map(|l| format!(", lang: {}", literal(l)))
                    .unwrap_or_default();
                format!(
                    "#raw({}, block: true{lang})\n\n",
                    literal(&wrap_code(text, CODE_WRAP_COLUMNS))
                )
            }
            Block::Table(t) => self.table(t),
            Block::Svg(_) => String::new(),
            Block::Chart(c) => match c.svg_for(&self.accent, self.brand.as_deref()) {
                Some(svg) => {
                    let name = format!("chart{}.svg", self.charts.len());
                    let alt = c.title.as_deref().unwrap_or("Chart");
                    let width = if self.landscape { 62 } else { 100 };
                    let out = format!(
                        "#block(width: 100%, breakable: false, above: 0.8em, below: 1.2em)[#align(center, image({}, width: {width}%, alt: {}))]\n\n",
                        literal(&name),
                        literal(alt)
                    );
                    self.charts.push((name, svg.into_bytes()));
                    out
                }
                None => self.blocks(&c.as_blocks()),
            },
            Block::Rule => "#line(length: 100%, stroke: 0.5pt + luma(190))\n\n".to_owned(),
        }
    }

    fn list(&mut self, ordered: bool, start: u64, items: &[ListItem]) -> String {
        let tight = items.iter().all(|i| {
            i.blocks
                .iter()
                .filter(|b| !matches!(b, Block::List { .. }))
                .count()
                <= 1
        });
        // A list of tasks has boxes in the place of bullets, and its text lines up beside them.
        let tasks = !ordered && !items.is_empty() && items.iter().all(|i| i.checked.is_some());
        self.nested += 1;
        let rendered: Vec<String> = items
            .iter()
            .map(|item| {
                let mut body = String::new();
                if let Some(done) = item.checked.filter(|_| !tasks) {
                    let _ = write!(body, "#todo({done}) ");
                }
                // Lists put a paragraph break between sibling blocks, which would
                // push the first line of a nested list far from its parent.
                let mut first = true;
                for block in &item.blocks {
                    if !first && !matches!(block, Block::List { .. }) {
                        body.push_str("\n\n");
                    }
                    body.push_str(self.block(block).trim_end());
                    body.push('\n');
                    first = false;
                }
                match item.checked.filter(|_| tasks) {
                    Some(done) => {
                        format!("grid(columns: (1.35em, 1fr), todo({done}), [{body}])")
                    }
                    None => format!("[{body}]"),
                }
            })
            .collect();
        self.nested -= 1;
        let tight = format!("tight: {tight}");
        if ordered {
            format!(
                "#enum(start: {start}, {tight}, {})\n\n",
                rendered.join(", ")
            )
        } else {
            let marker = if tasks {
                "marker: none, body-indent: 0em, "
            } else {
                ""
            };
            format!("#list({marker}{tight}, {})\n\n", rendered.join(", "))
        }
    }

    fn table(&mut self, t: &Table) -> String {
        let n = t.columns();
        if n == 0 {
            return String::new();
        }
        let aligns: Vec<&str> = (0..n)
            .map(|i| match t.aligns.get(i) {
                Some(Align::Right) => "right",
                Some(Align::Center) => "center",
                _ => "left",
            })
            .collect();
        // A picture has no words to measure, so a table that holds one is left to Typst.
        let pictures = std::iter::once(&t.header)
            .chain(&t.rows)
            .flatten()
            .any(|c| c.iter().any(|i| matches!(i, Inline::Image { .. })));
        let fit = self.fit(t);
        // Typst shares the width evenly between columns it cannot fit, and a word longer than its
        // share runs into the next column. So a table that needs the whole page gets its widths here.
        let sized = !pictures && !fit.roomy;
        // A small one still goes from margin to margin on an upright page, as it does in Word: a
        // table for signatures has to have room to sign in.
        let across_page = sized || (!pictures && !self.landscape);
        let mut cells = |row: &[Vec<Inline>]| -> String {
            (0..n)
                .map(|i| match row.get(i) {
                    Some(c) => match fit.break_after[i].filter(|_| sized) {
                        Some(most) => format!("[#breakable({most})[{}]]", self.inlines(c)),
                        None => format!("[{}]", self.inlines(c)),
                    },
                    None => "[]".to_owned(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let header = cells(&t.header);
        let rows: Vec<String> = t.rows.iter().map(|r| cells(r)).collect();
        let columns = if across_page {
            let widths: Vec<String> = fit.widths.iter().map(|w| format!("{w}fr")).collect();
            format!("({},)", widths.join(", "))
        } else {
            n.to_string()
        };
        let mut out = format!(
            "#table(columns: {columns}, align: ({},), table.header({header})",
            aligns.join(", ")
        );
        for r in rows {
            out.push_str(", ");
            out.push_str(&r);
        }
        out.push(')');
        if sized && fit.scale > 0 {
            let size = TABLE_TYPE.scales[fit.scale];
            out = format!("#[#set text(size: {size}em)\n{out}]");
        }
        if fit.one_piece && !self.landscape {
            out = format!("#block(breakable: false)[{out}]");
        }
        out.push_str("\n\n");
        out
    }

    fn inlines(&mut self, inlines: &[Inline]) -> String {
        let mut out = String::new();
        for inline in inlines {
            match inline {
                Inline::Text(t) => out.push_str(&escape(t)),
                Inline::Emph(c) => {
                    let _ = write!(out, "#emph[{}]", self.inlines(c));
                }
                Inline::Strong(c) => {
                    let _ = write!(out, "#strong[{}]", self.inlines(c));
                }
                Inline::Strike(c) => {
                    let _ = write!(out, "#strike[{}]", self.inlines(c));
                }
                Inline::Mark(c) => {
                    let _ = write!(out, "#mark[{}]", self.inlines(c));
                }
                Inline::Code(c) => {
                    let _ = write!(out, "#raw({})", literal(c));
                }
                Inline::Link { url, content } => {
                    if safe_url(url) {
                        let _ = write!(out, "#link({})[{}]", literal(url), self.inlines(content));
                    } else {
                        out.push_str(&self.inlines(content));
                    }
                }
                Inline::Image { alt, src } => match self.assets.load(src).map(|a| a.name.clone()) {
                    Some(name) => {
                        let _ = write!(out, "#fit-image({}, {})", literal(&name), literal(alt));
                    }
                    None => {
                        let _ =
                            write!(out, "#emph[{}]", escape(&crate::util::picture_missing(alt)));
                    }
                },
                Inline::SoftBreak => out.push(' '),
                Inline::HardBreak => out.push_str("#linebreak()"),
            }
        }
        out
    }
}

/// Escape free text for Typst markup mode.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut prev: Option<char> = None;
    for c in text.chars() {
        let special = "\\#$*_`<>@[]~=-+/".contains(c)
            // "1." at the start of a line would otherwise become a list.
            || (c == '.' && prev.is_some_and(|p| p.is_ascii_digit()));
        if special {
            out.push('\\');
        }
        out.push(c);
        prev = Some(c);
    }
    out
}

/// A Typst string literal, quotes included.
pub fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Hard-wrap lines longer than `width` characters. Breaks on a space when one
/// is near, otherwise mid-token.
fn wrap_code(text: &str, width: usize) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, line) in text.lines().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let chars: Vec<char> = line.chars().collect();
        if chars.len() <= width {
            out.push_str(line);
            continue;
        }
        let indent: String = chars.iter().take_while(|c| **c == ' ').collect();
        let hang = format!("{indent}  ");
        // Continuation lines carry the hanging indent, so they hold fewer
        // characters; the floor keeps a deeply indented line from degenerating
        // into one character per row.
        let continuation = width.saturating_sub(hang.chars().count()).max(20);
        let mut start = 0;
        let mut budget = width;
        while chars.len() - start > budget {
            let window = &chars[start..start + budget];
            let cut = window
                .iter()
                .rposition(|c| *c == ' ')
                .filter(|p| *p > budget / 2)
                .map(|p| p + 1)
                .unwrap_or(budget);
            out.extend(&chars[start..start + cut]);
            out.push('\n');
            out.push_str(&hang);
            start += cut;
            budget = continuation;
        }
        out.extend(&chars[start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_neutralises_markup_characters() {
        assert_eq!(escape("a # b $ c"), "a \\# b \\$ c");
        assert_eq!(escape("*_`"), "\\*\\_\\`");
        assert_eq!(escape("2024. Next"), "2024\\. Next");
        assert_eq!(escape("plain words"), "plain words");
    }

    #[test]
    fn literal_escapes_quotes_backslashes_and_control_characters() {
        assert_eq!(literal("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(literal("l1\nl2"), "\"l1\\nl2\"");
        assert_eq!(literal("\u{7}"), "\"\\u{7}\"");
    }

    #[test]
    fn long_code_lines_are_wrapped_with_a_hanging_indent() {
        let line = format!("    {}", "word ".repeat(40));
        let wrapped = wrap_code(&line, 60);
        assert!(wrapped.lines().count() > 1);
        assert!(wrapped.lines().all(|l| l.chars().count() <= 60));
        assert!(wrapped.lines().nth(1).unwrap().starts_with("      "));
    }

    #[test]
    fn short_code_is_untouched() {
        assert_eq!(wrap_code("a\n  b", 60), "a\n  b");
    }

    #[test]
    fn a_landscape_theme_turns_the_pages_on_their_side() {
        let doc = Document::from_markdown("t", "hello\n");
        let up = build(&doc, &Theme::default(), PageMode::Paged, None);
        let theme = Theme {
            landscape: true,
            ..Theme::default()
        };
        let side = build(&doc, &theme, PageMode::Paged, None);
        assert!(up.source.contains("flipped: false"), "{}", up.source);
        assert!(side.source.contains("flipped: true"), "{}", side.source);
    }

    #[test]
    fn a_cover_is_a_page_without_a_footer_and_only_in_paged_mode() {
        let doc = Document::from_markdown("Supplier brief", "hello\n");
        let theme = Theme {
            cover: Some("Prepared for X | December 2026".into()),
            ..Theme::default()
        };
        let paged = build(&doc, &theme, PageMode::Paged, None).source;
        assert!(
            paged.contains("#page(header: none, footer: none)["),
            "{paged}"
        );
        assert!(
            paged.contains("\"Prepared for X\"") && paged.contains("\"December 2026\""),
            "{paged}"
        );
        assert_eq!(
            paged.matches("\"Supplier brief\"").count(),
            2,
            "set document title and the cover, no second title"
        );
        let single = build(&doc, &theme, PageMode::Single, None).source;
        assert!(!single.contains("footer: none)["), "{single}");
        let plain = build(&doc, &Theme::default(), PageMode::Paged, None).source;
        assert!(!plain.contains("footer: none)["));
    }

    #[test]
    fn a_header_and_contents_reach_the_pages_and_a_task_list_has_boxes() {
        let doc = Document::from_markdown(
            "Plan",
            "## Steps\n\n- [x] Paid\n\n- [ ] ==Roof== next\n\nMixed\n\n- [x] done\n- plain\n\nif a == b == c\n",
        );
        let theme = Theme {
            toc: true,
            header: "Draft \"one\"".into(),
            ..Theme::default()
        };
        let paged = build(&doc, &theme, PageMode::Paged, None).source;
        assert!(paged.contains("#outline("), "{paged}");
        assert!(paged.contains(r#"header: text(size: 8pt, fill: luma(120), "Draft \"one\""), "#));
        assert!(paged.contains("1fr), todo(true)") && paged.contains("1fr), todo(false)"));
        assert!(paged.contains("[#todo(true) done"), "{paged}");
        assert!(paged.contains("#mark[Roof]"), "{paged}");
        assert!(
            !paged.contains("[x]") && !paged.contains("#mark[ b"),
            "{paged}"
        );
        let single = build(&doc, &theme, PageMode::Single, None).source;
        assert!(!single.contains("#outline(") && !single.contains("header: text"));
        let opts = crate::render::RenderOptions {
            theme,
            ..Default::default()
        };
        let pdf = crate::render::pdf(&doc, &opts).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
    }

    #[test]
    fn a_chart_leaves_room_for_its_table_on_a_page_on_its_side() {
        let chart = "```chart\n{\"type\":\"bar\",\"labels\":[\"a\"],\"series\":[{\"name\":\"n\",\"values\":[1]}]}\n```\n";
        let doc = Document::from_markdown("T", chart);
        let side = Theme {
            landscape: true,
            ..Theme::default()
        };
        let width = |t: &Theme, m| build(&doc, t, m, None).source.contains("width: 62%");
        assert!(width(&side, PageMode::Paged));
        assert!(!width(&side, PageMode::Single));
        assert!(!width(&Theme::default(), PageMode::Paged));
    }

    #[test]
    fn images_outside_the_asset_root_are_never_read() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.png");
        std::fs::write(&secret, b"not really a png").unwrap();
        let doc = Document::from_markdown("t", &format!("![x]({})\n", secret.display()));
        let m = build(&doc, &Theme::default(), PageMode::Paged, Some(root.path()));
        assert!(m.assets.is_empty());
        assert!(m.source.contains("unavailable"));
    }

    #[test]
    fn images_without_an_asset_root_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let img = dir.path().join("a.png");
        std::fs::write(&img, b"x").unwrap();
        let doc = Document::from_markdown("t", &format!("![x]({})\n", img.display()));
        let m = build(&doc, &Theme::default(), PageMode::Paged, None);
        assert!(m.assets.is_empty());
    }

    #[test]
    fn images_inside_the_root_are_embedded_once() {
        let root = tempfile::tempdir().unwrap();
        let img = root.path().join("a.png");
        std::fs::write(&img, b"x").unwrap();
        let md = format!("![x]({0})\n\n![y]({0})\n", img.display());
        let doc = Document::from_markdown("t", &md);
        let m = build(&doc, &Theme::default(), PageMode::Paged, Some(root.path()));
        assert_eq!(m.assets.len(), 1);
        assert_eq!(m.source.matches("asset0.png").count(), 2);
    }

    #[test]
    fn remote_and_data_images_are_not_fetched() {
        let root = tempfile::tempdir().unwrap();
        let doc = Document::from_markdown(
            "t",
            "![a](https://example.com/a.png) ![b](data:image/png;base64,AAAA)\n",
        );
        let m = build(&doc, &Theme::default(), PageMode::Paged, Some(root.path()));
        assert!(m.assets.is_empty());
    }

    #[test]
    fn a_short_table_moves_to_the_next_page_whole_with_the_line_before_it() {
        let source = |md: &str| {
            let doc = Document::from_markdown("t", md);
            build(&doc, &Theme::default(), PageMode::Paged, None).source
        };
        let sign = "Signed by both sides.\n\n| Client | Us |\n|---|---|\n| Name: | Name: |\n";
        let short = source(sign);
        assert!(
            short.contains("#before-table[Signed by both sides.]"),
            "{short}"
        );
        assert!(
            short.contains("#block(breakable: false)[#table("),
            "{short}"
        );
        let long = source(&format!("{sign}{}", "| a | b |\n".repeat(40)));
        assert!(!long.contains("#before-table["), "{long}");
        assert!(!long.contains("#block(breakable: false)[#table("), "{long}");
    }

    #[test]
    fn a_table_spans_the_page_and_only_a_crowded_one_gets_smaller_type() {
        let source = |md: &str| {
            let doc = Document::from_markdown("t", md);
            build(&doc, &Theme::default(), PageMode::Paged, None).source
        };
        let small = source("| A | B |\n|---|---|\n| one<br>two | x |\n");
        assert!(small.contains("#table(columns: ("), "{small}");
        assert!(
            !small.contains("#set text(size: 0.") && !small.contains("#breakable("),
            "a small table keeps its type: {small}"
        );
        assert!(small.contains("one#linebreak()two"), "{small}");
        let row = |v: &str| format!("| {} |\n", [v; 9].join(" | "));
        let wide = source(&format!(
            "{}{}{}",
            row("Amount"),
            row("---"),
            row("+256701000111")
        ));
        assert!(wide.contains("fr, "), "{wide}");
        assert!(
            wide.contains("#[#set text(size: 0."),
            "smaller type: {wide}"
        );
        let long = source(&format!(
            "{}{}{}",
            row("Ref"),
            row("---"),
            row(&"7".repeat(40))
        ));
        assert!(
            long.contains("[#breakable("),
            "a word longer than its column may break: {long}"
        );
    }
}
