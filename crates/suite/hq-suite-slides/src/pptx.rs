//! A deck as a native `.pptx` file: the package parts written by hand, no template and no tool.
//!
//! One slide master, two layouts (title and content, title and two columns), a theme in the house
//! blue with a bar across the top, and one part per card. Placeholders carry the titles and bodies so PowerPoint's outline
//! view, accessibility checker and other readers find them. Tables are real tables. Pictures are
//! not placed yet; the deck says how many were left out.

use std::io::{Cursor, Write};

use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use std::collections::HashMap;
use std::sync::Arc;

use crate::brand::{CardFrame, MARGIN, Opening, Rect, SLIDE_H, SLIDE_W, is_dark};
use crate::deck::{Card, Deck, Item, Kind, Layout, Look, Run, Speed};
use hq_export::chart::Chart;
use hq_export::{BrandLook, Logo};

/// A picture ready to go in the file: PNG bytes and their size in pixels.
#[derive(Debug, Clone)]
pub struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Gives the picture a note links by the path it wrote, or `None` when it must not or cannot be
/// placed (outside the vault, too large, not an image).
pub type PictureLoader<'a> = &'a dyn Fn(&str) -> Option<Picture>;

/// What the file holds of the pictures the deck links.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PptxReport {
    pub pictures_placed: usize,
    pub pictures_left_out: usize,
}

/// Pictures found so far while the cards are written, shared by every card.
struct Media<'a> {
    load: PictureLoader<'a>,
    /// The distinct pictures, in the order they were first placed.
    files: Vec<Picture>,
    by_src: HashMap<String, usize>,
    report: PptxReport,
    style: Style,
}

/// What the deck's look gives every card.
struct Style {
    /// The deck's accent and the pale tint of a banded row, six hex digits each.
    accent: String,
    band: String,
    /// EMU one character of text takes per hundredth of a point of size.
    char_emu: f64,
    brand: Option<Arc<BrandLook>>,
}

/// Most pictures one file may hold, so a hostile note cannot ask for unbounded memory.
const MAX_PICTURES: usize = 200;
/// Least height a picture is given, in EMU.
const MIN_PICTURE_H: i64 = 457_200;

#[derive(Debug, thiserror::Error)]
pub enum PptxError {
    #[error("the file could not be written: {0}")]
    Write(String),
}

const TITLE_H: i64 = 1_143_000;
const BODY_TOP: i64 = 1_752_600;
const BODY_H: i64 = SLIDE_H - BODY_TOP - 457_200;
const GAP: i64 = 304_800;
/// Hundredths of a point.
const TITLE_SIZE: u32 = 3200;
const DECK_TITLE_SIZE: u32 = 4800;
const BODY_SIZE: u32 = 2400;
/// The top level text of a card short enough to sit in the middle of the slide.
const SPARSE_SIZE: u32 = 2800;
const NESTED_SIZE: u32 = 2000;
const CODE_SIZE: u32 = 1800;
const TABLE_SIZE: u32 = 1800;
/// The house blue (the same as a Word file's headings and a sheet's header row), the tint under a
/// banded row, a hairline between rows and the grey of a slide number.
pub(crate) const DEFAULT_ACCENT: &str = "1F4E79";
const HAIRLINE: &str = "D5DAE0";
const MUTED: &str = "7F7F7F";
/// Height of the bar across the top of a content card.
const BAR_H: i64 = 118_872;
const INDENT: i64 = 342_900;
const ROW_H: i64 = 400_050;
/// About one line of body text, and the space left between text and a table.
const LINE_H: i64 = 457_200;
const TABLE_GAP: i64 = 152_400;
/// EMU one character of text takes per hundredth of a point of size: half an em, 12,700 EMU a point.
const CHAR_EMU_PER_SIZE: f64 = 63.5;
/// The same for a brand's font, which may be wider (0.6 of an em).
const BRAND_CHAR_EMU: f64 = 76.2;
const CELL_PAD_EMU: i64 = 2 * 91_440;

const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// Text that sits in no placeholder (table cells, slide numbers) is set in the deck's own font
/// instead of whatever the program falls back to.
const PLAIN_TEXT: &str = "<a:defPPr><a:defRPr lang=\"en-US\"/></a:defPPr><a:lvl1pPr marL=\"0\" algn=\"l\" defTabSz=\"914400\" rtl=\"0\" eaLnBrk=\"1\" latinLnBrk=\"0\" hangingPunct=\"1\"><a:defRPr sz=\"1800\" kern=\"1200\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mn-lt\"/><a:ea typeface=\"+mn-ea\"/><a:cs typeface=\"+mn-cs\"/></a:defRPr></a:lvl1pPr>";

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Characters XML 1.0 cannot hold would make the file unreadable.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

fn run_xml(run: &Run, size: u32) -> String {
    let mut attrs = format!("lang=\"en-US\" sz=\"{size}\" dirty=\"0\"");
    if run.bold {
        attrs.push_str(" b=\"1\"");
    }
    if run.italic {
        attrs.push_str(" i=\"1\"");
    }
    let font = if run.code {
        "<a:latin typeface=\"Courier New\"/>"
    } else {
        ""
    };
    // PowerPoint shows a newline inside a run as a space: a new line is an element of its own.
    let parts: Vec<String> = run
        .text
        .split('\n')
        .map(|part| {
            if part.is_empty() {
                return String::new();
            }
            format!(
                "<a:r><a:rPr {attrs}>{font}</a:rPr><a:t>{}</a:t></a:r>",
                esc(part)
            )
        })
        .collect();
    parts.join(&format!("<a:br><a:rPr {attrs}/></a:br>"))
}

fn runs_xml(runs: &[Run], size: u32) -> String {
    runs.iter().map(|r| run_xml(r, size)).collect()
}

fn para(ppr: &str, runs: &[Run], size: u32) -> String {
    format!(
        "<a:p>{ppr}{}<a:endParaRPr lang=\"en-US\" sz=\"{size}\" dirty=\"0\"/></a:p>",
        runs_xml(runs, size)
    )
}

fn bullet_ppr(level: u8, number: bool) -> String {
    let mar = INDENT * (i64::from(level) + 1);
    let mark = if number {
        "<a:buFont typeface=\"+mj-lt\"/><a:buAutoNum type=\"arabicPeriod\"/>".to_string()
    } else {
        "<a:buFont typeface=\"Arial\"/><a:buChar char=\"&#8226;\"/>".to_string()
    };
    format!("<a:pPr marL=\"{mar}\" indent=\"-{INDENT}\" lvl=\"{level}\">{mark}</a:pPr>")
}

fn plain_ppr() -> &'static str {
    "<a:pPr marL=\"0\" indent=\"0\"><a:buNone/></a:pPr>"
}

