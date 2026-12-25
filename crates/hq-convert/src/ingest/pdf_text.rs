//! The text layer of a PDF as headings, paragraphs and lists.
//!
//! `hayro` (the reader Typst uses for the PDFs HQ writes) runs each page and hands over every
//! letter with its place, size and width. Letters on one baseline make a line, lines at an even
//! distance make a paragraph, and lines larger than the body text make a heading. The order is the
//! file's own, which keeps the columns of a page apart. A PDF comes from outside: nothing here
//! trusts a number in it, and what `hayro` cannot read it leaves out rather than stopping.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use hayro_interpret::font::{Glyph, GlyphRun};
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, TransformExt, interpret_page,
};
use kurbo::{Affine, BezPath, Point, Rect, Vec2};

use super::ir::{Block, Inline, ListItem, Parsed};
use super::pdf_layout::{Layout, bullet_text, from_layout_text};
use super::pdf_limits;
use super::report::LossKind;
use crate::types::ConvertError;

/// Most letters taken from one file, a few thousand full pages.
const MAX_LETTERS: usize = 10_000_000;
/// Letters larger than this, in points, are damage and not text: ten metres.
const MAX_SIZE: f64 = 30_000.0;
/// A gap wider than this share of the letter size is a space between words.
const WORD_GAP: f64 = 0.17;
/// A gap wider than this many letter sizes may set a new column: more than a space, though a
/// justified line can have a few.
const COLUMN_GAP: f64 = 0.6;
/// A gap wider than this many letter sizes does.
const SURE_COLUMN_GAP: f64 = 1.0;
/// Rows of a table this many letter sizes apart, or more, are two tables.
const MAX_ROW_STEP: f64 = 3.0;
/// Positions past this, in points, are damage too.
const MAX_PLACE: f64 = 1e7;
/// Most columns of the grid that tables are found on.
const MAX_GRID: usize = 400;
/// Lines this many letter sizes apart, or more, never belong to one paragraph.
const MAX_LEADING: f64 = 2.2;
/// A paragraph longer than this is not a heading, whatever its size.
const MAX_HEADING_CHARS: usize = 160;

/// Most work one file may ask for, in bytes of drawing to run.
const MAX_WORK: u64 = 150_000_000;

/// Reads the text of a PDF. `Err` when there is none, or none that maps to real letters.
pub fn read(bytes: &Arc<Vec<u8>>) -> Result<Parsed, ConvertError> {
    if !pdf_limits::is_sound(bytes) {
        return Err(ConvertError::InboundFailed(
            "this PDF is damaged: it nests or unpacks without end".into(),
        ));
    }
    let pdf = Pdf::new(bytes.clone()).map_err(|e| match e {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
            ConvertError::Encrypted("this PDF needs a password".into())
        }
        _ => ConvertError::InboundFailed("this PDF is damaged and cannot be opened".into()),
    })?;
    if !pdf_limits::has_sound_fonts(&pdf) {
        return Err(ConvertError::InboundFailed(
            "this PDF is damaged: a font in it has no end".into(),
        ));
    }
    let cache = InterpreterCache::new();
    let mut taken = Letters::default();
    let mut pages = Vec::new();
    let (mut work, mut left) = (pdf_limits::Work::default(), MAX_WORK);
    for page in pdf.pages().iter() {
        // A page that never ends is left out, and the others are still read.
        match work.of_page(page, left) {
            Some(more) => left -= more,
            None => continue,
        }
        let (width, height) = page.render_dimensions();
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
            &cache,
            pdf.xref(),
            InterpreterSettings::default(),
        );
        interpret_page(page, &mut context, &mut taken);
        pages.push(taken.end_page());
        if taken.count >= MAX_LETTERS {
            break;
        }
    }
    if taken.count == 0 || taken.unknown > taken.count {
        return Err(ConvertError::InboundFailed(
            "this PDF holds no text that can be read".into(),
        ));
    }
    let mut parsed = Parsed {
        blocks: blocks(&pages),
        ..Default::default()
    };
    let missing = pdf.pages().len() - pages.len();
    if missing > 0 {
        let many = if missing == 1 {
            "page was"
        } else {
            "pages were"
        };
        let why = format!("{missing} {many} left out: too much to read");
        parsed.losses.note(LossKind::Truncated, why);
    }
    Ok(parsed)
}

/// One run of words on a page, where it is in points from the top left of the page as shown.
pub(crate) struct Placed {
    pub text: String,
    pub left: f64,
    pub right: f64,
    /// Down to the line the letters stand on.
    pub baseline: f64,
}

