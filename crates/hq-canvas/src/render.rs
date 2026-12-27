//! Drawing a laid out canvas to a picture. The scene becomes SVG, which `resvg` (already in HQ
//! for document export) draws into pixels. An exported SVG has its words turned into shapes, so it
//! looks the same on a computer that does not have the font.

use std::fmt::Write as _;

use resvg::usvg;

use crate::paint::{self, escape};
use crate::{CanvasError, Layout};

/// The longest side of a picture, and the most pixels, so a drawing cannot use up a phone's
/// memory. A larger request is drawn smaller and says so.
const MAX_SIDE: f32 = 8192.0;
const MAX_PIXELS: f32 = 24_000_000.0;
/// Room around the boards in a picture of the whole canvas, and for each board's name.
const MARGIN: f32 = 64.0;
const NAME_ROOM: f32 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpg,
    Svg,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpg => "jpg",
            Format::Svg => "svg",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "png" => Some(Format::Png),
            "jpg" | "jpeg" => Some(Format::Jpg),
            "svg" => Some(Format::Svg),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RenderOptions {
    pub format: Format,
    /// Pixels per canvas unit; `None` takes the board's own (2 for a phone, 1 for a desktop).
    pub scale: Option<f32>,
    /// A limit on the longest side in pixels, for a picture only a model looks at.
    pub max_side: Option<u32>,
    /// The fewest pixels the longest side is drawn with when no scale is asked for, so a picture
    /// a person zooms into stays sharp.
    pub min_side: Option<u32>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions {
            format: Format::Png,
            scale: None,
            max_side: None,
            min_side: None,
        }
    }
}

#[derive(Debug)]
pub struct Picture {
    pub bytes: Vec<u8>,
    /// Pixels (canvas units for SVG).
    pub width: u32,
    pub height: u32,
    pub format: Format,
    /// The scale it was drawn at, which is under the one asked for when that was too large.
    pub scale: f32,
}

struct Page {
    svg: String,
    w: f32,
    h: f32,
    scale: f32,
    system_fonts: bool,
}

fn open(w: f32, h: f32) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">{}"#,
        paint::DEFS
    )
}

/// One board on its own, or the whole plane with each board's name above it.
fn page(laid: &Layout, board: Option<&str>) -> Result<Page, CanvasError> {
    let chosen = match board {
        Some(want) => Some(
            laid.boards
                .iter()
                .find(|b| b.id == want || b.name == want)
                .ok_or_else(|| {
                    let have: Vec<&str> = laid.boards.iter().map(|b| b.id.as_str()).collect();
                    CanvasError::NotFound(format!(
                        "there is no board `{want}`; this canvas has {}",
                        have.join(", ")
                    ))
                })?,
        ),
        // A canvas of one board is that board.
        None if laid.boards.len() == 1 => laid.boards.first(),
        None => None,
    };
    if let Some(b) = chosen {
        let mut svg = open(b.w, b.h);
        svg.push_str(&paint::svg_body(&b.scene, "b"));
        svg.push_str("</svg>");
        return Ok(Page {
            svg,
            w: b.w,
            h: b.h,
            scale: b.scale,
            system_fonts: b.scene.needs_system_fonts,
        });
    }

    let fold = |f: fn(f32, f32) -> f32, start: f32, pick: &dyn Fn(&crate::Board) -> f32| {
        laid.boards.iter().map(pick).fold(start, f)
    };
    let left = fold(f32::min, f32::MAX, &|b| b.x);
    let top = fold(f32::min, f32::MAX, &|b| b.y);
    let right = fold(f32::max, f32::MIN, &|b| b.x + b.w);
    let bottom = fold(f32::max, f32::MIN, &|b| b.y + b.h);
    if laid.boards.is_empty() {
        return Err(CanvasError::NotFound("the canvas has no boards".into()));
    }
    let w = right - left + MARGIN * 2.0;
    let h = bottom - top + MARGIN * 2.0 + NAME_ROOM;
    let mut svg = open(w, h);
    let _ = write!(
        svg,
        r#"<rect width="{w}" height="{h}" fill="{}"/>"#,
        laid.background
    );
    let dark = laid.background.starts_with("#0");
    let name_color = if dark { "#c3cad8" } else { "#4b5363" };
    let mut system_fonts = false;
    for (i, b) in laid.boards.iter().enumerate() {
        let (x, y) = (b.x - left + MARGIN, b.y - top + MARGIN + NAME_ROOM);
        system_fonts |= b.scene.needs_system_fonts || !crate::fonts::covers(&b.name);
        let _ = write!(
            svg,
            r#"<text x="{x}" y="{}" font-family="{}, sans-serif" font-size="14" font-weight="600" fill="{name_color}">{}</text><rect x="{x}" y="{y}" width="{}" height="{}" fill="{}" filter="url(#shadow2)"/><svg x="{x}" y="{y}" width="{}" height="{}" viewBox="0 0 {} {}" overflow="hidden">{}</svg>"#,
            y - 10.0,
            crate::fonts::FAMILY,
            escape(&b.name),
            b.w,
            b.h,
            b.bg.hex(),
            b.w,
            b.h,
            b.w,
            b.h,
            paint::svg_body(&b.scene, &format!("b{i}-"))
        );
    }
    svg.push_str("</svg>");
    Ok(Page {
        svg,
        w,
        h,
        scale: 1.0,
        system_fonts,
    })
}

fn tree(page: &Page) -> Result<usvg::Tree, CanvasError> {
    let mut options = usvg::Options {
        fontdb: crate::fonts::database(page.system_fonts),
        font_family: crate::fonts::FAMILY.to_string(),
        ..Default::default()
    };
    // Every picture is already inside the document; a path in it must not reach the disk.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    usvg::Tree::from_str(&page.svg, &options).map_err(|e| CanvasError::Render(e.to_string()))
}

pub(crate) fn render(
    laid: &Layout,
    board: Option<&str>,
    opts: &RenderOptions,
) -> Result<Picture, CanvasError> {
    let page = page(laid, board)?;
    let tree = tree(&page)?;
    if opts.format == Format::Svg {
        return Ok(Picture {
            bytes: tree.to_string(&usvg::WriteOptions::default()).into_bytes(),
            width: page.w.ceil() as u32,
            height: page.h.ceil() as u32,
            format: Format::Svg,
            scale: 1.0,
        });
    }
    let side = opts.max_side.map_or(MAX_SIDE, |m| (m as f32).min(MAX_SIDE));
    let scale = opts
        .scale
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or_else(|| {
            let long = page.w.max(page.h);
            opts.min_side
                .map_or(page.scale, |m| page.scale.max(m as f32 / long))
        })
        .min(8.0)
        .min(side / page.w.max(page.h))
        .min((MAX_PIXELS / (page.w * page.h)).sqrt());
    let (width, height) = (
        (page.w * scale).round().max(1.0) as u32,
        (page.h * scale).round().max(1.0) as u32,
    );
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| CanvasError::Render("the picture is too large".into()))?;
    pixmap.fill(resvg::tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let bytes = match opts.format {
        Format::Png => pixmap
            .encode_png()
            .map_err(|e| CanvasError::Render(e.to_string()))?,
        Format::Jpg => {
            // The page was filled white first, so every pixel is opaque.
            let rgb: Vec<u8> = pixmap
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect();
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
                .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
                .map_err(|e| CanvasError::Render(e.to_string()))?;
            out
        }
        Format::Svg => unreachable!("returned above"),
    };
    Ok(Picture {
        bytes,
        width,
        height,
        format: opts.format,
        scale,
    })
}