/// The paragraphs of a card, with the top level text at `body` (a sparse card is set larger).
fn items_xml_sized(items: &[Item], body: u32) -> String {
    let size_for = |level: u8| if level == 0 { body } else { NESTED_SIZE };
    let mut out = String::new();
    for item in items {
        match item {
            Item::Bullet { level, runs } => {
                out.push_str(&para(&bullet_ppr(*level, false), runs, size_for(*level)));
            }
            Item::Number { level, runs } => {
                out.push_str(&para(&bullet_ppr(*level, true), runs, size_for(*level)));
            }
            Item::Paragraph(runs) => out.push_str(&para(plain_ppr(), runs, body)),
            Item::Code(text) => {
                for line in text.lines() {
                    let run = Run {
                        text: line.to_string(),
                        code: true,
                        ..Run::default()
                    };
                    out.push_str(&para(plain_ppr(), &[run], CODE_SIZE));
                }
            }
            Item::Table(_) | Item::Picture { .. } | Item::Chart(_) => {}
        }
    }
    if out.is_empty() {
        out.push_str("<a:p><a:endParaRPr lang=\"en-US\"/></a:p>");
    }
    out
}

/// Whether a card's text is short enough to sit in the middle of the slide instead of hanging
/// from the title: one column, nothing under it, at most four top-level lines and 220 characters.
fn is_sparse(owned: &[Item], columns: usize, has_below: bool) -> bool {
    if columns != 1 || has_below || owned.is_empty() || owned.len() > 4 {
        return false;
    }
    let mut chars = 0;
    for item in owned {
        let runs = match item {
            Item::Bullet { level: 0, runs } | Item::Number { level: 0, runs } => runs,
            Item::Paragraph(runs) => runs,
            _ => return false,
        };
        chars += runs.iter().map(|r| r.text.chars().count()).sum::<usize>();
    }
    chars <= 220
}

/// Where text sits in its box. `Top` leaves it to the layout.
#[derive(Clone, Copy)]
enum Anchor {
    Top,
    Middle,
    Bottom,
}

fn shape(
    id: u32,
    name: &str,
    ph: &str,
    xfrm: Option<(i64, i64, i64, i64)>,
    anchor: Anchor,
    body: &str,
) -> String {
    let anchor = match anchor {
        Anchor::Top => "",
        Anchor::Middle => " anchor=\"ctr\"",
        Anchor::Bottom => " anchor=\"b\"",
    };
    let sp_pr = match xfrm {
        Some((x, y, w, h)) => format!(
            "<p:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm></p:spPr>"
        ),
        None => "<p:spPr/>".to_string(),
    };
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph {ph}/></p:nvPr></p:nvSpPr>{sp_pr}<p:txBody><a:bodyPr{anchor}><a:normAutofit/></a:bodyPr><a:lstStyle/>{body}</p:txBody></p:sp>"
    )
}

/// A cell edge: a hairline, or nothing.
fn edge(side: &str, color: Option<&str>) -> String {
    match color {
        Some(c) => format!(
            "<a:{side} w=\"9525\" cap=\"flat\" cmpd=\"sng\" algn=\"ctr\"><a:solidFill><a:srgbClr val=\"{c}\"/></a:solidFill><a:prstDash val=\"solid\"/></a:{side}>"
        ),
        None => format!("<a:{side} w=\"0\"><a:noFill/></a:{side}>"),
    }
}

/// Whether a cell reads as a number (`1,150`, `19.0%`, `UGX 12,100,000`, `(40)`), so its column is
/// aligned to the right.
fn looks_numeric(text: &str) -> bool {
    let t = text
        .trim()
        .trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '$' || c == ' ');
    t.chars().any(|c| c.is_ascii_digit())
        && t.chars()
            .all(|c| c.is_ascii_digit() || ",.%-+() ".contains(c))
}

/// Column widths (EMU) that fit `width`, and the text size to use. Every column first gets what its
/// longest word needs, so a number is never broken across lines, then the rest is shared by how
/// much text the column holds. When the words alone do not fit, the text steps down a size at a
/// time, to 12 pt, before the columns are squeezed.
fn table_layout(rows: &[Vec<String>], cols: usize, width: i64, char_emu: f64) -> (Vec<i64>, u32) {
    let mut longest = vec![0usize; cols];
    let mut total = vec![0usize; cols];
    for (r, row) in rows.iter().enumerate() {
        for c in 0..cols {
            let text = row.get(c).map_or("", String::as_str);
            let bold = if r == 0 { 1.1 } else { 1.0 };
            let w = text
                .split_whitespace()
                .map(|w| w.chars().count())
                .max()
                .unwrap_or(0);
            longest[c] = longest[c].max((w as f64 * bold).ceil() as usize);
            total[c] = total[c].max((text.chars().count() as f64 * bold).ceil() as usize);
        }
    }
    let mut size: u32 = if cols <= 4 {
        TABLE_SIZE
    } else if cols <= 6 {
        1600
    } else {
        1400
    };
    let emu =
        |chars: usize, size: u32| (chars as f64 * f64::from(size) * char_emu) as i64 + CELL_PAD_EMU;
    let mut need: Vec<i64> = longest.iter().map(|c| emu((*c).max(2), size)).collect();
    while need.iter().sum::<i64>() > width && size > 1200 {
        size -= 200;
        need = longest.iter().map(|c| emu((*c).max(2), size)).collect();
    }
    let need_sum: i64 = need.iter().sum();
    let mut widths: Vec<i64> = if need_sum >= width {
        need.iter().map(|n| n * width / need_sum).collect()
    } else {
        let want: Vec<i64> = total
            .iter()
            .zip(&need)
            .map(|(t, n)| emu((*t).min(60), size).max(*n))
            .collect();
        let room: Vec<i64> = want.iter().zip(&need).map(|(w, n)| w - n).collect();
        let room_sum: i64 = room.iter().sum();
        let spare = width - need_sum;
        // Half the spare room is shared equally, so a table of short columns is not lopsided, and
        // half goes by how much text each column holds.
        let (even, by_text) = (spare / 2, spare - spare / 2);
        need.iter()
            .zip(&room)
            .map(|(n, r)| {
                let share = if room_sum == 0 {
                    0
                } else {
                    by_text * r / room_sum
                };
                let base = if room_sum == 0 { spare } else { even };
                n + base / cols as i64 + share
            })
            .collect()
    };
    // Rounding leaves a few EMU: the last column takes them.
    let sum: i64 = widths.iter().sum();
    if let Some(last) = widths.last_mut() {
        *last += width - sum;
    }
    (widths, size)
}

