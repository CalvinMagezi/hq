//! A deck laid out as slides: one landscape 16:9 page per card, in the house look, written as
//! Typst and compiled by `hq-export`. This is what a deck's PDF is, and what `office_preview`
//! shows, so a person on a phone (or a helper that can read a picture) sees a slide as a slide
//! without PowerPoint.
//!
//! It is the same deck the `.pptx` writer reads, laid out by a different engine, so it is a close
//! look and not the pixels PowerPoint draws. What it measures is real: a card whose content does
//! not fit one page is shrunk step by step, and one that still does not fit is named.

use std::fmt::Write as _;

use hq_suite_slides::brand::{Rect, is_dark};
use hq_suite_slides::{Card, CardFrame, Deck, Item, Layout, Opening, Picture, Run};

const RULE: &str = "D5DAE0";
const MUTED: &str = "7F7F7F";
const INK: &str = "1A1A1A";
/// Type sizes tried for a card, as a share of the normal size. The first that fits one page wins.
/// Says how many pages a Typst source and its files lay out to.
pub type PageCounter<'a> = dyn Fn(&str, &[(String, Vec<u8>)]) -> Option<usize> + 'a;
/// Slide pictures, how many slides there are, and the layout's warnings.
pub type SlidePngs = (Vec<Vec<u8>>, usize, Vec<String>);

const SCALES: [f64; 4] = [1.0, 0.82, 0.68, 0.56];

/// The deck as Typst source and the files it names, with the cards that needed smaller type and
/// the ones that did not fit even then (slide numbers, the title slide being 1).
#[derive(Debug, Default)]
pub struct SlidePages {
    pub source: String,
    pub assets: Vec<(String, Vec<u8>)>,
    pub shrunk: Vec<usize>,
    pub overflowing: Vec<usize>,
}

impl SlidePages {
    /// [`SlidePages::warnings`], and what is missing from the deck's brand kit.
    fn warnings_with(&self, deck: &Deck) -> Vec<String> {
        let mut out = self.warnings();
        out.extend(deck.brand.iter().flat_map(|b| b.gaps(true)));
        out
    }

    /// Sentences for `office_export` and `office_preview`.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.overflowing.is_empty() {
            out.push(format!(
                "{} does not fit a slide even in small type: cut the text or split the slide.",
                list(&self.overflowing)
            ));
        }
        if !self.shrunk.is_empty() {
            out.push(format!(
                "{} needed smaller type to fit; less text reads better.",
                list(&self.shrunk)
            ));
        }
        out
    }
}

fn list(slides: &[usize]) -> String {
    let n: Vec<String> = slides.iter().map(|s| s.to_string()).collect();
    if n.len() == 1 {
        format!("Slide {}", n[0])
    } else {
        format!("Slides {}", n.join(", "))
    }
}

/// A Typst string, as content: `#"..."`.
fn text(s: &str) -> String {
    let mut out = String::from("#\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\"#linebreak()#\""),
            '\r' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn runs(rs: &[Run]) -> String {
    let mut out = String::new();
    for r in rs {
        let mut t = text(&r.text);
        if r.code {
            t = format!(
                "#raw(\"{}\")",
                r.text.replace('\\', "\\\\").replace('"', "\\\"")
            );
        }
        if r.bold {
            t = format!("#strong[{t}]");
        }
        if r.italic {
            t = format!("#emph[{t}]");
        }
        out.push_str(&t);
    }
    out
}

fn words(rs: &[Run]) -> usize {
    rs.iter().map(|r| r.text.split_whitespace().count()).sum()
}

/// Rough weight of a card's content, to pick a type size before measuring.
fn weight(items: &[Item]) -> usize {
    items
        .iter()
        .map(|it| match it {
            Item::Bullet { runs, .. } | Item::Number { runs, .. } => words(runs) + 4,
            Item::Paragraph(runs) => words(runs) + 2,
            Item::Code(c) => c.split_whitespace().count() + c.lines().count() * 3,
            Item::Table(rows) => rows.len() * 6,
            Item::Picture { .. } | Item::Chart(_) => 40,
        })
        .sum()
}

struct Build<'a> {
    accent: String,
    brand: Option<std::sync::Arc<hq_export::BrandLook>>,
    band: String,
    assets: Vec<(String, Vec<u8>)>,
    load: &'a dyn Fn(&str) -> Option<Picture>,
    files: usize,
}

