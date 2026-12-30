//! A native Word document from the shared model.
//!
//! No template and no external tool. Headings use real Word heading styles (so
//! the navigation pane and a table of contents work), lists use real numbering,
//! and code, quotes and callouts are single-cell shaded tables, which every
//! Word-compatible reader draws the same way.

use std::io::Cursor;
use std::path::Path;

use docx_rs as d;

use crate::assets::AssetLoader;
use crate::doc::{Align, Block, Document, Inline, ListItem, Table};
use crate::docx_brand;
use crate::error::ExportError;
use crate::layout::Layout;
use crate::theme::Theme;
use crate::util::{callout_color, capitalise};

/// Largest decoded image we will embed, in pixels.
const MAX_IMAGE_PIXELS: u64 = 40_000_000;
/// Widest an image is drawn, in pixels at 96 dpi (about 6.25 inches).
const MAX_IMAGE_WIDTH_PX: f64 = 600.0;
const EMU_PER_PX: u32 = 9525;

const MONO: &str = "Consolas";

enum Child {
    // Both boxed: docx-rs paragraphs and tables are several hundred bytes
    // each, and clippy rightly objects to a Vec of such large variants.
    P(Box<d::Paragraph>),
    T(Box<d::Table>),
    Toc(Box<d::TableOfContents>),
}

impl Child {
    fn p(paragraph: d::Paragraph) -> Self {
        Child::P(Box::new(paragraph))
    }

    fn t(table: d::Table) -> Self {
        Child::T(Box::new(table))
    }
}

#[derive(Clone, Copy, Default)]
struct Ctx {
    /// Left indent in twentieths of a point.
    indent: i32,
}

#[derive(Clone, Default)]
struct Fmt {
    bold: bool,
    italic: bool,
    strike: bool,
    mark: bool,
    code: bool,
    underline: bool,
    color: Option<String>,
    size: Option<usize>,
}

enum Piece {
    Run(Box<d::Run>),
    Link(d::Hyperlink),
}

impl Piece {
    fn run(run: d::Run) -> Self {
        Piece::Run(Box::new(run))
    }
}

struct Writer {
    accent: String,
    brand: Option<std::sync::Arc<crate::BrandLook>>,
    /// What a character of table text takes at full size.
    char_twips: f64,
    next_numbering: usize,
    abstracts: Vec<d::AbstractNumbering>,
    numberings: Vec<d::Numbering>,
    assets: AssetLoader,
    /// Space after an item of a list, in twentieths of a point.
    after_item: u32,
    /// How many boxes (quote, callout) the block being written sits inside.
    nested: usize,
}

pub fn to_docx(
    doc: &Document,
    theme: &Theme,
    asset_root: Option<&Path>,
) -> Result<Vec<u8>, ExportError> {
    let accent = theme.accent.trim_start_matches('#').to_owned();
    // A colour that is not hex digits falls back to the default rather than being sliced.
    let hex = accent.bytes().all(|b| b.is_ascii_hexdigit());
    let accent = if !hex {
        "1F4E79".to_owned()
    } else if matches!(accent.len(), 6 | 8) {
        accent[..6].to_owned()
    } else if accent.len() == 3 {
        accent.chars().flat_map(|c| [c, c]).collect()
    } else {
        "1F4E79".to_owned()
    };
    let mut w = Writer {
        accent: accent.clone(),
        brand: theme.brand.clone(),
        char_twips: theme.char_twips(CHAR_TWIPS, 10.0),
        // docx-rs always writes a default numbering definition with id 1; reusing
        // that id would give the file two definitions with the same id.
        next_numbering: 2,
        abstracts: Vec::new(),
        numberings: Vec::new(),
        assets: AssetLoader::new(asset_root),
        after_item: theme.layout.sizes().after_item,
        nested: 0,
    };

    let doc = &*crate::layout::settled(doc, theme.layout);
    let sizes = theme.layout.sizes();
    let letter = theme.layout == Layout::Letter;
    let brand = theme.brand.as_deref();
    let opening = match theme.cover {
        _ if letter => Vec::new(),
        Some(_) => docx_brand::cover(&doc.title, &theme.cover_lines(), brand),
        None => docx_brand::title(&doc.title, brand),
    };
    let mut children: Vec<Child> = opening.into_iter().map(Child::p).collect();
    if theme.toc {
        // Not a heading style, so the contents do not list themselves.
        children.push(Child::p(
            d::Paragraph::new()
                .keep_next(true)
                .line_spacing(d::LineSpacing::new().before(240).after(100))
                .add_run(
                    d::Run::new()
                        .add_text("Contents")
                        .bold()
                        .size(28)
                        .color(&accent),
                ),
        ));
        children.push(Child::Toc(Box::new(contents(&doc.blocks))));
    }
    children.extend(w.blocks(&doc.blocks, Ctx::default()));

    let font = theme.font.clone().unwrap_or_else(|| "Calibri".to_owned());
    let mut docx = d::Docx::new()
        .default_fonts(
            d::RunFonts::new()
                .ascii(&font)
                .hi_ansi(&font)
                .east_asia(&font)
                .cs(&font),
        )
        .default_size(sizes.body)
        // A little air between paragraphs and lines: 6 pt after and 1.15 line spacing in an
        // ordinary document.
        .default_line_spacing(
            d::LineSpacing::new()
                .line_rule(d::LineSpacingType::Auto)
                .line(sizes.line)
                .after(sizes.after),
        )
        .page_size(11906, 16838)
        .page_margin(docx_brand::margins(theme))
        .add_style(
            d::Style::new("Title", d::StyleType::Paragraph)
                .name("Title")
                .size(sizes.title)
                .bold()
                .color(brand.map_or(accent.as_str(), |b| b.title_color()))
                .line_spacing(d::LineSpacing::new().before(0).after(200)),
        );
    for (n, size) in sizes.headings.into_iter().enumerate() {
        let n = n + 1;
        docx = docx.add_style(
            d::Style::new(format!("Heading{n}"), d::StyleType::Paragraph)
                .name(format!("heading {n}"))
                .size(size)
                .bold()
                .color(&accent)
                .line_spacing(
                    d::LineSpacing::new()
                        .before(if n <= 2 {
                            sizes.before_heading
                        } else {
                            sizes.before_heading * 3 / 4
                        })
                        .after(sizes.after_heading),
                ),
        );
    }

    docx = docx.footer(docx_brand::footer(theme, true));
    if let Some(header) = docx_brand::header(theme) {
        docx = docx.header(header);
    }
    if letter {
        // The first page has the letterhead and no page number; a second page is an ordinary one.
        // As with a cover, these go in after the ordinary header and footer.
        let head = docx_brand::letterhead(theme)
            .or_else(|| docx_brand::header(theme))
            .unwrap_or_else(|| d::Header::new().add_paragraph(d::Paragraph::new()));
        docx = docx
            .title_pg()
            .first_header(head)
            .first_footer(docx_brand::footer(theme, false));
    } else if theme.cover.is_some() {
        // The cover carries no header and no page number. The library numbers header files with
        // the ordinary one first, so this one is added after it or the two change places.
        docx = docx
            .title_pg()
            .first_header(d::Header::new().add_paragraph(d::Paragraph::new()))
            .first_footer(d::Footer::new().add_paragraph(d::Paragraph::new()));
    }

    for child in children {
        docx = match child {
            Child::P(p) => docx.add_paragraph(*p),
            Child::T(t) => docx.add_table(*t),
            Child::Toc(t) => docx.add_table_of_contents(*t),
        };
    }
    for a in w.abstracts {
        docx = docx.add_abstract_numbering(a);
    }
    for n in w.numberings {
        docx = docx.add_numbering(n);
    }

    let mut out = Cursor::new(Vec::new());
    let mut parts = docx.build();
    parts.document = with_repeating_headers(parts.document);
    parts
        .pack(&mut out)
        .map_err(|e| ExportError::Render(e.to_string()))?;
    Ok(out.into_inner())
}