fn table_xml(id: u32, rows: &[Vec<String>], (x, y, w): (i64, i64, i64), style: &Style) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let (accent, band) = (style.accent.as_str(), style.band.as_str());
    let (widths, size) = table_layout(rows, cols, w, style.char_emu);
    let grid: String = widths
        .iter()
        .map(|cw| format!("<a:gridCol w=\"{cw}\"/>"))
        .collect();
    // A column is aligned right when most of its body cells are numbers.
    let right: Vec<bool> = (0..cols)
        .map(|c| {
            let body: Vec<&String> = rows.iter().skip(1).filter_map(|r| r.get(c)).collect();
            !body.is_empty() && body.iter().filter(|t| looks_numeric(t)).count() * 2 >= body.len()
        })
        .collect();
    let row_h = (ROW_H * i64::from(size) / 1800).max(300_000);
    let body: String = rows
        .iter()
        .enumerate()
        .map(|(r, row)| {
            let cells: String = (0..cols)
                .map(|c| {
                    let run = Run {
                        text: row.get(c).cloned().unwrap_or_default(),
                        bold: r == 0,
                        ..Run::default()
                    };
                    let ppr = if right[c] {
                        "<a:pPr algn=\"r\"/>"
                    } else {
                        ""
                    };
                    let mut text = para(ppr, &[run], size);
                    let fill = if r == 0 {
                        text = tint(&text, "FFFFFF");
                        solid(accent)
                    } else if r % 2 == 0 {
                        solid(band)
                    } else {
                        String::new()
                    };
                    let rule = if r == 0 { None } else { Some(HAIRLINE) };
                    format!(
                        "<a:tc><a:txBody><a:bodyPr/><a:lstStyle/>{text}</a:txBody><a:tcPr marL=\"91440\" marR=\"91440\" marT=\"54864\" marB=\"54864\" anchor=\"ctr\">{}{}{}{}{fill}</a:tcPr></a:tc>",
                        edge("lnL", None),
                        edge("lnR", None),
                        edge("lnT", None),
                        edge("lnB", rule),
                    )
                })
                .collect();
            format!("<a:tr h=\"{row_h}\">{cells}</a:tr>")
        })
        .collect();
    let h = row_h * rows.len() as i64;
    format!(
        "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"{id}\" name=\"Table {id}\"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp=\"1\"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr firstRow=\"1\" bandRow=\"1\"/><a:tblGrid>{grid}</a:tblGrid>{body}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"
    )
}

/// The height a table takes, for placing what comes under it.
fn table_height(rows: &[Vec<String>], width: i64, char_emu: f64) -> i64 {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let (_, size) = table_layout(rows, cols, width, char_emu);
    (ROW_H * i64::from(size) / 1800).max(300_000) * rows.len() as i64
}

fn solid(hex: &str) -> String {
    format!("<a:solidFill><a:srgbClr val=\"{hex}\"/></a:solidFill>")
}