impl Build<'_> {
    fn asset(&mut self, ext: &str, bytes: Vec<u8>) -> String {
        let name = format!("a{}.{ext}", self.files);
        self.files += 1;
        self.assets.push((name.clone(), bytes));
        name
    }

    fn items(&mut self, items: &[Item], size: f64) -> String {
        let (accent, band) = (self.accent.clone(), self.band.clone());
        let mut out = String::new();
        let mut number = 0usize;
        // The order the PowerPoint file puts them in: the words, then tables, then pictures and
        // charts, so the preview shows the slide the file will have.
        let mut ordered: Vec<&Item> = items.iter().collect();
        ordered.sort_by_key(|it| match it {
            Item::Table(_) => 1,
            Item::Picture { .. } | Item::Chart(_) => 2,
            _ => 0,
        });
        for it in ordered {
            if !matches!(it, Item::Number { .. }) {
                number = 0;
            }
            match it {
                Item::Bullet { level, runs: rs } => {
                    let indent = f64::from(*level) * 26.0 * size / 24.0;
                    let _ = writeln!(
                        out,
                        "#block(below: {b}pt, inset: (left: {indent}pt))[#grid(align: top, columns: ({g}pt, 1fr), text(fill: rgb(\"#{accent}\"))[•], [{}])]",
                        runs(rs),
                        b = size * 0.7,
                        g = size * 0.8,
                    );
                }
                Item::Number { level, runs: rs } => {
                    number += 1;
                    let indent = f64::from(*level) * 26.0 * size / 24.0;
                    let _ = writeln!(
                        out,
                        "#block(below: {b}pt, inset: (left: {indent}pt))[#grid(align: top, columns: ({g}pt, 1fr), text(fill: rgb(\"#{accent}\"), weight: \"bold\")[{number}.], [{}])]",
                        runs(rs),
                        b = size * 0.7,
                        g = size * 1.3,
                    );
                }
                Item::Paragraph(rs) => {
                    let _ = writeln!(out, "#block(below: {}pt)[{}]", size * 0.55, runs(rs));
                }
                Item::Code(c) => {
                    let _ = writeln!(
                        out,
                        "#block(fill: rgb(\"#{band}\"), inset: 10pt, radius: 3pt, width: 100%, below: {}pt)[#text(size: {}pt)[#raw(block: true, \"{}\")]]",
                        size * 0.5,
                        size * 0.7,
                        c.replace('\\', "\\\\").replace('"', "\\\"")
                    );
                }
                Item::Table(rows) => out.push_str(&table(rows, size, &accent, &band)),
                Item::Picture { src, alt } => match (self.load)(src) {
                    Some(p) => {
                        let name = self.asset("png", p.png);
                        let _ = writeln!(
                            out,
                            "#align(center)[#image(\"{name}\", height: {}pt, fit: \"contain\")]",
                            size * 11.0
                        );
                    }
                    None => {
                        let _ = writeln!(
                            out,
                            "#block(below: {}pt)[#text(fill: rgb(\"#{MUTED}\"))[{}]]",
                            size * 0.5,
                            text(&format!("[picture: {alt}]"))
                        );
                    }
                },
                Item::Chart(chart) => {
                    if let Some(svg) = chart.svg_for(&self.accent, self.brand.as_deref()) {
                        let name = self.asset("svg", svg.into_bytes());
                        let _ = writeln!(
                            out,
                            "#align(center)[#image(\"{name}\", height: {}pt, fit: \"contain\")]",
                            size * 11.0
                        );
                    }
                }
            }
        }
        out
    }

    fn slide(&mut self, deck: &Deck, card: &Card, scale: f64) -> String {
        let accent = self.accent.clone();
        let all: Vec<Item> = card.columns.iter().flatten().cloned().collect();
        let w = weight(&all);
        let base = match w {
            0..=45 => 34.0,
            46..=80 => 26.0,
            81..=120 => 21.0,
            _ => 17.0,
        };
        let size = (base * scale * 10.0).round() / 10.0;
        let bg = card
            .look
            .background
            .clone()
            .or_else(|| deck.look.background.clone());
        let ink = card.look.color.clone().or_else(|| deck.look.color.clone());
        let dark = is_dark(bg.as_deref());
        let mut body = String::new();
        if matches!(card.layout, Layout::TwoColumn) && card.columns.len() == 2 {
            let (a, b) = (
                self.items(&card.columns[0], size),
                self.items(&card.columns[1], size),
            );
            let _ = writeln!(
                body,
                "#grid(columns: (1fr, 1fr), column-gutter: 36pt, [{a}], [{b}])"
            );
        } else {
            for col in &card.columns {
                body.push_str(&self.items(col, size));
            }
        }
        // A few short lines read better in the middle of the slide than hung from the title.
        let sparse = w <= 45
            && !all
                .iter()
                .any(|it| matches!(it, Item::Table(_) | Item::Chart(_) | Item::Picture { .. }));
        if sparse {
            body = format!("#align(horizon)[{body}]\n");
        }
        let fill = bg.map_or(String::new(), |c| format!("fill: rgb(\"#{c}\"), "));
        let color = ink.clone().unwrap_or_else(|| INK.into());
        let title = text(&card.title);
        let (top, behind, title) = match &deck.brand {
            None => (
                96.0,
                format!(
                    "place(top + left, rect(width: 100%, height: 10pt, fill: rgb(\"#{accent}\")))"
                ),
                format!(
                    "#card-title(rgb(\"#{}\"))[{title}]",
                    ink.as_deref().unwrap_or(&accent)
                ),
            ),
            Some(brand) => {
                let logo = if dark { &brand.logo_dark } else { &brand.logo };
                let frame = CardFrame::of(brand, logo.as_ref());
                let mut behind = String::from("{\n");
                if let (Some(at), Some(logo)) = (frame.logo, logo) {
                    behind.push_str(&self.logo(logo, at));
                }
                if let (Some(at), Some(rule)) = (frame.rule, &brand.title_rule) {
                    behind.push_str(&bar(at, rule));
                }
                behind.push('}');
                let (x, y, w, h) = points(frame.title);
                // Over the body, whose top left corner is at 64, 130.
                let title = format!(
                    "#brand-title(rgb(\"#{}\"), {:.1}pt, {:.1}pt, {:.1}pt, {:.1}pt, {}, {})[{title}]",
                    ink.as_deref().unwrap_or(brand.title_color()),
                    x + INSET - 64.0,
                    y - BRAND_TOP,
                    w - 2.0 * INSET,
                    h,
                    if brand.centered { "center" } else { "left" },
                    if frame.title_at_foot {
                        "bottom"
                    } else {
                        "horizon"
                    },
                );
                (BRAND_TOP, behind, title)
            }
        };
        format!(
            "#page({fill}margin: (left: 64pt, right: 64pt, top: {top}pt, bottom: 52pt), background: {behind}, footer: context {{ set text(size: 11pt, fill: rgb(\"#{MUTED}\")); align(right, counter(page).display()) }})[\n#set text(size: {size}pt, fill: rgb(\"#{color}\"))\n{title}\n{body}]\n",
        )
    }

    /// A logo put at its place on the page.
    fn logo(&mut self, logo: &hq_export::Logo, at: Rect) -> String {
        let kept = self.assets.iter().find(|(_, bytes)| *bytes == logo.png);
        let name = match kept.map(|(name, _)| name.clone()) {
            Some(name) => name,
            None => self.asset("png", logo.png.clone()),
        };
        let (x, y, w, _) = points(at);
        format!(
            "place(top + left, dx: {x:.1}pt, dy: {y:.1}pt, image(\"{name}\", width: {w:.1}pt))\n"
        )
    }

    /// The opening slide of a brand's deck, placed as the PowerPoint file places it.
    fn brand_opening(&mut self, deck: &Deck, brand: &hq_export::BrandLook) -> String {
        let accent = self.accent.clone();
        let opening = Opening::of(brand, &accent);
        let mut behind = String::from("{\n");
        if let Some((logo, at)) = opening.logo {
            behind.push_str(&self.logo(logo, at));
        }
        if let Some((at, color)) = opening.rule {
            behind.push_str(&bar(at, color));
        }
        if let Some(at) = opening.foot {
            behind.push_str(&bar(at, &accent));
        }
        behind.push('}');
        let side = if brand.centered { "center" } else { "left" };
        let fill = opening
            .background
            .map_or(String::new(), |c| format!("fill: rgb(\"#{c}\"), "));
        let ink = if opening.background.is_some() {
            "FFFFFF"
        } else {
            INK
        };
        let mut sub = String::new();
        for line in &deck.subtitle {
            let _ = writeln!(sub, "#block(below: 8pt)[{}]", runs(line));
        }
        format!(
            "#page({fill}margin: (left: 55pt, right: 55pt, top: 0pt, bottom: 0pt), background: {behind})[\n#set text(fill: rgb(\"#{ink}\"))\n#place(top + left, dy: 130pt, block(width: 100%, height: 143pt)[#align({side} + bottom)[#opening-title(rgb(\"#{}\"))[{}]]])\n#place(top + left, dy: 306pt, block(width: 100%)[#set align({side})\n#text(size: 24pt)[{sub}]])]\n",
            opening.title_color,
            text(&deck.title)
        )
    }

    fn title_slide(&mut self, deck: &Deck) -> String {
        if let Some(brand) = deck
            .brand
            .clone()
            .filter(|_| deck.look.background.is_none() && deck.look.color.is_none())
        {
            return self.brand_opening(deck, &brand);
        }
        let accent = self.accent.clone();
        let bg = deck
            .look
            .background
            .clone()
            .unwrap_or_else(|| accent.clone());
        let ink = deck.look.color.clone().unwrap_or_else(|| "FFFFFF".into());
        let mut sub = String::new();
        for line in &deck.subtitle {
            let _ = writeln!(sub, "#block(below: 8pt)[{}]", runs(line));
        }
        format!(
            "#page(fill: rgb(\"#{bg}\"), margin: (left: 80pt, right: 80pt, top: 0pt, bottom: 0pt))[\n#set text(fill: rgb(\"#{ink}\"))\n#align(horizon)[#block(width: 100%)[#text(size: 54pt, weight: \"bold\")[{}]\n#v(14pt)\n#text(size: 24pt)[{sub}]]]]\n",
            text(&deck.title)
        )
    }
}