/// docx-rs cannot say "repeat this row at the top of each page", so a table's header row is given
/// this height, which nothing else uses, and [`with_repeating_headers`] turns it into that.
const HEADER_ROW_MARK: f32 = 7.0;

/// Text in a document is escaped, so the mark can only be the row property written above.
fn with_repeating_headers(document: Vec<u8>) -> Vec<u8> {
    let mark = format!(r#"<w:trHeight w:val="{HEADER_ROW_MARK}" w:hRule="atLeast" />"#);
    match String::from_utf8(document) {
        Ok(xml) => xml.replace(&mark, "<w:tblHeader />").into_bytes(),
        Err(e) => e.into_bytes(),
    }
}

impl Writer {
    fn blocks(&mut self, blocks: &[Block], ctx: Ctx) -> Vec<Child> {
        let mut out = Vec::new();
        for (at, block) in blocks.iter().enumerate() {
            self.block(block, ctx, &mut out);
            // The line that introduces a table goes to the next page with it.
            if let (Block::Paragraph(_), Some(Block::Table(t))) = (block, blocks.get(at + 1))
                && self.one_piece(t, ctx.indent)
                && let Some(Child::P(p)) = out.last_mut()
            {
                **p = (**p).clone().keep_next(true);
            }
        }
        out
    }

    /// The room a table has between the margins, less what it is indented or boxed in by.
    fn table_room(&self, indent: i32) -> usize {
        TEXT_WIDTH
            .saturating_sub(indent.max(0) as usize)
            .saturating_sub(self.nested * BOX_INSET)
            .max(2000)
    }

    fn one_piece(&self, t: &Table, indent: i32) -> bool {
        t.columns() > 0 && column_widths(t, self.table_room(indent), self.char_twips).2
    }

    fn block(&mut self, block: &Block, ctx: Ctx, out: &mut Vec<Child>) {
        match block {
            Block::Heading { level, content } => {
                let mut p = d::Paragraph::new()
                    .style(&format!("Heading{}", (*level).clamp(1, 6)))
                    .keep_next(true);
                p = self.fill(p, content, &Fmt::default());
                out.push(Child::p(p));
            }
            Block::Paragraph(content) => {
                let mut p = indented(d::Paragraph::new(), ctx.indent);
                p = self.fill(p, content, &Fmt::default());
                out.push(Child::p(p));
            }
            Block::Quote(body) => {
                self.nested += 1;
                let inner = self.blocks(body, Ctx::default());
                self.nested -= 1;
                out.push(Child::t(across(
                    boxed(&self.accent.clone(), "F7F7F7", None, inner),
                    ctx.indent,
                )));
                out.push(Child::p(spacer()));
            }
            Block::Callout { kind, title, body } => {
                let color = callout_color(kind).trim_start_matches('#').to_owned();
                let label = title.clone().unwrap_or_else(|| capitalise(kind));
                self.nested += 1;
                let inner = self.blocks(body, Ctx::default());
                self.nested -= 1;
                let label = Some((label, color.clone()));
                let table = boxed(&color, &tint(&color), label, inner);
                out.push(Child::t(across(table, ctx.indent)));
                out.push(Child::p(spacer()));
            }
            Block::List {
                ordered,
                start,
                items,
            } => self.list(*ordered, *start, items, ctx, out),
            Block::Code { text, .. } => {
                let lines: Vec<d::Paragraph> = text
                    .split('\n')
                    .map(|line| {
                        d::Paragraph::new()
                            .add_run(d::Run::new().add_text(line).fonts(mono_fonts()).size(18))
                    })
                    .collect();
                let mut cell = d::TableCell::new().shading(d::Shading::new().fill("F5F5F5"));
                for l in lines {
                    cell = cell.add_paragraph(l);
                }
                let table = d::Table::new(vec![d::TableRow::new(vec![cell])]).clear_all_border();
                out.push(Child::t(across(table, ctx.indent)));
                out.push(Child::p(spacer()));
            }
            Block::Table(t) => {
                if let Some(table) = self.table(t, ctx.indent) {
                    out.push(Child::t(table));
                    out.push(Child::p(spacer()));
                }
            }
            Block::Svg(_) => {}
            Block::Chart(c) => match self.chart_picture(c) {
                // The drawing carries its own title.
                Some(pic) => {
                    out.push(Child::p(
                        d::Paragraph::new()
                            .align(d::AlignmentType::Center)
                            .add_run(d::Run::new().add_image(pic)),
                    ));
                }
                None => {
                    for b in c.as_blocks() {
                        self.block(&b, ctx, out);
                    }
                }
            },
            Block::Rule => out.push(Child::p(
                d::Paragraph::new().align(d::AlignmentType::Center).add_run(
                    d::Run::new()
                        .add_text("\u{2500}".repeat(40))
                        .color("BBBBBB"),
                ),
            )),
        }
    }

    fn list(
        &mut self,
        ordered: bool,
        start: u64,
        items: &[ListItem],
        ctx: Ctx,
        out: &mut Vec<Child>,
    ) {
        let id = self.next_numbering;
        self.next_numbering += 1;
        let left = ctx.indent + 720;
        let (format, text) = if ordered {
            ("decimal", "%1.")
        } else {
            ("bullet", "\u{2022}")
        };
        self.abstracts.push(
            d::AbstractNumbering::new(id).add_level(
                d::Level::new(
                    0,
                    d::Start::new(start as usize),
                    d::NumberFormat::new(format),
                    d::LevelText::new(text),
                    d::LevelJc::new("left"),
                )
                .indent(
                    Some(left),
                    Some(d::SpecialIndentType::Hanging(360)),
                    None,
                    None,
                ),
            ),
        );
        self.numberings.push(d::Numbering::new(id, id));

        for (at, item) in items.iter().enumerate() {
            let mut rest: &[Block] = &item.blocks;
            let mut lead = match rest.first() {
                Some(Block::Paragraph(_)) => {
                    let Some(Block::Paragraph(content)) = rest.first() else {
                        unreachable!("matched above")
                    };
                    rest = &rest[1..];
                    let mut p = d::Paragraph::new();
                    if item.checked.is_none() {
                        p = p.numbering(d::NumberingId::new(id), d::IndentLevel::new(0));
                    } else {
                        p = indented(p, left);
                    }
                    if let Some(done) = item.checked {
                        let glyph = if done { "\u{2611} " } else { "\u{2610} " };
                        p = p.add_run(d::Run::new().add_text(glyph));
                    }
                    self.fill(p, content, &Fmt::default())
                }
                // An item that opens with something other than text still
                // needs its marker, so give it an empty first line.
                _ => d::Paragraph::new().numbering(d::NumberingId::new(id), d::IndentLevel::new(0)),
            };
            // Items sit close together, and what follows the list does not sit close to it.
            let ends_the_list = ctx.indent == 0 && at + 1 == items.len() && rest.is_empty();
            lead = lead
                .keep_lines(false)
                .line_spacing(d::LineSpacing::new().after(if ends_the_list {
                    self.after_item + 100
                } else {
                    self.after_item
                }));
            out.push(Child::p(lead));
            for block in rest {
                match block {
                    Block::List {
                        ordered,
                        start,
                        items,
                    } => self.list(
                        *ordered,
                        *start,
                        items,
                        Ctx {
                            indent: ctx.indent + 360,
                        },
                        out,
                    ),
                    other => self.block(other, Ctx { indent: left }, out),
                }
            }
        }
    }

    fn table(&mut self, t: &Table, indent: i32) -> Option<d::Table> {
        let n = t.columns();
        if n == 0 {
            return None;
        }
        let align = |i: usize| match t.aligns.get(i) {
            Some(Align::Right) => d::AlignmentType::Right,
            Some(Align::Center) => d::AlignmentType::Center,
            _ => d::AlignmentType::Left,
        };
        let (widths, size, one_piece) = column_widths(t, self.table_room(indent), self.char_twips);
        let tight = d::LineSpacing::new().before(0).after(0);
        let mut rows = Vec::new();
        let header: Vec<d::TableCell> = (0..n)
            .map(|i| {
                let fmt = Fmt {
                    bold: true,
                    color: Some("FFFFFF".to_owned()),
                    size: Some(size),
                    ..Fmt::default()
                };
                let content = t.header.get(i).map(Vec::as_slice).unwrap_or(&[]);
                // Kept with the first row under it, so a header is never left alone at the
                // foot of a page.
                let p = self.fill(
                    d::Paragraph::new()
                        .align(align(i))
                        .line_spacing(tight.clone())
                        .keep_next(true),
                    content,
                    &fmt,
                );
                d::TableCell::new()
                    .width(widths[i], d::WidthType::Dxa)
                    .vertical_align(d::VAlignType::Center)
                    .shading(d::Shading::new().fill(self.accent.clone()))
                    .add_paragraph(p)
            })
            .collect();
        rows.push(
            d::TableRow::new(header)
                .cant_split()
                .row_height(HEADER_ROW_MARK),
        );
        for (at, row) in t.rows.iter().enumerate() {
            let brand = self.brand.as_ref().filter(|_| at % 2 == 1);
            let band = brand.map(|b| b.band.clone());
            let cells: Vec<d::TableCell> = (0..n)
                .map(|i| {
                    let content = row.get(i).map(Vec::as_slice).unwrap_or(&[]);
                    let fmt = Fmt {
                        size: Some(size),
                        ..Fmt::default()
                    };
                    let p = self.fill(
                        d::Paragraph::new()
                            .align(align(i))
                            .line_spacing(tight.clone())
                            .keep_next(one_piece && at + 1 < t.rows.len()),
                        content,
                        &fmt,
                    );
                    let cell = d::TableCell::new()
                        .width(widths[i], d::WidthType::Dxa)
                        .add_paragraph(p);
                    match &band {
                        Some(fill) => cell.shading(d::Shading::new().fill(fill)),
                        None => cell,
                    }
                })
                .collect();
            rows.push(d::TableRow::new(cells).cant_split());
        }
        let rule = |position| d::TableBorder::new(position).size(4).color(TABLE_RULE);
        Some(
            d::Table::new(rows)
                .set_grid(widths.clone())
                .layout(d::TableLayoutType::Fixed)
                .width(widths.iter().sum(), d::WidthType::Dxa)
                .indent(indent.max(0))
                .margins(d::TableCellMargins::new().margin(70, 110, 70, 110))
                .set_borders(
                    d::TableBorders::with_empty()
                        .set(rule(d::TableBorderPosition::Top))
                        .set(rule(d::TableBorderPosition::Bottom))
                        .set(rule(d::TableBorderPosition::InsideH)),
                ),
        )
    }

    /// Append the inline content to `paragraph`.
    fn fill(&mut self, mut paragraph: d::Paragraph, inlines: &[Inline], fmt: &Fmt) -> d::Paragraph {
        let mut pieces = Vec::new();
        self.pieces(inlines, fmt, &mut pieces);
        for piece in pieces {
            paragraph = match piece {
                Piece::Run(r) => paragraph.add_run(*r),
                Piece::Link(h) => paragraph.add_hyperlink(h),
            };
        }
        paragraph
    }

    fn pieces(&mut self, inlines: &[Inline], fmt: &Fmt, out: &mut Vec<Piece>) {
        for inline in inlines {
            match inline {
                Inline::Text(t) => out.push(Piece::run(run(t, fmt))),
                Inline::Emph(c) => self.pieces(
                    c,
                    &Fmt {
                        italic: true,
                        ..fmt.clone()
                    },
                    out,
                ),
                Inline::Strong(c) => self.pieces(
                    c,
                    &Fmt {
                        bold: true,
                        ..fmt.clone()
                    },
                    out,
                ),
                Inline::Strike(c) => self.pieces(
                    c,
                    &Fmt {
                        strike: true,
                        ..fmt.clone()
                    },
                    out,
                ),
                Inline::Mark(c) => self.pieces(
                    c,
                    &Fmt {
                        mark: true,
                        ..fmt.clone()
                    },
                    out,
                ),
                Inline::Code(c) => out.push(Piece::run(run(
                    c,
                    &Fmt {
                        code: true,
                        ..fmt.clone()
                    },
                ))),
                Inline::Link { url, content } => {
                    let linked = Fmt {
                        underline: true,
                        // Not in a table header, whose text is white on the accent.
                        color: fmt.color.clone().or_else(|| Some(self.accent.clone())),
                        ..fmt.clone()
                    };
                    if is_external(url) {
                        let mut inner = Vec::new();
                        self.pieces(content, &linked, &mut inner);
                        let mut link = d::Hyperlink::new(url.trim(), d::HyperlinkType::External);
                        for piece in inner {
                            if let Piece::Run(r) = piece {
                                link = link.add_run(*r);
                            }
                        }
                        out.push(Piece::Link(link));
                    } else {
                        // Relative paths and fragments mean nothing outside the vault.
                        self.pieces(content, fmt, out);
                    }
                }
                Inline::Image { alt, src } => match self.picture(src) {
                    Some(pic) => out.push(Piece::run(d::Run::new().add_image(pic))),
                    None => {
                        out.push(Piece::run(run(
                            &crate::util::picture_missing(alt),
                            &Fmt {
                                italic: true,
                                ..fmt.clone()
                            },
                        )));
                    }
                },
                Inline::SoftBreak => out.push(Piece::run(run(" ", fmt))),
                Inline::HardBreak => out.push(Piece::run(
                    d::Run::new().add_break(d::BreakType::TextWrapping),
                )),
            }
        }
    }

    /// A drawn chart as a picture, or `None` when it cannot be drawn (the table is written instead).
    fn chart_picture(&mut self, chart: &crate::chart::Chart) -> Option<d::Pic> {
        let png = crate::render::chart_png(chart, &self.accent, self.brand.as_deref())?;
        let (w, h) = image::ImageReader::new(Cursor::new(&png))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        // 15.5 cm wide: the text column of an A4 page, with the aspect the drawing has.
        let width = 15.5 * EMU_PER_CM;
        let height = width * f64::from(h) / f64::from(w);
        Some(d::Pic::new_with_dimensions(png, w, h).size(width as u32, height as u32))
    }

    /// Decode first, so the Word library (which panics on bad data) only ever
    /// sees an image known to be good.
    fn picture(&mut self, src: &str) -> Option<d::Pic> {
        let asset = self.assets.load(src)?;
        if asset.ext == "svg" {
            return None;
        }
        let (w, h) = image::ImageReader::new(Cursor::new(&asset.bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS {
            return None;
        }
        let decoded = image::load_from_memory(&asset.bytes).ok()?;
        let mut png = Cursor::new(Vec::new());
        decoded.write_to(&mut png, image::ImageFormat::Png).ok()?;
        let scale = (MAX_IMAGE_WIDTH_PX / f64::from(w)).min(1.0);
        let draw_w = ((f64::from(w) * scale) as u32).max(1);
        let draw_h = ((f64::from(h) * scale) as u32).max(1);
        Some(
            d::Pic::new_with_dimensions(png.into_inner(), w, h)
                .size(draw_w * EMU_PER_PX, draw_h * EMU_PER_PX),
        )
    }
}

/// The width between the page margins, in twentieths of a point (A4, 20 mm each side).
const TEXT_WIDTH: usize = 9638;
/// What a box (quote or callout) takes off a table inside it.
const BOX_INSET: usize = 500;
const EMU_PER_CM: f64 = 360_000.0;
/// A hairline between table rows.
const TABLE_RULE: &str = "D5DAE0";
/// Table text in half-points: 10 pt, and 8.5 pt when the columns cannot hold their numbers.
const TABLE_TEXT: usize = 20;
const TABLE_TEXT_SMALL: usize = 17;
/// Twentieths of a point one character of table text takes, on average, and a cell's side padding.
const CHAR_TWIPS: f64 = 108.0;
const CELL_PAD: usize = 220;

/// Column widths for `t` that fit `available`, and the text size to use.
fn column_widths(t: &Table, available: usize, char: f64) -> (Vec<usize>, usize, bool) {
    let fit = crate::table_fit::fit(
        t,
        available,
        &crate::table_fit::Type {
            char,
            pad: CELL_PAD,
            scales: &[1.0, 0.85],
        },
    );
    let size = [TABLE_TEXT, TABLE_TEXT_SMALL][fit.scale];
    (fit.widths, size, fit.one_piece)
}

/// The small gap left after a table or box: an empty line 6 pt tall.
fn spacer() -> d::Paragraph {
    d::Paragraph::new().line_spacing(
        d::LineSpacing::new()
            .line_rule(d::LineSpacingType::Exact)
            .line(160)
            .before(0)
            .after(0),
    )
}

fn run(text: &str, fmt: &Fmt) -> d::Run {
    let mut r = d::Run::new().add_text(text);
    if fmt.bold {
        r = r.bold();
    }
    if fmt.italic {
        r = r.italic();
    }
    if fmt.strike {
        r = r.strike();
    }
    if fmt.mark {
        r = r.highlight("yellow");
    }
    if fmt.underline {
        r = r.underline("single");
    }
    if fmt.code {
        r = r
            .fonts(mono_fonts())
            .size(19)
            .shading(d::Shading::new().fill("F2F3F4"));
    }
    if let Some(color) = &fmt.color {
        r = r.color(color);
    }
    if let Some(size) = fmt.size {
        r = r.size(size);
    }
    r
}

/// A real Word table-of-contents field over heading levels 1 to 3. The entries are a preview of
/// the headings with no page numbers (the library's own default is a `1` on every line, which
/// reads as true); the field is marked dirty, so Word offers to refresh it with real page numbers
/// when the file is opened. docx-rs has no `updateFields` setting.
fn contents(blocks: &[Block]) -> d::TableOfContents {
    let mut toc = d::TableOfContents::new()
        .heading_styles_range(1, 3)
        .hyperlink()
        .alias("Contents")
        .dirty();
    let mut n = 0;
    for block in blocks {
        if let Block::Heading { level, content } = block
            && (1..=3).contains(level)
        {
            let text = crate::doc::plain_text(content);
            if !text.trim().is_empty() {
                n += 1;
                toc = toc.add_item(
                    d::TableOfContentsItem::new()
                        .text(text.trim())
                        .toc_key(format!("_Toc{n:08}"))
                        .page_ref("")
                        .level(usize::from(*level)),
                );
            }
        }
    }
    toc
}

fn mono_fonts() -> d::RunFonts {
    d::RunFonts::new().ascii(MONO).hi_ansi(MONO).cs(MONO)
}

fn indented(p: d::Paragraph, left: i32) -> d::Paragraph {
    if left > 0 {
        p.indent(Some(left), None, None, None)
    } else {
        p
    }
}

/// A single-cell table with a coloured left edge: how quotes and callouts are
/// drawn. `label` is `(text, colour)`.
fn boxed(
    edge: &str,
    fill: &str,
    label: Option<(String, String)>,
    children: Vec<Child>,
) -> d::Table {
    let mut cell = d::TableCell::new()
        .shading(d::Shading::new().fill(fill))
        .set_borders(
            d::TableCellBorders::with_empty().set(
                d::TableCellBorder::new(d::TableCellBorderPosition::Left)
                    .size(24)
                    .color(edge),
            ),
        );
    let mut has_paragraph = false;
    if let Some((text, color)) = label {
        cell = cell.add_paragraph(
            d::Paragraph::new().add_run(d::Run::new().add_text(text).bold().color(color)),
        );
        has_paragraph = true;
    }
    let mut last_was_table = false;
    for child in children {
        match child {
            Child::P(p) => {
                cell = cell.add_paragraph(*p);
                has_paragraph = true;
                last_was_table = false;
            }
            Child::T(t) => {
                cell = cell.add_table(*t);
                last_was_table = true;
            }
            // A contents field is only ever made for the page body, never inside a cell.
            Child::Toc(_) => {}
        }
    }
    // A cell must end in a paragraph.
    if !has_paragraph || last_was_table {
        cell = cell.add_paragraph(d::Paragraph::new());
    }
    d::Table::new(vec![d::TableRow::new(vec![cell])]).clear_all_border()
}

/// A box as wide as the text around it: the whole page, or what a list item leaves.
fn across(table: d::Table, indent: i32) -> d::Table {
    if indent <= 0 {
        return table.width(5000, d::WidthType::Pct);
    }
    table
        .width(
            TEXT_WIDTH.saturating_sub(indent as usize).max(2000),
            d::WidthType::Dxa,
        )
        .indent(indent)
}

/// A light version of `hex` for a callout background.
fn tint(hex: &str) -> String {
    let channel =
        |i: usize| u8::from_str_radix(hex.get(i..i + 2).unwrap_or("ff"), 16).unwrap_or(255);
    let mix = |c: u8| ((u32::from(c) * 12 + 255 * 88) / 100) as u8;
    format!(
        "{:02X}{:02X}{:02X}",
        mix(channel(0)),
        mix(channel(2)),
        mix(channel(4))
    )
}

fn is_external(url: &str) -> bool {
    let url = url.trim();
    let scheme = url.split_once(':').map(|(s, _)| s.to_ascii_lowercase());
    matches!(scheme.as_deref(), Some("http" | "https" | "mailto" | "tel"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn docx(md: &str) -> Vec<u8> {
        to_docx(
            &Document::from_markdown("Title", md),
            &Theme::default(),
            None,
        )
        .unwrap()
    }

    #[test]
    fn an_accent_that_is_not_hex_falls_back_instead_of_panicking() {
        // Eight bytes whose sixth falls inside a character: slicing it at 6 used to panic.
        let theme = Theme {
            accent: "#ab€€".into(),
            ..Theme::default()
        };
        assert!(!"ab€€".is_char_boundary(6));
        to_docx(&Document::from_markdown("Title", "Body"), &theme, None).unwrap();
    }

    fn part(bytes: &[u8], name: &str) -> String {
        let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut s = String::new();
        z.by_name(name)
            .unwrap_or_else(|_| panic!("missing part {name}"))
            .read_to_string(&mut s)
            .unwrap();
        s
    }

    /// Whether the package holds a picture. The part's number is not fixed (the library counts
    /// pictures across the process), so look for any file under `word/media/`.
    fn has_picture(bytes: &[u8]) -> bool {
        zip::ZipArchive::new(Cursor::new(bytes))
            .unwrap()
            .file_names()
            .any(|n| n.is_ok_and(|n| n.starts_with("word/media/")))
    }

    fn has_part(bytes: &[u8], name: &str) -> bool {
        zip::ZipArchive::new(Cursor::new(bytes))
            .unwrap()
            .by_name(name)
            .is_ok()
    }

    #[test]
    fn a_table_repeats_its_header_row_and_only_that_row() {
        let b = docx("| a | b |\n|---|---|\n| 1 | ==2== |\n| 3 | 4 |\n");
        let xml = part(&b, "word/document.xml");
        assert_eq!(xml.matches("<w:tblHeader").count(), 1, "{xml}");
        assert!(!xml.contains("w:trHeight"), "{xml}");
        assert!(
            xml.contains("w:highlight") && !xml.contains("==2=="),
            "{xml}"
        );
    }

    #[test]
    fn a_cover_has_no_header_or_page_number_and_the_contents_have_a_heading() {
        let theme = Theme {
            cover: Some("For X".into()),
            header: "Draft".into(),
            toc: true,
            ..Theme::default()
        };
        let doc = Document::from_markdown("Title", "## One\n\nBody\n");
        let b = to_docx(&doc, &theme, None).unwrap();
        let xml = part(&b, "word/document.xml");
        assert!(xml.contains("<w:titlePg"), "{xml}");
        assert!(xml.contains(">Contents<"), "{xml}");
        let named = |kind: &str| {
            let tag = format!("w:type=\"{kind}\" r:id=\"rIdHeader");
            let id = xml.split(&tag).nth(1).unwrap().chars().next().unwrap();
            part(&b, &format!("word/header{id}.xml"))
        };
        assert!(named("default").contains(">Draft<"));
        assert!(!named("first").contains(">Draft<"));
        let plain = part(&docx("Body\n"), "word/document.xml");
        assert!(!plain.contains("<w:titlePg") && !plain.contains(">Contents<"));
    }

    #[test]
    fn the_package_has_the_parts_word_needs() {
        let b = docx("hello\n");
        for name in [
            "[Content_Types].xml",
            "word/document.xml",
            "word/styles.xml",
            "_rels/.rels",
        ] {
            assert!(has_part(&b, name), "{name}");
        }
    }

    #[test]
    fn headings_use_word_heading_styles_and_text_is_present() {
        let b = docx("## Sites\n\nSome **bold** words.\n");
        let xml = part(&b, "word/document.xml");
        assert!(xml.contains("w:val=\"Heading2\""), "{xml}");
        assert!(xml.contains("Sites") && xml.contains("bold") && xml.contains("words."));
        assert!(part(&b, "word/styles.xml").contains("w:styleId=\"Heading2\""));
    }

    #[test]
    fn markup_in_notes_is_escaped_not_interpreted() {
        let b = docx("a <w:p>x</w:p> & \"q\" `<w:t>`\n");
        let xml = part(&b, "word/document.xml");
        assert!(
            !xml.contains("<w:p>x"),
            "raw html is dropped, text is escaped: {xml}"
        );
        assert!(xml.contains("&amp;") || xml.contains('&'));
    }

    #[test]
    fn tables_have_a_shaded_bold_header_and_all_cells() {
        let xml = part(
            &docx("| a | b |\n|:--|--:|\n| 1 | 2 |\n"),
            "word/document.xml",
        );
        assert!(xml.contains("<w:tbl>"));
        assert!(xml.contains("w:fill=\"1f4e79\""), "header shading");
        assert!(xml.contains("w:jc w:val=\"right\""), "right alignment");
        for cell in ["a", "b", "1", "2"] {
            assert!(xml.contains(&format!(">{cell}<")), "{cell}: {xml}");
        }
    }

    #[test]
    fn a_short_table_moves_to_the_next_page_whole_with_the_line_before_it() {
        let kept = |md: &str| {
            part(&docx(md), "word/document.xml")
                .matches("<w:keepNext")
                .count()
        };
        let sign = "Signed.\n\n| Client | Us |\n|---|---|\n| Name: | Name: |\n| Date: | Date: |\n";
        // The line before, two header cells and the first of the two rows.
        assert_eq!(kept(sign), 5);
        assert_eq!(kept(&format!("{sign}{}", "| a | b |\n".repeat(40))), 2);
    }

    #[test]
    fn each_list_gets_its_own_numbering_and_ordered_lists_keep_their_start() {
        let b = docx("3. c\n4. d\n\n- x\n  - y\n");
        let numbering = part(&b, "word/numbering.xml");
        assert!(numbering.contains("w:start w:val=\"3\""), "{numbering}");
        assert!(numbering.contains("w:numFmt w:val=\"bullet\""));

        // Word refuses or repairs a file whose numbering ids collide, so every
        // definition and instance must carry a distinct id.
        let ids = |tag: &str| -> Vec<String> {
            numbering
                .split(tag)
                .skip(1)
                .filter_map(|rest| rest.split('"').next().map(str::to_owned))
                .collect()
        };
        let abstracts = ids("<w:abstractNum w:abstractNumId=\"");
        let nums = ids("<w:num w:numId=\"");
        let unique =
            |v: &[String]| v.iter().collect::<std::collections::HashSet<_>>().len() == v.len();
        assert!(
            unique(&abstracts),
            "duplicate abstractNumId in {abstracts:?}"
        );
        assert!(unique(&nums), "duplicate numId in {nums:?}");
        // docx-rs's default definition plus our three lists
        assert_eq!(abstracts.len(), 4, "{abstracts:?}");
    }

    #[test]
    fn external_links_become_hyperlinks_and_others_become_text() {
        let b = docx("[ok](https://example.com) [no](javascript:alert(1)) [rel](notes/x.md)\n");
        let rels = part(&b, "word/_rels/document.xml.rels");
        assert!(rels.contains("https://example.com"), "{rels}");
        assert!(!rels.contains("javascript"), "{rels}");
        assert!(!rels.contains("notes/x.md"), "{rels}");
        let xml = part(&b, "word/document.xml");
        assert!(xml.contains(">no<") && xml.contains(">rel<"));
    }

    #[test]
    fn callouts_quotes_and_code_render_as_shaded_cells() {
        let xml = part(
            &docx("> [!warning] Careful\n> body\n\n> a quote\n\n```rust\nlet x = 1;\n```\n"),
            "word/document.xml",
        );
        assert_eq!(xml.matches("<w:tbl>").count(), 3, "{xml}");
        assert!(xml.contains("Careful") && xml.contains("let x = 1;"));
        assert!(xml.contains("F5F5F5"), "code background");
    }

    #[test]
    fn task_items_show_checkbox_glyphs() {
        let xml = part(&docx("- [x] done\n- [ ] todo\n"), "word/document.xml");
        assert!(xml.contains('\u{2611}') && xml.contains('\u{2610}'));
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(w, h)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    }

    fn docx_with_root(md: &str, root: &Path) -> Vec<u8> {
        to_docx(
            &Document::from_markdown("T", md),
            &Theme::default(),
            Some(root),
        )
        .unwrap()
    }

    #[test]
    fn images_inside_the_root_are_embedded_and_scaled_down() {
        let root = tempfile::tempdir().unwrap();
        let img = root.path().join("big.png");
        std::fs::write(&img, png(1200, 600)).unwrap();
        let b = docx_with_root(&format!("![big]({})\n", img.display()), root.path());
        assert!(
            zip::ZipArchive::new(Cursor::new(&b[..]))
                .unwrap()
                .file_names()
                .any(|n| n.unwrap().starts_with("word/media/"))
        );
        let xml = part(&b, "word/document.xml");
        // 600 px wide at 9525 EMU per pixel
        assert!(
            xml.contains(&format!("cx=\"{}\"", 600 * EMU_PER_PX)),
            "{xml}"
        );
        assert!(
            xml.contains(&format!("cy=\"{}\"", 300 * EMU_PER_PX)),
            "{xml}"
        );
    }

    #[test]
    fn a_corrupt_or_unsupported_image_never_panics_or_fails_the_export() {
        let root = tempfile::tempdir().unwrap();
        let bad = root.path().join("bad.png");
        std::fs::write(&bad, b"not an image").unwrap();
        let truncated = root.path().join("cut.png");
        std::fs::write(&truncated, &png(50, 50)[..40]).unwrap();
        let svg = root.path().join("v.svg");
        std::fs::write(&svg, b"<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap();
        let md = format!(
            "![a]({}) ![b]({}) ![c]({})\n",
            bad.display(),
            truncated.display(),
            svg.display()
        );
        let b = docx_with_root(&md, root.path());
        let xml = part(&b, "word/document.xml");
        assert_eq!(xml.matches("[image unavailable").count(), 3, "{xml}");
    }

    #[test]
    fn images_outside_the_root_and_remote_ones_are_not_embedded() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("s.png");
        std::fs::write(&secret, png(10, 10)).unwrap();
        let md = format!(
            "![x]({}) ![y](https://example.com/a.png)\n",
            secret.display()
        );
        let b = docx_with_root(&md, root.path());
        assert!(
            !zip::ZipArchive::new(Cursor::new(&b[..]))
                .unwrap()
                .file_names()
                .any(|n| n.unwrap().starts_with("word/media/"))
        );
    }

    #[test]
    fn tint_lightens_towards_white() {
        assert_eq!(tint("000000"), "E0E0E0");
        assert_eq!(tint("FFFFFF"), "FFFFFF");
        assert_eq!(tint("zz"), "FFFFFF", "malformed input degrades to white");
    }

    #[test]
    fn theme_accent_reaches_the_styles() {
        let theme = Theme {
            accent: "#c62828".into(),
            font: Some("Poppins".into()),
            footer: "Acme".into(),
            ..Theme::default()
        };
        let b = to_docx(&Document::from_markdown("T", "## h\n"), &theme, None).unwrap();
        let styles = part(&b, "word/styles.xml");
        assert!(
            styles.contains("C62828") || styles.contains("c62828"),
            "{styles}"
        );
        assert!(styles.contains("Poppins"), "default font");
        assert!(has_part(&b, "word/footer1.xml"));
    }

    #[test]
    fn a_toc_is_a_real_field_over_headings_one_to_three_and_a_header_is_plain_text() {
        let theme = Theme {
            toc: true,
            header: "Draft <b>1</b>".into(),
            ..Theme::default()
        };
        let md = "# One\n\n## Two\n\n### Three\n\n#### Four\n\ntext\n";
        let b = to_docx(&Document::from_markdown("T", md), &theme, None).unwrap();
        let xml = part(&b, "word/document.xml");
        assert!(xml.contains("TOC \\o"), "a TOC field instruction: {xml}");
        assert!(xml.contains("1-3"), "levels 1 to 3");
        assert!(xml.contains("Three"));
        assert!(
            !xml.contains(">1</w:t>"),
            "no made-up page number on a contents line: {xml}"
        );
        let table = part(
            &docx("| a | b |\n|---|---|\n| 1 | 2 |\n"),
            "word/document.xml",
        );
        assert!(
            table.contains("<w:keepNext"),
            "the header row stays with the next"
        );
        assert!(
            xml.find("TOC \\o").unwrap() < xml.find("text").unwrap(),
            "the contents come before the body"
        );
        let header = part(&b, "word/header1.xml");
        assert!(header.contains("Draft &lt;b&gt;1&lt;/b&gt;"), "{header}");
        // Off by default: no field, no header part.
        let plain = to_docx(&Document::from_markdown("T", md), &Theme::default(), None).unwrap();
        assert!(!part(&plain, "word/document.xml").contains("TOC \\o"));
        assert!(!has_part(&plain, "word/header1.xml"));
    }

    #[test]
    fn a_cover_puts_the_title_and_its_lines_on_a_page_of_their_own() {
        let theme = Theme {
            cover: Some("Prepared for the schools programme | December 2026".into()),
            toc: true,
            ..Theme::default()
        };
        let b = to_docx(
            &Document::from_markdown("Supplier brief", "## Scope\n\ntext\n"),
            &theme,
            None,
        )
        .unwrap();
        let xml = part(&b, "word/document.xml");
        let at = |s: &str| xml.find(s).unwrap_or_else(|| panic!("{s} missing: {xml}"));
        assert_eq!(
            xml.matches("Supplier brief").count(),
            1,
            "the title is printed once"
        );
        assert!(at("Supplier brief") < at("Prepared for the schools programme"));
        assert!(at("Prepared for the schools programme") < at("December 2026"));
        assert!(
            at("December 2026") < at("w:type=\"page\""),
            "a page break follows the cover"
        );
        assert!(
            at("w:type=\"page\"") < at("TOC \\o"),
            "the contents start the next page"
        );
        // Off by default, and a title-only cover has the title and the break.
        let plain = to_docx(
            &Document::from_markdown("Supplier brief", "text\n"),
            &Theme::default(),
            None,
        )
        .unwrap();
        assert!(!part(&plain, "word/document.xml").contains("w:type=\"page\""));
        let bare = Theme {
            cover: Some(String::new()),
            ..Theme::default()
        };
        let b = to_docx(
            &Document::from_markdown("Supplier brief", "text\n"),
            &bare,
            None,
        )
        .unwrap();
        assert!(part(&b, "word/document.xml").contains("w:type=\"page\""));
    }

    #[test]
    fn a_table_gets_content_sized_columns_that_fill_the_text_width() {
        let md = "| Item | Qty | Revenue |\n|---|---:|---:|\n| Sugar and a long description of it | 4 | 12,100,000 |\n";
        let xml = part(&docx(md), "word/document.xml");
        let grid: Vec<usize> = xml
            .split("<w:gridCol w:w=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap().parse().unwrap())
            .collect();
        assert_eq!(grid.len(), 3, "{xml}");
        assert_eq!(grid.iter().sum::<usize>(), TEXT_WIDTH);
        // The number column is wide enough for `12,100,000` (10 characters) and the long text gets the rest.
        assert!(grid[2] >= 1_200, "{grid:?}");
        assert!(grid[0] > grid[1], "{grid:?}");
        assert!(
            xml.contains("w:fill=\"1f4e79\""),
            "header is filled with the accent"
        );
    }

    #[test]
    fn short_columns_stay_on_one_line_when_a_long_one_wraps_anyway() {
        let md = format!(
            "| Task | Who | Notes |\n|---|---|---|\n| Task number 12 with a name | Dana | {} |\n",
            "words ".repeat(20)
        );
        let doc = Document::from_markdown("T", &md);
        let Block::Table(t) = &doc.blocks[0] else {
            panic!("{:?}", doc.blocks)
        };
        let (w, ..) = column_widths(t, TEXT_WIDTH, CHAR_TWIPS);
        assert_eq!(w.iter().sum::<usize>(), TEXT_WIDTH);
        assert!(w[0] >= 26 * 108 + CELL_PAD && w[1] < 1_000, "{w:?}");
    }

    #[test]
    fn a_table_too_wide_for_its_words_steps_the_text_down() {
        let cells = |v: &str| (0..10).map(|_| v).collect::<Vec<_>>().join(" | ");
        let md = format!(
            "| {} |\n|{}\n| {} |\n",
            cells("Revenue"),
            "---|".repeat(10),
            cells("12,100,000")
        );
        let xml = part(&docx(&md), "word/document.xml");
        assert!(xml.contains("<w:sz w:val=\"17\""), "8.5 pt text");
    }

    #[test]
    fn a_drawn_chart_is_a_picture_and_an_undrawable_one_is_its_table() {
        let bar = "```chart\n{\"type\":\"bar\",\"title\":\"Tonnes\",\"labels\":[\"a\",\"b\"],\"series\":[{\"name\":\"T\",\"values\":[1,2]}]}\n```\n";
        let bytes = docx(bar);
        assert!(has_picture(&bytes), "a bar chart is drawn");
        let area = bar.replace("bar", "area");
        let bytes = docx(&area);
        assert!(!has_picture(&bytes), "area is not drawn, so it is a table");
        assert!(part(&bytes, "word/document.xml").contains("<w:tbl>"));
    }

    #[test]
    fn paragraphs_have_air_between_them() {
        let xml = part(&docx("One.\n\nTwo.\n"), "word/styles.xml");
        assert!(xml.contains("w:after=\"120\""), "{xml}");
    }

    #[test]
    fn a_code_block_or_table_in_a_list_lines_up_with_the_item() {
        let md = "1. One\n\n   ```sh\n   echo hi\n   ```\n\n   | A | B |\n   |---|---|\n   | 1 | 2 |\n\n2. Two\n";
        let xml = part(&docx(md), "word/document.xml");
        assert_eq!(xml.matches("<w:tblInd w:w=\"720\"").count(), 2, "{xml}");
        assert_eq!(
            xml.matches(&format!("<w:tblW w:w=\"{}\"", TEXT_WIDTH - 720))
                .count(),
            2,
            "as wide as what the item leaves: {xml}"
        );
        let top = part(&docx("```\nx\n```\n"), "word/document.xml");
        assert!(top.contains("<w:tblW w:w=\"5000\" w:type=\"pct\""), "{top}");
    }

    #[test]
    fn a_line_break_in_a_table_cell_is_kept() {
        let xml = part(
            &docx("| A | B |\n|---|---|\n| one<br>two | x<BR/>y |\n"),
            "word/document.xml",
        );
        assert_eq!(
            xml.matches("<w:br w:type=\"textWrapping\"").count(),
            2,
            "{xml}"
        );
    }
}