/// `xml` with a text colour on every run, so a card's text takes the colour its comment names. The
/// fill goes first in the run properties, where the schema wants it.
fn tint(xml: &str, hex: &str) -> String {
    let fill = solid(hex);
    let mut out = String::with_capacity(xml.len() + xml.matches("<a:rPr ").count() * fill.len());
    let mut rest = xml;
    while let Some(at) = rest.find("<a:rPr ") {
        let Some(close) = rest[at..].find('>') else {
            break;
        };
        let end = at + close + 1;
        out.push_str(&rest[..end]);
        // A run that already has a colour (a table's white header text) keeps it.
        if !rest[end..].starts_with("<a:solidFill>") {
            out.push_str(&fill);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn background_xml(look: &Look) -> String {
    look.background.as_deref().map_or_else(String::new, |hex| {
        format!("<p:bg><p:bgPr>{}<a:effectLst/></p:bgPr></p:bg>", solid(hex))
    })
}

fn transition_xml(look: &Look) -> String {
    let Some(t) = look.transition else {
        return String::new();
    };
    let kind = match t.kind {
        Kind::None => return String::new(),
        Kind::Fade => "fade",
        Kind::Push => "push",
        Kind::Wipe => "wipe",
        Kind::Split => "split",
        Kind::Cover => "cover",
        Kind::Dissolve => "dissolve",
    };
    let speed = match t.speed {
        Speed::Slow => "slow",
        Speed::Medium => "med",
        Speed::Fast => "fast",
    };
    format!("<p:transition spd=\"{speed}\"><p:{kind}/></p:transition>")
}

/// `bare` keeps the master's bar or logo off the slide (the title card, a dark card of a brand).
fn slide_part(shapes: &str, look: &Look, bare: bool) -> String {
    let shapes = match look.color.as_deref() {
        Some(hex) => tint(shapes, hex),
        None => shapes.to_string(),
    };
    let (bg, transition) = (background_xml(look), transition_xml(look));
    let master = if bare { " showMasterSp=\"0\"" } else { "" };
    format!(
        "{XML}<p:sld xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\"{master}><p:cSld>{bg}<p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>{transition}</p:sld>"
    )
}

fn title_slide(deck: &Deck, style: &Style) -> String {
    let title = Run {
        text: deck.title.clone(),
        ..Run::default()
    };
    let subtitle: Vec<Vec<Run>> = deck.subtitle.clone();
    // A deck that names no colour opens on the accent with white text. One that names a colour
    // keeps exactly what it asked for.
    let plain = deck.look.background.is_none() && deck.look.color.is_none();
    let look = if plain {
        Look {
            background: Some(style.accent.clone()),
            color: Some("FFFFFF".to_string()),
            ..deck.look.clone()
        }
    } else {
        deck.look.clone()
    };
    let mut shapes = shape(
        2,
        "Title 1",
        "type=\"title\"",
        Some((MARGIN, 1_900_000, SLIDE_W - 2 * MARGIN, 1_600_000)),
        Anchor::Top,
        &para("", &[title], DECK_TITLE_SIZE),
    );
    if plain {
        // A short white rule between the title and the subtitle.
        shapes.push_str(&format!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"9\" name=\"Rule\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{}\" y=\"3600000\"/><a:ext cx=\"1371600\" cy=\"45720\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill><a:ln><a:noFill/></a:ln></p:spPr></p:sp>",
            MARGIN + 91_440
        ));
    }
    if !subtitle.is_empty() {
        let body: String = subtitle
            .iter()
            .map(|r| para(plain_ppr(), r, BODY_SIZE))
            .collect();
        shapes.push_str(&shape(
            3,
            "Content Placeholder 2",
            "idx=\"1\"",
            Some((MARGIN, 3_850_000, SLIDE_W - 2 * MARGIN, 1_371_600)),
            Anchor::Top,
            &body,
        ));
    }
    // A brand's deck that names its own dark background cannot carry the master's logo.
    let dark = style.brand.is_some() && is_dark(look.background.as_deref());
    slide_part(&shapes, &look, plain || dark)
}

/// The largest of `sizes` (hundredths of a point) at which a brand's title fits its box, or the
/// smallest. Reckoned for a wide bold face: 0.56 of the size to a character, 1.4 to a line.
fn title_size(title: &str, (_, _, w, h): Rect, sizes: &[u32]) -> u32 {
    let (w, h) = ((w - 182_880) as f64 / 127.0, (h - 91_440) as f64 / 127.0);
    let fits = |size: f64| {
        let line = (w / (size * 0.56)).max(1.0) as usize;
        let (mut lines, mut used) = (1usize, 0usize);
        for word in title.split_whitespace().map(|word| word.chars().count()) {
            if used > 0 && used + 1 + word > line {
                lines += 1;
                used = 0;
            }
            used += word + usize::from(used > 0);
            lines += used.saturating_sub(1) / line;
            used = (used.max(1) - 1) % line + 1;
        }
        lines as f64 * size * 1.4 <= h
    };
    let fitting = sizes.iter().find(|&&size| fits(f64::from(size)));
    *fitting.or(sizes.last()).unwrap_or(&TITLE_SIZE)
}

/// A filled rectangle that holds no text: the bar, a line under a title.
fn bar_xml(id: u32, name: &str, (x, y, w, h): Rect, fill: &str) -> String {
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr/><p:nvPr userDrawn=\"1\"/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>{fill}<a:ln><a:noFill/></a:ln></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang=\"en-US\"/></a:p></p:txBody></p:sp>"
    )
}

/// The opening slide of a brand's deck, and the media it uses.
fn brand_opening(deck: &Deck, brand: &BrandLook, media: &mut Media<'_>) -> (String, Vec<usize>) {
    let accent = deck.accent_color();
    let opening = Opening::of(brand, &accent);
    let algn = if brand.centered { "ctr" } else { "l" };
    let ppr = format!("<a:pPr marL=\"0\" indent=\"0\" algn=\"{algn}\"><a:buNone/></a:pPr>");
    let at = (MARGIN, 1_900_000, SLIDE_W - 2 * MARGIN, 1_600_000);
    let size = title_size(&deck.title, at, &[DECK_TITLE_SIZE, 4000, 3600, 3000, 2400]);
    let title = Run {
        text: deck.title.clone(),
        ..Run::default()
    };
    let mut shapes = tint(
        &shape(
            2,
            "Title 1",
            "type=\"title\"",
            Some(at),
            Anchor::Bottom,
            &para(&ppr, &[title], size),
        ),
        opening.title_color,
    );
    let mut used = Vec::new();
    if let Some((logo, at)) = &opening.logo
        && let Some(n) = media.logo(Some(logo))
    {
        used.push(n);
        shapes.push_str(&picture_xml(7, 2, &format!("{} logo", brand.name), *at));
    }
    if let Some((at, color)) = opening.rule {
        shapes.push_str(&bar_xml(9, "Rule", at, &solid(color)));
    }
    if let Some(at) = opening.foot {
        shapes.push_str(&bar_xml(10, "Foot", at, &solid(&accent)));
    }
    if !deck.subtitle.is_empty() {
        let body: String = deck
            .subtitle
            .iter()
            .map(|r| para(&ppr, r, BODY_SIZE))
            .collect();
        let body = shape(
            3,
            "Content Placeholder 2",
            "idx=\"1\"",
            Some((MARGIN, 3_850_000, SLIDE_W - 2 * MARGIN, 1_371_600)),
            Anchor::Top,
            &body,
        );
        shapes.push_str(&match opening.background {
            Some(_) => tint(&body, "FFFFFF"),
            None => body,
        });
    }
    let look = Look {
        background: opening.background.map(str::to_string),
        ..deck.look.clone()
    };
    (slide_part(&shapes, &look, true), used)
}

/// The slide number, small and grey at the bottom right of a card.
fn slide_number(id: u32) -> String {
    let (w, h) = (914_400, 320_000);
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Slide number\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap=\"none\" lIns=\"0\" rIns=\"0\" anchor=\"ctr\"/><a:lstStyle/><a:p><a:pPr algn=\"r\"/><a:fld id=\"{{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}}\" type=\"slidenum\"><a:rPr lang=\"en-US\" sz=\"1200\" dirty=\"0\">{}</a:rPr><a:t>&#8249;#&#8250;</a:t></a:fld><a:endParaRPr lang=\"en-US\" sz=\"1200\" dirty=\"0\"/></a:p></p:txBody></p:sp>",
        SLIDE_W - MARGIN - w,
        SLIDE_H - 420_000,
        solid(MUTED),
    )
}