/// A brand's card: where the body starts, and the side inset of a title's box.
const BRAND_TOP: f64 = 130.0;
const INSET: f64 = 7.2;

/// EMU as points.
fn points((x, y, w, h): Rect) -> (f64, f64, f64, f64) {
    let pt = |v: i64| v as f64 / 12_700.0;
    (pt(x), pt(y), pt(w), pt(h))
}

fn bar(at: Rect, color: &str) -> String {
    let (x, y, w, h) = points(at);
    format!(
        "place(top + left, dx: {x:.1}pt, dy: {y:.1}pt, rect(width: {w:.1}pt, height: {h:.1}pt, fill: rgb(\"#{color}\")))\n"
    )
}

/// What a digit takes of the type size in the widest of the fonts a slide may get.
const EM: f64 = 0.64;

fn table(rows: &[Vec<String>], size: f64, accent: &str, band: &str) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let longest: Vec<usize> = (0..cols)
        .map(|c| {
            rows.iter()
                .filter_map(|r| r.get(c))
                .map(|s| s.chars().count())
                .max()
                .unwrap_or(1)
                .clamp(4, 40)
        })
        .collect();
    // The widest type that still puts every column's longest cell on one line in 832 pt.
    let chars: usize = longest.iter().sum();
    let fit = (832.0 - 20.0 * cols as f64) / (EM * chars as f64);
    let font = (size * 0.78).min(fit).max(10.0);
    // Each column's share holds its text and the 20 pt of padding beside it, so a phone number in a
    // narrow column does not run into the border.
    let widths: Vec<String> = longest
        .iter()
        .map(|n| format!("{:.0}fr", *n as f64 * EM * font + 20.0))
        .collect();
    let mut out = format!(
        "#block(below: {}pt)[#set text(size: {}pt)\n#table(columns: ({}), inset: (x: 10pt, y: 9pt), stroke: 0.5pt + rgb(\"#{RULE}\"), fill: (_, y) => if y == 0 {{ rgb(\"#{accent}\") }} else if calc.even(y) {{ rgb(\"#{band}\") }} else {{ none }},\n",
        size * 0.5,
        font,
        widths.join(", ")
    );
    let numeric = |cell: &str| {
        cell.chars().any(|ch| ch.is_ascii_digit())
            && cell
                .chars()
                .all(|ch| ch.is_ascii_digit() || " ,.%-+UGXSDEURKshA\u{a0}".contains(ch))
    };
    // A header sits over its column: to the right when every cell under it is a figure.
    let figures: Vec<bool> = (0..cols)
        .map(|c| {
            let mut cells = rows
                .iter()
                .skip(1)
                .filter_map(|r| r.get(c))
                .filter(|s| !s.trim().is_empty())
                .peekable();
            cells.peek().is_some() && cells.all(|s| numeric(s))
        })
        .collect();
    for (r, row) in rows.iter().enumerate() {
        for (c, figures) in figures.iter().enumerate() {
            let cell = row.get(c).map_or("", String::as_str);
            let right = if r == 0 { *figures } else { numeric(cell) };
            let align = if right { "right" } else { "left" };
            let body = if r == 0 {
                format!("text(fill: white, weight: \"bold\")[{}]", text(cell))
            } else {
                format!("[{}]", text(cell))
            };
            let _ = write!(out, "table.cell(align: {align})[#{body}],");
        }
        out.push('\n');
    }
    out.push_str(")]\n");
    out
}

