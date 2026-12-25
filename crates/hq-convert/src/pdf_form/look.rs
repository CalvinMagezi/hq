//! Looking at a form: its fields, the words printed on it, and a picture of a page with marks
//! that say where things are.

use std::io::Cursor;
use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use image::{ImageFormat, Rgba, RgbaImage};

use super::fields::{self, Found, acro_form};
use super::geometry::{Sheet, follow};
use super::{Area, Field, Form, Kind, PageInfo, TextLine, open, refused, with_room};
use crate::ingest::{pdf_limits, pdf_text};
use crate::types::ConvertError;

const MAX_NEAR: usize = 80;
/// Most lines of words kept for one page.
const MAX_LINES: usize = 400;
/// Most drawing one picture may take, in bytes of page to run.
const MAX_WORK: u64 = 60_000_000;

/// What is drawn over a page's picture.
#[derive(Debug, Clone, Default)]
pub enum Marks {
    #[default]
    None,
    /// A box round each of these, with its number.
    Boxes(Vec<(u32, Area)>),
    /// Lines every 50 points, numbered every 100, to read places off a page with no fields.
    Grid,
}

fn load(bytes: Vec<u8>) -> Result<Pdf, ConvertError> {
    let pdf = Pdf::new(Arc::new(bytes))
        .map_err(|_| refused("this PDF is damaged or needs a password"))?;
    if !pdf_limits::has_sound_fonts(&pdf) {
        return Err(refused("this PDF is damaged: a font in it has no end"));
    }
    Ok(pdf)
}

/// Reads the fields and the printed words of a PDF.
pub fn inspect(bytes: Vec<u8>) -> Result<Form, ConvertError> {
    with_room(|| read(bytes))
}