/// The slide's XML and the media it uses (indexes into `media.files`, in the order its relationships list them).
fn card_slide(card: &Card, media: &mut Media<'_>) -> (String, Vec<usize>) {
    let mut used: Vec<usize> = Vec::new();
    let title = Run {
        text: card.title.clone(),
        ..Run::default()
    };
    // The logo takes room from a title, so a long one is written smaller. PowerPoint itself shrinks
    // a title only once somebody edits it.
    let size = media.style.brand.as_ref().map_or(TITLE_SIZE, |brand| {
        let at = CardFrame::of(brand, brand.logo.as_ref()).title;
        title_size(&card.title, at, &[TITLE_SIZE, 2800, 2400, 2000, 1800])
    });
    let mut shapes = shape(
        2,
        "Title 1",
        "type=\"title\"",
        None,
        Anchor::Top,
        &para("", &[title], size),
    );
    let columns = card.columns.len().max(1);
    let col_w = (SLIDE_W - 2 * MARGIN - GAP * (columns as i64 - 1)) / columns as i64;
    let mut id = 3;
    // A chart becomes a picture when it can be drawn, and its table when it cannot.
    let drawn: Vec<Vec<Item>> = card
        .columns
        .iter()
        .map(|items| {
            items
                .iter()
                .flat_map(|it| match it {
                    Item::Chart(c) => match media.draw_chart(c) {
                        Some(src) => vec![Item::Picture {
                            src,
                            alt: c.title.clone().unwrap_or_else(|| "Chart".into()),
                        }],
                        None => chart_table(c),
                    },
                    other => vec![other.clone()],
                })
                .collect()
        })
        .collect();
    for (i, items) in drawn.iter().enumerate() {
        let x = MARGIN + (col_w + GAP) * i as i64;
        let tables: Vec<&Item> = items
            .iter()
            .filter(|it| matches!(it, Item::Table(_)))
            .collect();
        let pictures: Vec<&Item> = items
            .iter()
            .filter(|it| matches!(it, Item::Picture { .. } | Item::Chart(_)))
            .collect();
        let owned: Vec<Item> = items
            .iter()
            .filter(|it| !matches!(it, Item::Table(_) | Item::Picture { .. } | Item::Chart(_)))
            .cloned()
            .collect();
        let has_below = !tables.is_empty() || !pictures.is_empty();
        let sparse = is_sparse(&owned, columns, has_below);
        let idx = i + 1;
        // Room for the text above a table: a line each, but never more than half the body.
        let text_h = if !has_below {
            BODY_H
        } else {
            (owned.len() as i64 * LINE_H).clamp(LINE_H, BODY_H / 2)
        };
        if !(owned.is_empty() && has_below) {
            shapes.push_str(&shape(
                id,
                &format!("Content Placeholder {id}"),
                &format!("idx=\"{idx}\""),
                if columns == 1 && !has_below {
                    None
                } else {
                    Some((x, BODY_TOP, col_w, text_h))
                },
                if sparse { Anchor::Middle } else { Anchor::Top },
                &items_xml_sized(&owned, if sparse { SPARSE_SIZE } else { BODY_SIZE }),
            ));
            id += 1;
        }
        let table_top = if owned.is_empty() {
            BODY_TOP
        } else {
            BODY_TOP + text_h + TABLE_GAP
        };
        let mut below = table_top;
        for t in tables {
            if let Item::Table(rows) = t {
                shapes.push_str(&table_xml(id, rows, (x, table_top, col_w), &media.style));
                below += table_height(rows, col_w, media.style.char_emu) + TABLE_GAP;
                id += 1;
            }
        }
        let loaded: Vec<(usize, String)> = pictures
            .iter()
            .filter_map(|p| match p {
                Item::Picture { src, alt } => media.place(src).map(|n| (n, alt.clone())),
                _ => None,
            })
            .collect();
        let room = (BODY_TOP + BODY_H - below).max(MIN_PICTURE_H);
        let slot = (room / loaded.len().max(1) as i64).max(MIN_PICTURE_H);
        for (k, (n, alt)) in loaded.iter().enumerate() {
            let pic = &media.files[*n];
            // Fit inside the column and the slot, keeping the picture's proportions.
            let scale =
                (col_w as f64 / f64::from(pic.width)).min(slot as f64 / f64::from(pic.height));
            let (w, h) = (
                (f64::from(pic.width) * scale) as i64,
                (f64::from(pic.height) * scale) as i64,
            );
            let (px, py) = (x + (col_w - w) / 2, below + slot * k as i64);
            let rid = used.len() + 2;
            used.push(*n);
            shapes.push_str(&picture_xml(id, rid, alt, (px, py, w, h)));
            id += 1;
        }
    }
    shapes.push_str(&slide_number(id));
    // The logo the master carries is for white: a dark card has the other one, or none.
    let brand = media.style.brand.clone();
    let bare = brand.is_some() && is_dark(card.look.background.as_deref());
    if let Some(brand) = brand.filter(|_| bare) {
        let frame = CardFrame::of(&brand, brand.logo_dark.as_ref());
        if let (Some(at), Some(n)) = (frame.logo, media.logo(brand.logo_dark.as_ref())) {
            used.push(n);
            let alt = format!("{} logo", brand.name);
            shapes.push_str(&picture_xml(id + 1, used.len() + 1, &alt, at));
        }
        if let (Some(at), Some(color)) = (frame.rule, &brand.title_rule) {
            shapes.push_str(&bar_xml(id + 2, "Rule", at, &solid(color)));
        }
    }
    (slide_part(&shapes, &card.look, bare), used)
}

impl Media<'_> {
    /// The place in the file of one of the brand's logos, stored once.
    fn logo(&mut self, logo: Option<&Logo>) -> Option<usize> {
        let logo = logo?;
        if let Some(n) = self.files.iter().position(|p| p.png == logo.png) {
            return Some(n);
        }
        self.files.push(Picture {
            png: logo.png.clone(),
            width: logo.width,
            height: logo.height,
        });
        Some(self.files.len() - 1)
    }

    /// A drawn chart stored as a picture. Returns the key `place` finds it under, or `None` when
    /// it could not be drawn (the card then carries the chart's table instead).
    fn draw_chart(&mut self, chart: &Chart) -> Option<String> {
        if self.files.len() >= MAX_PICTURES {
            return None;
        }
        let png =
            hq_export::render::chart_png(chart, &self.style.accent, self.style.brand.as_deref())?;
        let (width, height) = png_size(&png)?;
        self.files.push(Picture { png, width, height });
        let key = format!("\u{0}chart{}", self.files.len());
        self.by_src.insert(key.clone(), self.files.len() - 1);
        Some(key)
    }

    /// The picture's place in the file, loading it the first time, or `None` if it is left out.
    fn place(&mut self, src: &str) -> Option<usize> {
        if let Some(&n) = self.by_src.get(src) {
            self.report.pictures_placed += 1;
            return Some(n);
        }
        let loaded = if self.files.len() < MAX_PICTURES {
            (self.load)(src).filter(|p| p.width > 0 && p.height > 0)
        } else {
            None
        };
        match loaded {
            Some(p) => {
                self.files.push(p);
                let n = self.files.len() - 1;
                self.by_src.insert(src.to_string(), n);
                self.report.pictures_placed += 1;
                Some(n)
            }
            None => {
                self.report.pictures_left_out += 1;
                None
            }
        }
    }
}

/// A chart the file could not draw, as the numbers it holds: its title, then a table.
fn chart_table(chart: &Chart) -> Vec<Item> {
    let plain = |cell: &[hq_export::doc::Inline]| hq_export::doc::plain_text(cell);
    let t = chart.table();
    let mut rows = vec![t.header.iter().map(|c| plain(c)).collect::<Vec<String>>()];
    rows.extend(t.rows.iter().map(|r| r.iter().map(|c| plain(c)).collect()));
    let mut out = Vec::new();
    if let Some(title) = &chart.title {
        out.push(Item::Paragraph(vec![Run {
            text: title.clone(),
            bold: true,
            ..Run::default()
        }]));
    }
    out.push(Item::Table(rows));
    out
}