/// The title sits in the 64 pt above a card's content: one line at 34 pt, or two or three smaller.
const PRELUDE: &str = "#let card-title(color, body) = context {\n  let at(size) = block(width: 832pt, text(size: size, weight: \"bold\", fill: color, body))\n  let size = (34pt, 28pt, 24pt, 22pt, 20pt, 17pt).find(s => measure(at(s)).height <= 48pt)\n  place(top + left, dy: -64pt, at(if size == none { 14pt } else { size }))\n}\n#set text(font: (\"Noto Sans\", \"DejaVu Sans\", \"Roboto\", \"Libertinus Serif\"), size: 24pt)\n#let brand-title(color, dx, dy, w, h, side, foot, body) = context {\n  let at(size) = block(width: w, {\n    set par(leading: 0.25em)\n    text(size: size, weight: \"bold\", fill: color, bottom-edge: \"descender\", body)\n  })\n  let one = (32pt, 28pt).find(s => measure(at(s)).height <= s * 1.8)\n  let size = if one != none { one } else { (32pt, 28pt, 24pt, 21pt, 18pt).find(s => measure(at(s)).height <= h) }\n  place(top + left, dx: dx, dy: dy, block(width: w, height: h, align(side + foot, at(if size == none { 15pt } else { size }))))\n}\n#let opening-title(color, body) = context {\n  let at(size) = block(width: 850pt, {\n    set par(leading: 0.25em)\n    text(size: size, weight: \"bold\", fill: color, bottom-edge: \"descender\", body)\n  })\n  let size = (48pt, 42pt, 36pt, 30pt).find(s => measure(at(s)).height <= 143pt)\n  at(if size == none { 24pt } else { size })\n}\n#set page(width: 960pt, height: 540pt)\n#set par(leading: 0.6em)\n";