/// The level text of each page with its place, for a form that has to be written on. A page that
/// asks for too much drawing comes back empty. Call only on bytes [`pdf_limits::is_sound`] passed.
pub(crate) fn places(pdf: &Pdf, pages: usize) -> Vec<Vec<Placed>> {
    let cache = InterpreterCache::new();
    let mut taken = Letters::default();
    let (mut work, mut left) = (pdf_limits::Work::default(), MAX_WORK);
    let mut out = Vec::new();
    for page in pdf.pages().iter().take(pages) {
        let Some(more) = work.of_page(page, left) else {
            out.push(Vec::new());
            continue;
        };
        left -= more;
        let (width, height) = page.render_dimensions();
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
            &cache,
            pdf.xref(),
            InterpreterSettings::default(),
        );
        interpret_page(page, &mut context, &mut taken);
        let lines = taken.end_page().into_iter().filter(|l| l.along.x > 0.99);
        out.push(
            lines
                .map(|l| Placed {
                    text: l.text,
                    left: l.left,
                    right: l.right,
                    baseline: l.down,
                })
                .collect(),
        );
        if taken.count >= MAX_LETTERS {
            break;
        }
    }
    out
}

/// Lines as plain text whose columns line up, as `pdftotext -layout` writes it, so that tables are
/// found the way they are with that installed.
fn on_a_grid(page: &[Line]) -> String {
    let mut lines: Vec<&Line> = page.iter().filter(|l| l.along.x > 0.99).collect();
    lines.sort_by(|a, b| a.down.total_cmp(&b.down));
    let mut widths: Vec<f64> = lines.iter().map(|l| l.letter_width()).collect();
    widths.sort_unstable_by(f64::total_cmp);
    let Some(unit) = widths.get(widths.len() / 2).filter(|w| w.is_normal()) else {
        return String::new();
    };
    // A step larger than nearly all others sets a blank line, which ends a table.
    let mut steps: Vec<f64> = lines
        .windows(2)
        .map(|w| (w[1].down - w[0].down) / w[1].size)
        .filter(|step| *step >= 0.4)
        .collect();
    steps.sort_unstable_by(f64::total_cmp);
    let step = steps
        .get(steps.len() * 3 / 4)
        .copied()
        .unwrap_or(MAX_LEADING);
    let mut out = String::new();
    let mut rest = lines.as_slice();
    let mut above: Option<f64> = None;
    while let Some(first) = rest.first() {
        let same = rest
            .iter()
            .take_while(|l| l.down - first.down < 0.4 * first.size);
        let (row, after) = rest.split_at(same.count().max(1));
        rest = after;
        if above.is_some_and(|down| first.down - down > 1.2 * step * first.size) {
            out.push('\n');
        }
        above = Some(first.down);
        let mut row = row.to_vec();
        row.sort_by(|a, b| a.left.total_cmp(&b.left));
        let mut column = 0usize;
        for (i, part) in row.iter().enumerate() {
            let at = (part.left / unit).round().clamp(0.0, MAX_GRID as f64) as usize;
            let pad = match i {
                0 => at,
                // A list mark keeps its text; anything else further on is another column.
                1 if row[0].is_mark() => 1,
                _ => at.saturating_sub(column).max(2),
            };
            out.extend(std::iter::repeat_n(' ', pad));
            out.push_str(&part.text);
            column += pad + part.text.chars().count();
        }
        out.push('\n');
    }
    out
}

/// Letters on one baseline.
#[derive(Debug, Clone, Default)]
struct Line {
    text: String,
    /// Where the line starts and ends along its baseline, and how far down the page it is.
    left: f64,
    right: f64,
    down: f64,
    /// The size most of its letters have.
    size: f64,
    /// Which way the text runs, so that a sideways note does not mix with the rest.
    along: Vec2,
    /// Whether it is several columns put side by side.
    row: bool,
}

impl Line {
    /// Whether this part starts after the other one, on the same baseline.
    fn beside(&self, before: &Line) -> bool {
        (self.down - before.down).abs() < 0.4 * self.size.max(before.size)
            && self.left >= before.right
            && self.along.dot(before.along) > 0.99
    }

    /// A list mark or a number such as "12.", with its text set apart from it.
    fn is_mark(&self) -> bool {
        let text = self.text.trim();
        let number = text.strip_suffix(['.', ')']).unwrap_or_default();
        (1..=3).contains(&number.len()) || bullet_text(&format!("{text} x")) == Some("x")
    }