/// The pixel size a PNG's header states.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let w = u32::from_be_bytes(png.get(16..20)?.try_into().ok()?);
    let h = u32::from_be_bytes(png.get(20..24)?.try_into().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

fn picture_xml(id: u32, rid: usize, alt: &str, (x, y, w, h): (i64, i64, i64, i64)) -> String {
    format!(
        "<p:pic><p:nvPicPr><p:cNvPr id=\"{id}\" name=\"Picture {id}\" descr=\"{}\"/><p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId{rid}\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic>",
        esc(alt)
    )
}

fn rels(entries: &[(&str, &str, &str)]) -> String {
    let body: String = entries
        .iter()
        .map(|(id, kind, target)| {
            format!("<Relationship Id=\"{id}\" Type=\"{REL}/{kind}\" Target=\"{target}\"/>")
        })
        .collect();
    format!(
        "{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{body}</Relationships>"
    )
}

fn layout_part(name: &str, kind: &str, columns: usize) -> String {
    let title = "<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Title 1\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"title\"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\"/><a:t>Title</a:t></a:r></a:p></p:txBody></p:sp>";
    let col_w = (SLIDE_W - 2 * MARGIN - GAP * (columns as i64 - 1)) / columns as i64;
    let bodies: String = (0..columns)
        .map(|i| {
            let x = MARGIN + (col_w + GAP) * i as i64;
            let id = 3 + i;
            let idx = i + 1;
            let xfrm = if columns == 1 {
                "<p:spPr/>".to_string()
            } else {
                format!("<p:spPr><a:xfrm><a:off x=\"{x}\" y=\"{BODY_TOP}\"/><a:ext cx=\"{col_w}\" cy=\"{BODY_H}\"/></a:xfrm></p:spPr>")
            };
            format!(
                "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Content Placeholder {id}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph idx=\"{idx}\"/></p:nvPr></p:nvSpPr>{xfrm}<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr lvl=\"0\"/><a:r><a:rPr lang=\"en-US\"/><a:t>Text</a:t></a:r></a:p></p:txBody></p:sp>"
            )
        })
        .collect();
    format!(
        "{XML}<p:sldLayout xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\" type=\"{kind}\" preserve=\"1\"><p:cSld name=\"{name}\"><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>{title}{bodies}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"
    )
}

/// `logo_rid` is the relationship the master holds the brand's logo under.
fn master_part(style: &Style, logo_rid: Option<usize>) -> String {
    let accent1 = "<a:solidFill><a:schemeClr val=\"accent1\"/></a:solidFill>";
    let (mut furniture, mut anchor, mut algn) = (String::new(), "ctr", "l");
    let (tx, ty, ttw, th) = match &style.brand {
        None => {
            furniture.push_str(&bar_xml(20, "Accent bar", (0, 0, SLIDE_W, BAR_H), accent1));
            (MARGIN, 457_200, SLIDE_W - 2 * MARGIN, TITLE_H)
        }
        Some(brand) => {
            let frame = CardFrame::of(brand, brand.logo.as_ref());
            if let (Some(at), Some(rid)) = (frame.logo, logo_rid) {
                furniture.push_str(&picture_xml(20, rid, &format!("{} logo", brand.name), at));
            }
            if let (Some(at), Some(color)) = (frame.rule, &brand.title_rule) {
                furniture.push_str(&bar_xml(21, "Rule", at, &solid(color)));
            }
            if frame.title_at_foot {
                anchor = "b";
            }
            if brand.centered {
                algn = "ctr";
            }
            frame.title
        }
    };
    let level = |n: u32, size: u32| {
        let mar = INDENT * i64::from(n);
        format!(
            "<a:lvl{n}pPr marL=\"{mar}\" indent=\"-{INDENT}\" algn=\"l\" defTabSz=\"914400\" rtl=\"0\" eaLnBrk=\"1\" latinLnBrk=\"0\" hangingPunct=\"1\"><a:lnSpc><a:spcPct val=\"105000\"/></a:lnSpc><a:spcBef><a:spcPts val=\"1000\"/></a:spcBef><a:buFont typeface=\"Arial\"/><a:buChar char=\"&#8226;\"/><a:defRPr sz=\"{size}\" kern=\"1200\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mn-lt\"/><a:ea typeface=\"+mn-ea\"/><a:cs typeface=\"+mn-cs\"/></a:defRPr></a:lvl{n}pPr>"
        )
    };
    let body_levels: String = (1..=5)
        .map(|n| level(n, if n == 1 { BODY_SIZE } else { NESTED_SIZE }))
        .collect();
    format!(
        "{XML}<p:sldMaster xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\"><p:cSld><p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>{furniture}<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Title Placeholder 1\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"title\"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{tx}\" y=\"{ty}\"/><a:ext cx=\"{ttw}\" cy=\"{th}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr vert=\"horz\" lIns=\"91440\" tIns=\"45720\" rIns=\"91440\" bIns=\"45720\" rtlCol=\"0\" anchor=\"{anchor}\"><a:normAutofit/></a:bodyPr><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\"/><a:t>Title</a:t></a:r></a:p></p:txBody></p:sp><p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Text Placeholder 2\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{MARGIN}\" y=\"{BODY_TOP}\"/><a:ext cx=\"{tw}\" cy=\"{BODY_H}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr vert=\"horz\" lIns=\"91440\" tIns=\"45720\" rIns=\"91440\" bIns=\"45720\" rtlCol=\"0\"><a:normAutofit/></a:bodyPr><a:lstStyle/><a:p><a:pPr lvl=\"0\"/><a:r><a:rPr lang=\"en-US\"/><a:t>Text</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld><p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/><p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/><p:sldLayoutId id=\"2147483650\" r:id=\"rId2\"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle><a:lvl1pPr algn=\"{algn}\" defTabSz=\"914400\" rtl=\"0\" eaLnBrk=\"1\" latinLnBrk=\"0\" hangingPunct=\"1\"><a:lnSpc><a:spcPct val=\"90000\"/></a:lnSpc><a:spcBef><a:spcPct val=\"0\"/></a:spcBef><a:buNone/><a:defRPr sz=\"{TITLE_SIZE}\" b=\"1\" kern=\"1200\"><a:solidFill><a:schemeClr val=\"tx2\"/></a:solidFill><a:latin typeface=\"+mj-lt\"/><a:ea typeface=\"+mj-ea\"/><a:cs typeface=\"+mj-cs\"/></a:defRPr></a:lvl1pPr></p:titleStyle><p:bodyStyle>{body_levels}</p:bodyStyle><p:otherStyle>{PLAIN_TEXT}</p:otherStyle></p:txStyles></p:sldMaster>",
        tw = SLIDE_W - 2 * MARGIN,
    )
}

/// The house blue and a few companions for charts and shapes. A card's own colours still win.
fn theme_part(style: &Style) -> String {
    let (accent, band) = (style.accent.as_str(), style.band.as_str());
    let brand = style.brand.as_ref();
    let title = brand.map_or(accent, |b| b.title_color());
    let first = brand.map_or(accent, |b| b.main.as_str());
    let second = brand
        .map(|b| b.title_rule.as_deref().unwrap_or(accent))
        .unwrap_or("E07B00");
    let font = esc(brand.and_then(|b| b.font.as_deref()).unwrap_or("Calibri"));
    let fill = "<a:fillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:fillStyleLst>";
    let line = "<a:lnStyleLst><a:ln w=\"6350\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln><a:ln w=\"12700\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln><a:ln w=\"19050\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln></a:lnStyleLst>";
    let effect = "<a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>";
    let bg = "<a:bgFillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:bgFillStyleLst>";
    format!(
        "{XML}<a:theme xmlns:a=\"{NS_A}\" name=\"HQ Slides\"><a:themeElements><a:clrScheme name=\"HQ\"><a:dk1><a:srgbClr val=\"222222\"/></a:dk1><a:lt1><a:srgbClr val=\"FFFFFF\"/></a:lt1><a:dk2><a:srgbClr val=\"{title}\"/></a:dk2><a:lt2><a:srgbClr val=\"{band}\"/></a:lt2><a:accent1><a:srgbClr val=\"{first}\"/></a:accent1><a:accent2><a:srgbClr val=\"{second}\"/></a:accent2><a:accent3><a:srgbClr val=\"2A9D5C\"/></a:accent3><a:accent4><a:srgbClr val=\"C0392B\"/></a:accent4><a:accent5><a:srgbClr val=\"8E5BB5\"/></a:accent5><a:accent6><a:srgbClr val=\"5F6B73\"/></a:accent6><a:hlink><a:srgbClr val=\"{accent}\"/></a:hlink><a:folHlink><a:srgbClr val=\"5F6B73\"/></a:folHlink></a:clrScheme><a:fontScheme name=\"HQ\"><a:majorFont><a:latin typeface=\"{font}\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:majorFont><a:minorFont><a:latin typeface=\"{font}\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:minorFont></a:fontScheme><a:fmtScheme name=\"Plain\">{fill}{line}{effect}{bg}</a:fmtScheme></a:themeElements></a:theme>"
    )
}

/// The deck as the bytes of a `.pptx` file.
pub fn render_pptx(
    deck: &Deck,
    load: PictureLoader<'_>,
) -> Result<(Vec<u8>, PptxReport), PptxError> {
    let brand = deck.brand.clone();
    let branded_font = brand.as_ref().is_some_and(|b| b.font.is_some());
    let mut media = Media {
        load,
        files: Vec::new(),
        by_src: HashMap::new(),
        report: PptxReport::default(),
        style: Style {
            accent: deck.accent_color(),
            band: deck.band_color(),
            char_emu: if branded_font {
                BRAND_CHAR_EMU
            } else {
                CHAR_EMU_PER_SIZE
            },
            brand: brand.clone(),
        },
    };
    let master_logo = brand
        .as_ref()
        .and_then(|b| media.logo(b.logo.as_ref()))
        .map(|n| format!("../media/image{}.png", n + 1));
    let mut parts: Vec<(String, String)> = Vec::new();
    let n = deck.cards.len() + 1;
    let slide_overrides: String = (1..=n)
        .map(|i| format!("<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"))
        .collect();
    parts.push((
        "[Content_Types].xml".into(),
        format!("{XML}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/><Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/><Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/><Override PartName=\"/ppt/slideLayouts/slideLayout2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/><Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/><Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/><Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>{slide_overrides}</Types>"),
    ));
    parts.push((
        "_rels/.rels".into(),
        format!("{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"ppt/presentation.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/><Relationship Id=\"rId3\" Type=\"{REL}/extended-properties\" Target=\"docProps/app.xml\"/></Relationships>"),
    ));
    parts.push((
        "docProps/core.xml".into(),
        format!("{XML}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title></cp:coreProperties>", esc(&deck.title)),
    ));
    parts.push((
        "docProps/app.xml".into(),
        format!("{XML}<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Application>HQ Suite</Application><Slides>{n}</Slides></Properties>"),
    ));
    let slide_ids: String = (1..=n)
        .map(|i| format!("<p:sldId id=\"{}\" r:id=\"rId{}\"/>", 255 + i, i + 1))
        .collect();
    parts.push((
        "ppt/presentation.xml".into(),
        format!("{XML}<p:presentation xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\" saveSubsetFonts=\"1\"><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst><p:sldIdLst>{slide_ids}</p:sldIdLst><p:sldSz cx=\"{SLIDE_W}\" cy=\"{SLIDE_H}\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/><p:defaultTextStyle>{PLAIN_TEXT}</p:defaultTextStyle></p:presentation>"),
    ));
    let mut pres_rels: Vec<(String, &str, String)> = vec![(
        "rId1".into(),
        "slideMaster",
        "slideMasters/slideMaster1.xml".into(),
    )];
    for i in 1..=n {
        pres_rels.push((
            format!("rId{}", i + 1),
            "slide",
            format!("slides/slide{i}.xml"),
        ));
    }
    pres_rels.push((format!("rId{}", n + 2), "theme", "theme/theme1.xml".into()));
    let has_notes = deck.cards.iter().any(|c| !c.notes.is_empty());
    if has_notes {
        pres_rels.push((
            format!("rId{}", n + 3),
            "notesMaster",
            "notesMasters/notesMaster1.xml".into(),
        ));
    }
    let borrowed: Vec<(&str, &str, &str)> = pres_rels
        .iter()
        .map(|(a, b, c)| (a.as_str(), *b, c.as_str()))
        .collect();
    parts.push(("ppt/_rels/presentation.xml.rels".into(), rels(&borrowed)));
    parts.push((
        "ppt/slideMasters/slideMaster1.xml".into(),
        master_part(&media.style, master_logo.as_ref().map(|_| 4)),
    ));
    let mut master_rels = vec![
        ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
        ("rId2", "slideLayout", "../slideLayouts/slideLayout2.xml"),
        ("rId3", "theme", "../theme/theme1.xml"),
    ];
    if let Some(target) = &master_logo {
        master_rels.push(("rId4", "image", target.as_str()));
    }
    parts.push((
        "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
        rels(&master_rels),
    ));
    parts.push((
        "ppt/slideLayouts/slideLayout1.xml".into(),
        layout_part("Title and Content", "obj", 1),
    ));
    parts.push((
        "ppt/slideLayouts/slideLayout2.xml".into(),
        layout_part("Two Content", "twoObj", 2),
    ));
    for i in 1..=2 {
        parts.push((
            format!("ppt/slideLayouts/_rels/slideLayout{i}.xml.rels"),
            rels(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]),
        ));
    }
    parts.push(("ppt/theme/theme1.xml".into(), theme_part(&media.style)));
    let plain = deck.look.background.is_none() && deck.look.color.is_none();
    let (opening, opening_media) = match brand.as_ref().filter(|_| plain) {
        Some(brand) => brand_opening(deck, brand, &mut media),
        None => (title_slide(deck, &media.style), Vec::new()),
    };
    parts.push(("ppt/slides/slide1.xml".into(), opening));
    let logo_target = opening_media
        .first()
        .map(|n| format!("../media/image{}.png", n + 1));
    let mut opening_rels = vec![("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")];
    if let Some(target) = &logo_target {
        opening_rels.push(("rId2", "image", target.as_str()));
    }
    parts.push((
        "ppt/slides/_rels/slide1.xml.rels".into(),
        rels(&opening_rels),
    ));
    let mut notes_slides: Vec<usize> = Vec::new();
    for (i, card) in deck.cards.iter().enumerate() {
        let slide = i + 2;
        let layout = if card.layout == Layout::TwoColumn {
            2
        } else {
            1
        };
        let (xml, used) = card_slide(card, &mut media);
        parts.push((format!("ppt/slides/slide{slide}.xml"), xml));
        let layout_target = format!("../slideLayouts/slideLayout{layout}.xml");
        let notes_target = format!("../notesSlides/notesSlide{slide}.xml");
        let notes_id = format!("rId{}", used.len() + 2);
        let image_ids: Vec<String> = (0..used.len()).map(|k| format!("rId{}", k + 2)).collect();
        let image_targets: Vec<String> = used
            .iter()
            .map(|n| format!("../media/image{}.png", n + 1))
            .collect();
        let mut entries: Vec<(&str, &str, &str)> =
            vec![("rId1", "slideLayout", layout_target.as_str())];
        for (id, target) in image_ids.iter().zip(&image_targets) {
            entries.push((id.as_str(), "image", target.as_str()));
        }
        if !card.notes.is_empty() {
            entries.push((notes_id.as_str(), "notesSlide", notes_target.as_str()));
            parts.push((
                format!("ppt/notesSlides/notesSlide{slide}.xml"),
                notes_slide(&card.notes),
            ));
            parts.push((
                format!("ppt/notesSlides/_rels/notesSlide{slide}.xml.rels"),
                rels(&[
                    ("rId1", "notesMaster", "../notesMasters/notesMaster1.xml"),
                    ("rId2", "slide", &format!("../slides/slide{slide}.xml")),
                ]),
            ));
            notes_slides.push(slide);
        }
        parts.push((
            format!("ppt/slides/_rels/slide{slide}.xml.rels"),
            rels(&entries),
        ));
    }
    if has_notes {
        parts.push((
            "ppt/notesMasters/notesMaster1.xml".into(),
            notes_master_part(),
        ));
        parts.push((
            "ppt/notesMasters/_rels/notesMaster1.xml.rels".into(),
            rels(&[("rId1", "theme", "../theme/theme2.xml")]),
        ));
        parts.push(("ppt/theme/theme2.xml".into(), theme_part(&media.style)));
        let overrides: String = notes_slides
            .iter()
            .map(|n| format!("<Override PartName=\"/ppt/notesSlides/notesSlide{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml\"/>"))
            .collect();
        let extra = format!(
            "<Override PartName=\"/ppt/notesMasters/notesMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml\"/><Override PartName=\"/ppt/theme/theme2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>{overrides}"
        );
        for (name, xml) in parts.iter_mut() {
            if name == "[Content_Types].xml" {
                *xml = xml.replace("</Types>", &format!("{extra}</Types>"));
            } else if name == "ppt/presentation.xml" {
                *xml = xml.replace(
                    "</p:sldMasterIdLst>",
                    &format!("</p:sldMasterIdLst><p:notesMasterIdLst><p:notesMasterId r:id=\"rId{}\"/></p:notesMasterIdLst>", n + 3),
                );
            }
        }
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, xml) in parts {
        zip.start_file(name, options)
            .map_err(|e| PptxError::Write(e.to_string()))?;
        zip.write_all(xml.as_bytes())
            .map_err(|e| PptxError::Write(e.to_string()))?;
    }
    for (n, pic) in media.files.iter().enumerate() {
        zip.start_file(format!("ppt/media/image{}.png", n + 1), options)
            .map_err(|e| PptxError::Write(e.to_string()))?;
        zip.write_all(&pic.png)
            .map_err(|e| PptxError::Write(e.to_string()))?;
    }
    let bytes = zip
        .finish()
        .map(Cursor::into_inner)
        .map_err(|e| PptxError::Write(e.to_string()))?;
    Ok((bytes, media.report))
}