/// Lays the deck out. `fits` says how many pages a Typst source makes (the caller supplies
/// `hq_export::render::source_page_count`), which is how a card that overflows is found.
pub fn layout(
    deck: &Deck,
    load: &dyn Fn(&str) -> Option<Picture>,
    pages_of: &PageCounter<'_>,
) -> SlidePages {
    let mut b = Build {
        band: deck.band_color(),
        accent: deck.accent_color(),
        brand: deck.brand.clone(),
        assets: Vec::new(),
        load,
        files: 0,
    };
    let mut prelude = PRELUDE.to_string();
    if let Some(font) = deck.brand.as_ref().and_then(|b| b.font.as_deref()) {
        // The name holds letters, digits, spaces and hyphens only.
        prelude = prelude.replacen("font: (", &format!("font: (\"{font}\", "), 1);
    }
    let mut parts: Vec<String> = Vec::with_capacity(deck.cards.len());
    let (mut shrunk, mut overflowing) = (Vec::new(), Vec::new());
    // First pass at full size, measured as a whole: a deck that fits needs no more compiles.
    for card in &deck.cards {
        parts.push(b.slide(deck, card, SCALES[0]));
    }
    let title = b.title_slide(deck);
    let assemble = |title: &str, parts: &[String]| format!("{prelude}{title}{}", parts.concat());
    let whole = assemble(&title, &parts);
    if pages_of(&whole, &b.assets).is_some_and(|n| n > deck.cards.len() + 1) {
        for (i, card) in deck.cards.iter().enumerate() {
            let alone =
                |part: &str, b: &Build<'_>| pages_of(&format!("{prelude}{part}"), &b.assets);
            if alone(&parts[i], &b) == Some(1) || alone(&parts[i], &b).is_none() {
                continue;
            }
            let mut fitted = false;
            for scale in &SCALES[1..] {
                let part = b.slide(deck, card, *scale);
                if alone(&part, &b) == Some(1) {
                    parts[i] = part;
                    shrunk.push(i + 2);
                    fitted = true;
                    break;
                }
            }
            if !fitted {
                let part = b.slide(deck, card, SCALES[SCALES.len() - 1]);
                parts[i] = part;
                overflowing.push(i + 2);
            }
        }
    }
    SlidePages {
        source: assemble(&title, &parts),
        assets: b.assets,
        shrunk,
        overflowing,
    }
}