    fn letter_width(&self) -> f64 {
        (self.right - self.left) / self.text.chars().count().max(1) as f64
    }
}

/// Takes the letters of one page after another.
#[derive(Default)]
struct Letters {
    lines: Vec<Line>,
    /// Letters already drawn on this page, their size and where, counted in steps that go with the
    /// size: bold is sometimes the same text drawn twice.
    drawn: HashSet<(char, i64, i64, i64)>,
    count: usize,
    /// Letters the file gives no meaning for.
    unknown: usize,
}

impl Letters {
    fn end_page(&mut self) -> Vec<Line> {
        self.drawn.clear();
        let mut lines = std::mem::take(&mut self.lines);
        for line in &mut lines {
            line.text.truncate(line.text.trim_end().len());
        }
        lines.retain(|l| !l.text.trim().is_empty());
        lines
    }

    fn add(&mut self, text: &str, at: Point, along: Vec2, size: f64, width: f64) {
        let across = Vec2::new(-along.y, along.x);
        let (start, down) = (at.to_vec2().dot(along), at.to_vec2().dot(across));
        let Some(first) = text.chars().next() else {
            return;
        };
        // Finer than half the narrowest letter, so that the two in "will" stay two.
        let cell = |v: f64| (v * 16.0 / size).round() as i64;
        if !first.is_whitespace() {
            let spot = (cell(start), cell(down));
            if (-1..=1).any(|by| {
                self.drawn
                    .contains(&(first, tenth(size), spot.0 + by, spot.1))
            }) {
                return;
            }
            self.drawn.insert((first, tenth(size), spot.0, spot.1));
        }
        if let Some(line) = self.lines.last_mut() {
            let gap = start - line.right;
            let reach = size.max(line.size);
            if (down - line.down).abs() < 0.4 * reach
                && (-0.5 * reach..COLUMN_GAP * reach).contains(&gap)
                && along.dot(line.along) > 0.99
            {
                if gap > WORD_GAP * reach && !line.text.ends_with(' ') && first != ' ' {
                    line.text.push(' ');
                }
                line.text.push_str(text);
                line.right = line.right.max(start + width);
                // A raised figure or a small mark does not move the line.
                if size > line.size {
                    (line.size, line.down) = (size, down);
                }
                return;
            }
        }
        self.lines.push(Line {
            text: text.to_string(),
            left: start,
            right: start + width,
            down,
            size,
            along,
            row: false,
        });
    }
}

impl Letters {
    fn take(&mut self, glyph: &Glyph<'_>, place: Affine) {
        if self.count >= MAX_LETTERS {
            return;
        }
        self.count += 1;
        let text = match glyph.as_unicode() {
            Some(BfString::Char(c)) => clean(&c.to_string()),
            Some(BfString::String(s)) => clean(&s),
            None => String::new(),
        };
        if text.is_empty() {
            self.unknown += 1;
            return;
        }
        // Glyphs are drawn in thousandths of the letter size.
        let [a, b, c, d, x, y] = place.as_coeffs();
        let along = Vec2::new(a, b);
        let (per_unit, size) = (along.hypot(), Vec2::new(c, d).hypot() * 1000.0);
        let at = Point::new(x, y);
        if !(at.to_vec2().hypot() < MAX_PLACE
            && per_unit.is_normal()
            && (0.01..=MAX_SIZE).contains(&size))
        {
            return;
        }
        let width = match glyph {
            Glyph::Outline(g) => g.advance_width().map(f64::from),
            Glyph::Type3(_) => None,
        };
        let width = width.filter(|w| w.is_finite()).unwrap_or(500.0) * per_unit;
        self.add(&text, at, along / per_unit, size, width);
    }
}