/// One notes page: a placeholder for the slide's picture and one for the notes text.
fn notes_slide(paragraphs: &[String]) -> String {
    let body: String = paragraphs
        .iter()
        .map(|t| {
            format!(
                "<a:p><a:r><a:rPr lang=\"en-US\" dirty=\"0\"/><a:t>{}</a:t></a:r></a:p>",
                esc(t)
            )
        })
        .collect();
    format!(
        "{XML}<p:notes xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide Image Placeholder 1\"/><p:cNvSpPr><a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"sldImg\"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp><p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes Placeholder 2\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{body}</p:txBody></p:sp></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"
    )
}

fn notes_master_part() -> String {
    format!(
        "{XML}<p:notesMaster xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\"><p:cSld><p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide Image Placeholder 1\"/><p:cNvSpPr><a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"sldImg\" idx=\"2\"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"685800\" y=\"1143000\"/><a:ext cx=\"5486400\" cy=\"3086100\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/><a:ln w=\"12700\"><a:solidFill><a:prstClr val=\"black\"/></a:solidFill></a:ln></p:spPr></p:sp><p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes Placeholder 2\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"body\" sz=\"quarter\" idx=\"3\"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"685800\" y=\"4400550\"/><a:ext cx=\"5486400\" cy=\"3600450\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr vert=\"horz\" lIns=\"91440\" tIns=\"45720\" rIns=\"91440\" bIns=\"45720\" rtlCol=\"0\"/><a:lstStyle/><a:p><a:pPr lvl=\"0\"/><a:r><a:rPr lang=\"en-US\"/><a:t>Notes</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld><p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/><p:notesStyle><a:lvl1pPr marL=\"0\" algn=\"l\" defTabSz=\"914400\" rtl=\"0\" eaLnBrk=\"1\" latinLnBrk=\"0\" hangingPunct=\"1\"><a:defRPr sz=\"1200\" kern=\"1200\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mn-lt\"/><a:ea typeface=\"+mn-ea\"/><a:cs typeface=\"+mn-cs\"/></a:defRPr></a:lvl1pPr></p:notesStyle></p:notesMaster>"
    )
}

#[cfg(test)]
mod title_tests {
    use super::*;

    #[test]
    fn a_long_title_beside_a_logo_is_written_smaller_and_a_short_one_is_not() {
        let sizes = [TITLE_SIZE, 2800, 2400, 2000, 1800];
        let size = |t: &str| title_size(t, (0, 0, 8_600_000, 1_143_000), &sizes);
        assert_eq!(size("What it costs"), TITLE_SIZE);
        let two_lines = "Most people find work in the last month of the programme and just after";
        assert!(
            (2000..=2800).contains(&size(two_lines)),
            "{}",
            size(two_lines)
        );
        assert_eq!(
            size(&"word ".repeat(200)),
            1800,
            "the smallest, never nothing"
        );
        assert_eq!(size(""), TITLE_SIZE);
        assert_eq!(size(&"x".repeat(4000)), 1800, "one endless word");
    }
}