fn font_dirs(deck: &Deck) -> Vec<std::path::PathBuf> {
    deck.brand
        .as_ref()
        .map(|b| b.font_dirs())
        .unwrap_or_default()
}

/// The deck as a landscape PDF, one page per slide, and the warnings the layout found.
pub fn pdf(
    deck: &Deck,
    load: &dyn Fn(&str) -> Option<Picture>,
) -> Result<(Vec<u8>, Vec<String>), hq_export::ExportError> {
    let fonts = font_dirs(deck);
    let pages = layout(deck, load, &|s, a| {
        hq_export::render::source_page_count(s, a, &fonts).ok()
    });
    let bytes = hq_export::render::source_pdf(&pages.source, &pages.assets, &fonts)?;
    Ok((bytes, pages.warnings_with(deck)))
}

/// The deck's slides as PNGs (at most `max_pages`), the slide count and the layout's warnings.
pub fn pngs(
    deck: &Deck,
    load: &dyn Fn(&str) -> Option<Picture>,
    max_pages: usize,
) -> Result<SlidePngs, hq_export::ExportError> {
    let fonts = font_dirs(deck);
    let pages = layout(deck, load, &|s, a| {
        hq_export::render::source_page_count(s, a, &fonts).ok()
    });
    let (images, total) =
        hq_export::render::source_pngs(&pages.source, &pages.assets, &fonts, 1.2, max_pages)?;
    Ok((images, total, pages.warnings_with(deck)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck(md: &str) -> Deck {
        Deck::from_markdown("Costs review", md)
    }

    fn no_pictures(_: &str) -> Option<Picture> {
        None
    }

    #[test]
    fn a_deck_is_one_landscape_page_per_slide_with_a_title_slide() {
        let d = deck("## Rent\n\n- 40% of costs\n- Up 5%\n\n## Plan\n\nRenegotiate in March.\n");
        let (pdf, warnings) = pdf(&d, &no_pictures).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
        assert!(warnings.is_empty(), "{warnings:?}");
        let pages = layout(&d, &no_pictures, &|s, a| {
            hq_export::render::source_page_count(s, a, &[]).ok()
        });
        assert_eq!(
            hq_export::render::source_page_count(&pages.source, &pages.assets, &[]).unwrap(),
            3
        );
    }

    #[test]
    fn a_card_with_too_much_on_it_is_shrunk_and_one_that_cannot_fit_is_named() {
        let bullets: String = (0..22)
            .map(|i| {
                format!(
                    "- point {i} with a handful of words to fill the line well past the margin\n"
                )
            })
            .collect();
        let lots: String = (0..70)
            .map(|i| format!("- item {i} has some words in it\n"))
            .collect();
        let d = deck(&format!(
            "## Tight\n\n{bullets}\n## Hopeless\n\n{lots}\n## Fine\n\n- ok\n"
        ));
        let pages = layout(&d, &no_pictures, &|s, a| {
            hq_export::render::source_page_count(s, a, &[]).ok()
        });
        assert!(pages.shrunk.contains(&2), "{pages:?}");
        assert_eq!(pages.overflowing, vec![3]);
        let w = pages.warnings().join(" ");
        assert!(w.contains("Slide 3 does not fit"), "{w}");
        assert!(w.contains("Slide 2 needed smaller type"), "{w}");
    }

    #[test]
    fn tables_charts_and_two_columns_lay_out() {
        let d = deck(
            "## Numbers\n\n| Item | Cost |\n|---|---|\n| Rent | UGX 1,200,000 |\n| Power | UGX 300,000 |\n\n```chart\n{\"type\":\"bar\",\"labels\":[\"A\",\"B\"],\"series\":[{\"name\":\"x\",\"values\":[1,2]}]}\n```\n\n## Compare\n\n<!-- layout: two-column -->\n\n- left\n\n---\n\n- right\n",
        );
        let (images, total, warnings) = pngs(&d, &no_pictures, 6).unwrap();
        assert_eq!(total, 3);
        assert_eq!(images.len(), 3);
        // A table and a chart on one card is a lot: it may shrink, and it must still fit.
        assert!(
            warnings.iter().all(|w| !w.contains("does not fit")),
            "{warnings:?}"
        );
        assert!(images[0].starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn the_brand_colour_replaces_the_house_blue_on_every_slide() {
        let mut d = deck("## A\n\n- one\n\n| a | b |\n|---|---|\n| 1 | 2 |\n");
        d.accent = Some("0b6e4f".into());
        let pages = layout(&d, &no_pictures, &|_, _| Some(1));
        assert!(pages.source.contains("#0B6E4F"), "{}", pages.source);
        assert!(!pages.source.contains("1F4E79"));
    }

    #[test]
    fn a_long_title_gets_smaller_type_and_a_line_break_is_a_line_break() {
        let d = deck("## A title\n\n- one<br>two\n");
        let pages = layout(&d, &no_pictures, &|_, _| Some(1));
        assert!(pages.source.contains("#card-title("), "{}", pages.source);
        assert!(pages.source.contains("#linebreak()"), "{}", pages.source);
        // As many words as a title could hold still lay out on the one page.
        let d = deck(&format!("## {}\n\n- one\n", "word ".repeat(60)));
        let pages = layout(&d, &no_pictures, &|s, a| {
            hq_export::render::source_page_count(s, a, &[]).ok()
        });
        assert!(
            pages.shrunk.is_empty() && pages.overflowing.is_empty(),
            "{pages:?}"
        );
    }
}