fn read(bytes: Vec<u8>) -> Result<Form, ConvertError> {
    let mut doc = open(&bytes)?;
    let annotations = fields::own_annotations(&mut doc);
    let found = fields::find(&doc, &annotations);
    let sheets: Vec<Sheet> = doc
        .get_pages()
        .into_values()
        .map(|id| Sheet::of(&doc, id))
        .collect();
    // A file whose words cannot be read can still have its fields filled.
    let mut places = load(bytes)
        .map(|pdf| pdf_text::places(&pdf, sheets.len()))
        .unwrap_or_default();
    places.resize_with(sheets.len(), Vec::new);

    let pages: Vec<PageInfo> = sheets
        .iter()
        .zip(places)
        .enumerate()
        .map(|(i, (sheet, mut lines))| {
            let (width, height) = sheet.size();
            lines.sort_by(|a, b| {
                (a.baseline.round(), a.left)
                    .partial_cmp(&(b.baseline.round(), b.left))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            PageInfo {
                page: i as u32 + 1,
                width,
                height,
                lines: lines
                    .into_iter()
                    .take(MAX_LINES)
                    .map(|l| TextLine {
                        text: l.text,
                        x: l.left as f32,
                        y: l.baseline as f32,
                        width: (l.right - l.left) as f32,
                    })
                    .collect(),
            }
        })
        .collect();

    let fields = found
        .iter()
        .map(|f| describe(f, &sheets, &pages))
        .collect::<Vec<_>>();
    let xfa = acro_form(&doc)
        .and_then(|a| a.get(b"XFA").ok())
        .map(|x| follow(&doc, x))
        .is_some();
    Ok(Form {
        xfa_only: xfa && fields.is_empty(),
        digitally_signed: fields::digitally_signed(&doc),
        pages,
        fields,
    })
}

fn describe(f: &Found, sheets: &[Sheet], pages: &[PageInfo]) -> Field {
    let first = &f.widgets[0];
    let area = sheets[first.page].area(first.rect);
    let near = f
        .tooltip
        .clone()
        .or_else(|| words_near(&pages[first.page].lines, area, f.kind))
        .map(|t| {
            let mut t: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
            if t.chars().count() > MAX_NEAR {
                t = t.chars().take(MAX_NEAR).collect::<String>() + "…";
            }
            t
        })
        .filter(|t| !t.is_empty());
    Field {
        name: f.name.clone(),
        kind: f.kind,
        page: first.page as u32 + 1,
        area,
        value: f.value.clone(),
        options: if f.kind == Kind::Checkbox && f.choices.is_empty() {
            Vec::new()
        } else {
            f.options()
        },
        near,
        required: f.required(),
        readonly: f.readonly(),
        multiline: f.multiline(),
        max_len: f.max_len,
    }
}

/// A lone letter or a list number next to a box names nothing.
fn says_something(text: &str) -> bool {
    text.chars().filter(|c| c.is_alphabetic()).count() >= 2
}

/// The printed words that belong to a box: to its left on the same line, else just above it. A
/// tick box usually has them to its right.
fn words_near(lines: &[TextLine], a: Area, kind: Kind) -> Option<String> {
    let (top, bottom) = (a.y, a.y + a.height);
    let level = |l: &&TextLine| l.y > top + 1.0 && l.y < bottom + 4.0;
    let right = || {
        lines
            .iter()
            .filter(level)
            .filter(|l| says_something(&l.text))
            .filter(|l| l.x >= a.x + a.width - 2.0 && l.x - (a.x + a.width) < 40.0)
            .min_by(|p, q| p.x.total_cmp(&q.x))
    };
    let left = || {
        lines
            .iter()
            .filter(level)
            .filter(|l| says_something(&l.text))
            .filter(|l| l.x < a.x && a.x - (l.x + l.width) < 250.0)
            .max_by(|p, q| (p.x + p.width).total_cmp(&(q.x + q.width)))
    };
    let above = || {
        lines
            .iter()
            .filter(|l| l.y <= top + 2.0 && top - l.y < 16.0)
            .filter(|l| says_something(&l.text))
            .filter(|l| l.x < a.x + a.width && l.x + l.width > a.x)
            .max_by(|p, q| p.y.total_cmp(&q.y))
    };
    let found = if matches!(kind, Kind::Checkbox | Kind::Radio) {
        right().or_else(left).or_else(above)
    } else {
        left().or_else(above)
    };
    found.map(|l| l.text.clone())
}

/// A picture of one page (counted from 1) as PNG, its longer side at most `max_edge` pixels.
pub fn render_page(
    bytes: Vec<u8>,
    page: u32,
    max_edge: u32,
    marks: &Marks,
) -> Result<Vec<u8>, ConvertError> {
    with_room(|| draw(bytes, page, max_edge, marks))
}

fn draw(bytes: Vec<u8>, page: u32, max_edge: u32, marks: &Marks) -> Result<Vec<u8>, ConvertError> {
    // The drawing library does not show a tick or a chosen button that is still a field.
    let pdf = load(super::fill::for_show(&bytes)?)?;
    let pages = pdf.pages();
    let sheet = (page as usize)
        .checked_sub(1)
        .and_then(|i| pages.get(i))
        .ok_or_else(|| {
            refused(format!(
                "there is no page {page}; this PDF has {}",
                pages.len()
            ))
        })?;
    if pdf_limits::Work::default()
        .of_page(sheet, MAX_WORK)
        .is_none()
    {
        return Err(refused("this page asks for too much drawing to show"));
    }
    let (w, h) = sheet.render_dimensions();
    let longer = w.max(h);
    if !(longer.is_finite() && longer >= 1.0) {
        return Err(refused("this page has no size"));
    }
    let scale = (max_edge.clamp(100, 3_000) as f32 / longer).min(4.0);
    let cache = RenderCache::new();
    let pixmap = render(
        sheet,
        &cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    let (pw, ph) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    let mut img = RgbaImage::from_raw(pw, ph, pixmap.data_as_u8_slice().to_vec())
        .ok_or_else(|| ConvertError::Other("could not draw the page".into()))?;
    draw_marks(&mut img, scale, marks);
    let mut png = Cursor::new(Vec::new());
    img.write_to(&mut png, ImageFormat::Png)
        .map_err(|e| ConvertError::Other(e.to_string()))?;
    Ok(png.into_inner())
}

const BOX: Rgba<u8> = Rgba([214, 40, 120, 255]);
const LINE: Rgba<u8> = Rgba([40, 120, 214, 255]);

fn blend(img: &mut RgbaImage, x: i64, y: i64, colour: Rgba<u8>, alpha: u32) {
    if x < 0 || y < 0 || x >= i64::from(img.width()) || y >= i64::from(img.height()) {
        return;
    }
    let p = img.get_pixel_mut(x as u32, y as u32);
    for i in 0..3 {
        p[i] = ((u32::from(colour[i]) * alpha + u32::from(p[i]) * (255 - alpha)) / 255) as u8;
    }
}

/// Digits three wide and five high, a row in each of the five groups of three bits.
const DIGITS: [u16; 10] = [
    0b111_101_101_101_111,
    0b010_110_010_010_111,
    0b111_001_111_100_111,
    0b111_001_111_001_111,
    0b101_101_111_001_001,
    0b111_100_111_001_111,
    0b111_100_111_101_111,
    0b111_001_001_001_001,
    0b111_101_111_101_111,
    0b111_101_111_001_111,
];

/// Writes a number with its top left at `(x, y)` on a plain tag of its own.
fn number(img: &mut RgbaImage, x: i64, y: i64, n: u32, colour: Rgba<u8>) {
    const DOT: i64 = 2;
    let digits: Vec<usize> = n
        .to_string()
        .bytes()
        .map(|b| usize::from(b - b'0'))
        .collect();
    let wide = digits.len() as i64 * 4 * DOT + DOT;
    for dy in 0..7 * DOT {
        for dx in 0..wide {
            blend(img, x + dx, y + dy, colour, 235);
        }
    }
    for (i, &d) in digits.iter().enumerate() {
        for row in 0..5i64 {
            for col in 0..3i64 {
                if DIGITS[d] >> (14 - (row * 3 + col)) & 1 == 0 {
                    continue;
                }
                for dy in 0..DOT {
                    for dx in 0..DOT {
                        let px = x + DOT + i as i64 * 4 * DOT + col * DOT + dx;
                        blend(img, px, y + DOT + row * DOT + dy, Rgba([255; 4]), 255);
                    }
                }
            }
        }
    }
}

fn draw_marks(img: &mut RgbaImage, scale: f32, marks: &Marks) {
    let at = |v: f32| (v * scale).round() as i64;
    match marks {
        Marks::None => {}
        Marks::Boxes(boxes) => {
            for &(n, a) in boxes {
                let (x0, y0) = (at(a.x), at(a.y));
                let (x1, y1) = (at(a.x + a.width), at(a.y + a.height));
                for x in x0..=x1 {
                    blend(img, x, y0, BOX, 220);
                    blend(img, x, y1, BOX, 220);
                }
                for y in y0..=y1 {
                    blend(img, x0, y, BOX, 220);
                    blend(img, x1, y, BOX, 220);
                }
                // The number sits just outside the left edge, clear of what goes in the box.
                let wide = (n.to_string().len() as i64) * 8 + 2;
                number(img, (x0 - wide).max(0), y0, n, BOX);
            }
        }
        Marks::Grid => {
            let (w, h) = (img.width(), img.height());
            let mut place = 50u32;
            while (at(place as f32) as u32) < w.max(h) {
                let strength = if place.is_multiple_of(100) { 90 } else { 45 };
                let p = at(place as f32);
                for y in 0..i64::from(h) {
                    blend(img, p, y, LINE, strength);
                }
                for x in 0..i64::from(w) {
                    blend(img, x, p, LINE, strength);
                }
                place += 50;
            }
            let mut place = 100u32;
            while (at(place as f32) as u32) < w.max(h) {
                let p = at(place as f32);
                if p < i64::from(w) {
                    number(img, p + 1, 0, place, LINE);
                }
                if p < i64::from(h) {
                    number(img, 0, p + 1, place, LINE);
                }
                place += 100;
            }
        }
    }
}