impl Device<'_> for Letters {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, '_>, props: DrawProps<'_>, _: &DrawMode) {
        for glyph in run.glyphs() {
            self.take(glyph, props.transform * glyph.transform());
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'_>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'_>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_image(&mut self, _: Image<'_, '_>, _: ImageDrawProps<'_>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// The letters a glyph stands for, with joined letters taken apart and what has no meaning left out.
fn clean(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
            '\u{A0}' | '\t' | '\n' | '\r' => out.push(' '),
            '\u{FFFD}' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Sizes a tenth of a point apart are the same size.
fn tenth(size: f64) -> i64 {
    (size * 10.0).round() as i64
}

/// Puts the parts of a line back side by side: a list mark and its text, or the cells of a row.
fn side_by_side(page: &[Line]) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for part in page {
        match out.last_mut() {
            Some(line) if part.beside(line) => {
                line.row |= !line.is_mark() && part.left - line.right > SURE_COLUMN_GAP * part.size;
                line.text.push(' ');
                line.text.push_str(part.text.trim_start());
                line.right = part.right;
            }
            _ => out.push(part.clone()),
        }
    }
    out
}

/// Stretches of a page that can hold one table: each part of a line stays near the one before it. A
/// new column of text starts far back up the page, and so begins another stretch.
fn stretches(page: &[Line]) -> Vec<&[Line]> {
    page.chunk_by(|a, b| {
        let size = a.size.max(b.size);
        (-5.0 * size..MAX_ROW_STEP * size).contains(&(b.down - a.down))
            && (a.size - b.size).abs() < 0.1 * size
    })
    .collect()
}

fn blocks(pages: &[Vec<Line>]) -> Vec<Block> {
    let mut letters: BTreeMap<i64, usize> = BTreeMap::new();
    for line in pages.iter().flatten() {
        *letters.entry(tenth(line.size)).or_default() += line.text.len();
    }
    let body = letters.iter().max_by_key(|(_, n)| **n).map_or(0, |b| *b.0);

    let mut out = Vec::new();
    let mut prose: Vec<Vec<Line>> = Vec::new();
    // The heading sizes are ranked over the whole file, so its text is gathered first.
    let mut parts: Vec<Part> = Vec::new();
    let mut open: Option<OpenTable> = None;
    for (number, page) in pages.iter().enumerate() {
        for lines in stretches(page) {
            let columns = lines
                .windows(2)
                .any(|w| w[1].beside(&w[0]) && !w[0].is_mark());
            let grid = if columns {
                on_a_grid(lines)
            } else {
                String::new()
            };
            let mut layout = from_layout_text(&grid);
            if let Some(table) = open.as_mut().filter(|t| columns && t.page + 1 == number)
                && let Some(Part::Tables(blocks)) = parts.get_mut(table.part)
                && let Some(Block::Table(before)) = blocks.last_mut()
                && let Some(more) = table.goes_on(&grid, &mut layout)
            {
                before.rows.extend(more);
                table.page = number;
                if !layout.blocks.is_empty() {
                    parts.push(Part::Tables(layout.blocks));
                }
                continue;
            }
            if layout.tables == 0 {
                parts.push(Part::Text(prose.len()));
                prose.push(side_by_side(lines));
                continue;
            }
            open = match layout.blocks.last() {
                Some(Block::Table(table)) => Some(OpenTable {
                    part: parts.len(),
                    page: number,
                    header: table.rows.first().cloned().unwrap_or_default(),
                    rows: table.rows.len(),
                    blocks: layout.blocks.len(),
                    grid,
                }),
                _ => None,
            };
            parts.push(Part::Tables(layout.blocks));
        }
    }
    let leading = usual_leading(&prose, body);
    let paragraphs: Vec<Vec<Vec<&Line>>> = prose.iter().map(|p| split(p, leading)).collect();
    // The largest heading size in the file is the first level, and so on.
    let mut sizes: Vec<i64> = paragraphs
        .iter()
        .flatten()
        .filter(|p| is_heading(p, body))
        .map(|p| tenth(p[0].size))
        .collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    sizes.dedup();

    for part in parts {
        match part {
            Part::Tables(blocks) => out.extend(blocks),
            Part::Text(at) => {
                for lines in &paragraphs[at] {
                    if is_heading(lines, body) {
                        let level = sizes.iter().position(|s| *s == tenth(lines[0].size));
                        let level = level.map_or(4, |at| at.min(3) as u8 + 1);
                        let text: Vec<&str> = lines.iter().map(|l| l.text.trim()).collect();
                        out.push(Block::Heading(level, vec![Inline::text(text.join(" "))]));
                    } else {
                        paragraph(lines, &mut out);
                    }
                }
            }
        }
    }
    out
}

/// A piece of the file in its order: tables with what stands between them, or the place of a text.
enum Part {
    Tables(Vec<Block>),
    Text(usize),
}

/// The latest table, which the next page may carry on.
struct OpenTable {
    /// Its place among the parts, where it is the last block.
    part: usize,
    /// The last page it is on.
    page: usize,
    header: Vec<Vec<Inline>>,
    /// The first page of it as text, with how many rows and blocks that gives.
    grid: String,
    rows: usize,
    blocks: usize,
}

impl OpenTable {
    /// The rows that `grid`, from the next page, adds to this table. They are taken out of
    /// `layout`, which is that page read on its own.
    fn goes_on(&self, grid: &str, layout: &mut Layout) -> Option<Vec<Vec<Vec<Inline>>>> {
        // The same header again.
        if let Some(Block::Table(new)) = layout.blocks.first_mut()
            && new.rows.first() == Some(&self.header)
        {
            let rows = new.rows.drain(1..).collect();
            layout.blocks.remove(0);
            return Some(rows);
        }
        let mut both = from_layout_text(&[&self.grid, grid].join("\u{c}")).blocks;
        match both.pop() {
            Some(Block::Table(all)) if both.len() + 1 == self.blocks => {
                let more = all.rows.get(self.rows..).filter(|more| !more.is_empty())?;
                layout.blocks.clear();
                Some(more.to_vec())
            }
            _ => None,
        }
    }
}

/// Whether a paragraph is short, larger than the body of the text and not a list.
fn is_heading(lines: &[&Line], body: i64) -> bool {
    bullet_text(lines[0].text.trim()).is_none()
        && lines
            .iter()
            .all(|l| !l.row && tenth(l.size) * 100 > body * 115)
        && lines.iter().map(|l| l.text.len()).sum::<usize>() <= MAX_HEADING_CHARS
        && lines.iter().any(|l| l.text.contains(char::is_alphabetic))
}

/// How far apart the lines of a paragraph of body text usually are, in letter sizes.
fn usual_leading(pages: &[Vec<Line>], body: i64) -> f64 {
    let mut steps: Vec<f64> = pages
        .iter()
        .flat_map(|p| p.windows(2))
        .filter(|w| tenth(w[0].size) == body && tenth(w[1].size) == body)
        .map(|w| (w[1].down - w[0].down) / w[1].size)
        .filter(|step| (0.8..MAX_LEADING).contains(step))
        .collect();
    steps.sort_unstable_by(f64::total_cmp);
    // The lower part of the range: steps between paragraphs are larger, never smaller.
    steps.get(steps.len() / 3).copied().unwrap_or(1.3)
}

/// The lines of a page in paragraphs.
fn split(page: &[Line], leading: f64) -> Vec<Vec<&Line>> {
    let mut out: Vec<Vec<&Line>> = Vec::new();
    for line in page {
        let follows = out.last().and_then(|p| p.last()).is_some_and(|before| {
            let size = before.size.max(line.size);
            let step = (line.down - before.down) / size;
            step > 0.0
                && step < (leading * 1.2).min(MAX_LEADING)
                && (before.size - line.size).abs() < 0.1 * size
                && line.along.dot(before.along) > 0.99
                && line.left < before.right
                && before.left < line.right
        });
        match out.last_mut() {
            Some(paragraph) if follows => paragraph.push(line),
            _ => out.push(vec![line]),
        }
    }
    out
}

/// One paragraph of text, or the list its lines make.
fn paragraph(lines: &[&Line], out: &mut Vec<Block>) {
    let edge = lines.iter().map(|l| l.right).fold(f64::MIN, f64::max);
    let mut text: Vec<Inline> = Vec::new();
    let mut items: Vec<ListItem> = Vec::new();
    let mut row = String::new();
    let mut before: Option<&Line> = None;
    for line in lines {
        let shown = line.text.trim();
        let bullet = bullet_text(shown).map(|text| (false, text));
        let number = numbered(shown);
        let item = bullet.or_else(|| {
            let (n, text) = number?;
            let next = n == items.len() + 1 && items.iter().all(|i| i.ordered);
            next.then_some((true, text))
        });
        // Where the first word would have fitted on the line above, the break was meant.
        let meant = before.is_some_and(|b| {
            let word = shown.split(' ').next().unwrap_or_default().chars().count();
            b.row || line.row || b.right + (word + 1) as f64 * line.letter_width() < edge
        });
        if let Some((ordered, item)) = item {
            finish(&mut row, &mut text, &mut items);
            items.push(ListItem {
                level: 0,
                ordered,
                content: vec![],
            });
            row = item.to_string();
        } else if (meant || number.is_some()) && items.is_empty() && before.is_some() {
            text.push(Inline::text(std::mem::take(&mut row)));
            text.push(Inline::Break);
            row = shown.to_string();
        } else {
            join(&mut row, shown);
        }
        before = Some(line);
    }
    finish(&mut row, &mut text, &mut items);
    if !text.is_empty() {
        out.push(Block::Para(text));
    }
    if !items.is_empty() {
        out.push(Block::List(items));
    }
}

/// The number and the text of a line such as "3. Plant" or "3) Plant".
fn numbered(line: &str) -> Option<(usize, &str)> {
    let (n, text) = line.split_once(['.', ')'])?;
    let number = n.len() <= 3 && n.bytes().all(|b| b.is_ascii_digit());
    let text = text.strip_prefix(' ')?.trim_start();
    Some((n.parse().ok().filter(|_| number)?, text)).filter(|(_, t)| !t.is_empty())
}

/// Puts the text gathered so far where it belongs: in the last list item, or before the list.
fn finish(row: &mut String, text: &mut Vec<Inline>, items: &mut [ListItem]) {
    let row = std::mem::take(row);
    if row.is_empty() {
        return;
    }
    match items.last_mut() {
        Some(item) => item.content.push(Inline::text(row)),
        None => text.push(Inline::text(row)),
    }
}

/// Adds the next line of a paragraph, putting back together a word split at the line's end.
fn join(row: &mut String, next: &str) {
    let split_word = row.strip_suffix(['-', '\u{AD}']).is_some_and(|word| {
        word.ends_with(char::is_lowercase) && next.starts_with(char::is_lowercase)
    });
    if split_word {
        row.pop();
    } else if !row.is_empty() {
        row.push(' ');
    }
    row.push_str(next);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::ir::render;

    /// A PDF of these objects, the first being the catalog. The reader finds them without a table
    /// of places, as it does in a damaged file.
    fn file(objects: &[String]) -> Arc<Vec<u8>> {
        let mut out = String::from("%PDF-1.5\n");
        for (i, object) in objects.iter().enumerate() {
            out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
        }
        out += "trailer<</Root 1 0 R>>\n%%EOF";
        Arc::new(out.into_bytes())
    }

    fn stream(dict: &str, body: &str) -> String {
        format!("<<{dict}/Length {}>>stream\n{body}\nendstream", body.len())
    }

    /// Pages with these drawings, plus objects numbered from 4, which the pages find as /X.
    fn pages(contents: &[&str], more: &[String]) -> Arc<Vec<u8>> {
        let first = 4 + more.len();
        let kids: String = (0..contents.len())
            .map(|i| format!("{} 0 R ", first + 2 * i))
            .collect();
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            format!("<</Type/Pages/Kids[{kids}]/Count {}>>", contents.len()),
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_string(),
        ];
        objects.extend_from_slice(more);
        for (i, content) in contents.iter().enumerate() {
            objects.push(format!(
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 600 800]/Contents {} 0 R\
                 /Resources<</Font<</F 3 0 R>>/XObject<</X 4 0 R>>>>>>",
                first + 2 * i + 1
            ));
            objects.push(stream("", content));
        }
        file(&objects)
    }

    fn form(xobject: &str, body: &str) -> String {
        stream(
            &format!(
                "/Type/XObject/Subtype/Form/BBox[0 0 600 800]\
                 /Resources<</Font<</F 3 0 R>>/XObject<</X {xobject}>>>>"
            ),
            body,
        )
    }

    /// One line of text at a place.
    fn at(x: u32, y: u32, size: u32, text: &str) -> String {
        format!("BT /F {size} Tf {x} {y} Td ({text}) Tj ET ")
    }

    fn text_of(contents: &[&str]) -> String {
        render(read(&pages(contents, &[])).unwrap().blocks)
            .trim()
            .to_string()
    }

    #[test]
    fn headings_paragraphs_and_lists_come_out_as_such() {
        let page = [
            at(50, 700, 24, "Harvest"),
            at(50, 660, 12, "The maize came in early and the store-"),
            at(50, 645, 12, "house was full before the rain began."),
            at(50, 615, 12, "1. Weigh the bags"),
            at(50, 600, 12, "2. Write it down"),
        ]
        .concat();
        assert_eq!(
            text_of(&[&page]),
            "# Harvest\n\nThe maize came in early and the storehouse was full before the rain \
             began.\n\n1. Weigh the bags\n2. Write it down"
        );
    }

    #[test]
    fn text_drawn_twice_for_bold_is_read_once_and_double_letters_stay() {
        let bold = format!(
            "{}{}",
            at(50, 700, 12, "It will do"),
            at(50, 700, 12, "It will do")
        );
        assert_eq!(text_of(&[&bold]), "It will do");
        // At half the size, half as far along and as high, the steps count the same.
        let small = at(50, 700, 12, "It will do") + &at(25, 750, 6, "It will do");
        assert_eq!(text_of(&[&small]).matches("It will do").count(), 2);
    }

    #[test]
    fn two_columns_of_text_are_read_one_after_the_other() {
        let column = |x: u32, word: &str| -> String {
            (0..6)
                .map(|n| {
                    at(
                        x,
                        700 - 15 * n,
                        12,
                        &format!("{word} line {n} of the column"),
                    )
                })
                .collect()
        };
        let text = text_of(&[&(column(50, "left") + &column(320, "right"))]);
        let place = |words: &str| {
            text.find(words)
                .unwrap_or_else(|| panic!("{words}: {text}"))
        };
        assert!(place("left line 5") < place("right line 0"), "{text}");
        assert!(!text.contains('|'), "{text}");
    }

    #[test]
    fn a_table_that_carries_on_over_the_page_is_one_table() {
        let page = |from: u32| -> String {
            let head =
                at(50, 700, 12, "Crop") + &at(250, 700, 12, "Bags") + &at(400, 700, 12, "Paid");
            let rows = (0..4).map(|n| {
                let (y, bags) = (685 - 15 * n, from + n);
                at(50, y, 12, "Maize")
                    + &at(250, y, 12, &bags.to_string())
                    + &at(400, y, 12, &format!("{bags},500"))
            });
            head + &rows.collect::<String>()
        };
        let text = text_of(&[&page(10), &page(20)]);
        assert_eq!(text.matches("| Crop | Bags | Paid |").count(), 1, "{text}");
        assert!(
            text.contains("| Maize | 13 | 13,500 |\n| Maize | 20 | 20,500 |"),
            "{text}"
        );
    }

    #[test]
    fn one_last_row_on_the_next_page_stays_in_its_table() {
        let row = |y: u32, day: u32| {
            at(50, y, 12, &format!("{day:02}/09/2026"))
                + &at(250, y, 12, "Maize")
                + &at(400, y, 12, &format!("{day},500"))
        };
        let head = at(50, 700, 12, "Date") + &at(250, 700, 12, "Crop") + &at(400, 700, 12, "Paid");
        let first = head + &(1..6).map(|n| row(700 - 15 * n, n)).collect::<String>();
        let text = text_of(&[&first, &row(700, 6), &at(50, 700, 12, "The end.")]);
        assert!(
            text.contains("5,500 |\n| 06/09/2026 | Maize | 6,500 |\n\nThe end."),
            "{text}"
        );
    }

    #[test]
    fn a_file_that_nests_without_end_is_refused() {
        let hello = at(50, 700, 12, "hello");
        for deep in ["[", "<</A"] {
            let object = deep.repeat(60_000);
            assert!(read(&pages(&[&hello], &[object])).is_err(), "{deep}");
            assert!(
                read(&pages(&[&deep.repeat(60_000)], &[])).is_err(),
                "{deep}"
            );
        }
        // Packed, it is a few kilobytes.
        let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), Default::default());
        std::io::Write::write_all(&mut packed, "[".repeat(60_000).as_bytes()).unwrap();
        let mut bytes = b"%PDF-1.5\n4 0 obj\n<</Filter/FlateDecode>>stream\n".to_vec();
        bytes.extend(packed.finish().unwrap());
        assert!(!pdf_limits::is_sound(&bytes));
    }

    #[test]
    fn a_font_with_billions_of_letters_is_refused() {
        for widths in [
            "/W[0 4294967295 500]",
            "/W[0[500]1 1 500 2 4294967295 500]",
            "/W2[0 4294967295 500 0 0]",
        ] {
            let font = format!("<</Type/Font/Subtype/CIDFontType2{widths}>>");
            let inside = format!("<</Type/Font/Subtype/Type0/DescendantFonts[{font}]>>");
            for object in [font, inside] {
                assert!(read(&pages(&[&at(50, 700, 12, "x")], &[object])).is_err());
            }
        }
        let font = "<</Type/Font/Subtype/CIDFontType2/W[0[500 400]2 65535 500]>>".to_string();
        assert!(read(&pages(&[&at(50, 700, 12, "x")], &[font])).is_ok());
    }

    #[test]
    fn a_drawing_that_draws_itself_loses_its_page_and_not_the_others() {
        let hello = at(50, 700, 12, "hello");
        // Itself twice, and nine more that each draw the next ten times.
        let itself = vec![form("4 0 R", "/X Do /X Do")];
        let mut chain: Vec<String> = (5..14)
            .map(|next| form(&format!("{next} 0 R"), &"/X Do ".repeat(10)))
            .collect();
        chain.push(form("4 0 R", &hello));
        // The reader passes over a drawing inside itself, so nothing is missing there.
        for (forms, left_out) in [(itself, 0), (chain, 1)] {
            let read = read(&pages(&["/X Do", &at(50, 700, 12, "kept")], &forms)).unwrap();
            assert_eq!(render(read.blocks).trim(), "kept");
            assert_eq!(read.losses.into_warnings().len(), left_out);
        }
        // A letterhead drawn on each page is fine.
        let head = [form("4 0 R", &hello)];
        let read = read(&pages(&["/X Do", "/X Do"], &head)).unwrap();
        assert_eq!(render(read.blocks).matches("hello").count(), 2);
        assert!(read.losses.into_warnings().is_empty());
    }

    #[test]
    fn a_page_tree_that_lists_a_branch_again_is_read_once() {
        // Each branch lists the next one ten times: 10^30 pages if every one were followed.
        let mut objects = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string()];
        for next in 3..33 {
            let kids = format!("{next} 0 R ").repeat(10);
            objects.push(format!("<</Type/Pages/Kids[{kids}]>>"));
        }
        objects.push(
            "<</Type/Page/MediaBox[0 0 600 800]/Contents 33 0 R\
             /Resources<</Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>>>"
                .to_string(),
        );
        objects.push(stream("", &at(50, 700, 12, "hello")));
        let once = read(&file(&objects)).unwrap();
        assert_eq!(render(once.blocks).trim(), "hello");
        // One branch inside the other, a long way down, and back to the first.
        let mut deep = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string()];
        deep.extend((3..50_000).map(|next| format!("<</Type/Pages/Kids[{next} 0 R]>>")));
        deep.push("<</Type/Pages/Kids[2 0 R]>>".to_string());
        assert!(read(&file(&deep)).is_err());
    }

    #[test]
    fn a_name_is_looked_up_in_the_list_of_what_draws_it() {
        // Object 4 has no names of its own. Drawn by 5 its /X is nothing much, and drawn by 6 it
        // is ten times ten times ten and so on.
        let plain = "/Type/XObject/Subtype/Form/BBox[0 0 600 800]";
        let mut forms = vec![
            stream(plain, &"/Y Do ".repeat(10)),
            stream(
                &format!("{plain}/Resources<</XObject<</X 4 0 R/Y 7 0 R>>>>"),
                "/X Do",
            ),
            stream(
                &format!("{plain}/Resources<</XObject<</X 4 0 R/Y 8 0 R>>>>"),
                "/X Do",
            ),
            stream(plain, "q Q"),
        ];
        forms.extend((9..18).map(|next| form(&format!("{next} 0 R"), &"/X Do ".repeat(10))));
        forms.push(stream(plain, "q Q"));
        let first = 4 + forms.len();
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            format!("<</Type/Pages/Kids[{first} 0 R]>>"),
            "null".to_string(),
        ];
        objects.extend(forms);
        objects.push(format!(
            "<</Type/Page/Contents {} 0 R/Resources<</XObject<</A 5 0 R/B 6 0 R>>>>>>",
            first + 1
        ));
        objects.push(stream("", "/A Do /B Do"));
        let pdf = Pdf::new(file(&objects)).unwrap();
        let page = &pdf.pages()[0];
        assert_eq!(pdf_limits::Work::default().of_page(page, MAX_WORK), None);
    }

    #[test]
    fn a_page_with_one_endless_piece_of_text_is_left_out() {
        let long = "a".repeat(1 << 20);
        for shown in [format!("({long}a) Tj"), format!("[({long})-300(a)] TJ")] {
            let page = format!("BT /F 12 Tf {shown} ET");
            let read = read(&pages(&[&page, &at(50, 700, 12, "kept")], &[])).unwrap();
            assert_eq!(render(read.blocks).trim(), "kept");
        }
    }

    #[test]
    fn odd_numbers_do_not_stop_the_rest_from_being_read() {
        let odd = "BT /F 12 Tf 0 0 0 0 0 0 Tm (aa) Tj 1e30 0 0 1e30 1e38 1e38 Tm (abc) Tj ET ";
        assert_eq!(
            text_of(&[&(odd.to_string() + &at(50, 700, 12, "good"))]),
            "good"
        );
        assert!(text_of(&[&("q ".repeat(500) + &at(50, 700, 12, "good"))]).contains("good"));
        assert!(
            read(&pages(
                &[&("q ".repeat(20_000) + &at(50, 700, 12, "x"))],
                &[]
            ))
            .is_err()
        );
    }
}
