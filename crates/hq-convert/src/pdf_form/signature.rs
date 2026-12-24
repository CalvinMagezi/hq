//! The owner's signature: the lines they drew with a finger, or a photo of it on paper.
//!
//! Drawn lines stay lines in the PDF, so they are sharp at any size. A photo is cleaned first:
//! the paper becomes clear and the ink is cut to its edges.

use std::fmt::Write as _;
use std::io::Cursor;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use image::{ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use serde::{Deserialize, Serialize};

use super::refused;
use crate::types::ConvertError;

const MAX_STROKES: usize = 500;
const MAX_POINTS: usize = 20_000;
/// Widest a kept photo is.
const MAX_INK_WIDTH: u32 = 900;
const MAX_PHOTO_BYTES: usize = 15 * 1024 * 1024;
/// The ink of a drawn signature: the blue of a pen, so a signed original can be told from a copy.
const INK: &str = "0.06 0.11 0.42";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Signature {
    /// Lines as drawn on a pad `width` by `height`, `y` going down.
    Strokes {
        width: f32,
        height: f32,
        strokes: Vec<Vec<[f32; 2]>>,
    },
    /// A cleaned picture, as base64 PNG with the paper clear.
    Image { png: String },
}

impl Signature {
    /// Refuses what cannot be drawn: nothing, far too much, or numbers that are not places.
    pub fn check(&self) -> Result<(), ConvertError> {
        match self {
            Signature::Strokes {
                width,
                height,
                strokes,
            } => {
                let points: usize = strokes.iter().map(Vec::len).sum();
                if strokes.len() > MAX_STROKES || points > MAX_POINTS {
                    return Err(refused("that signature has too many lines"));
                }
                let sound = |v: f32| v.is_finite() && v.abs() <= 100_000.0;
                if !(sound(*width) && sound(*height) && *width > 0.0 && *height > 0.0)
                    || !strokes.iter().flatten().all(|p| sound(p[0]) && sound(p[1]))
                {
                    return Err(refused("that signature is not readable"));
                }
                let (min, max) =
                    bounds(strokes).ok_or_else(|| refused("the signature is empty"))?;
                if points < 4 || (max[0] - min[0]).max(max[1] - min[1]) < 0.05 * width {
                    return Err(refused(
                        "that is too small to be a signature; draw it again",
                    ));
                }
                Ok(())
            }
            Signature::Image { png } => self::decode(png).map(|_| ()),
        }
    }

    /// Width over height of the ink.
    pub fn shape(&self) -> f32 {
        match self {
            Signature::Strokes { strokes, .. } => bounds(strokes).map_or(3.0, |(min, max)| {
                (max[0] - min[0]).max(1.0) / (max[1] - min[1]).max(1.0)
            }),
            Signature::Image { png } => {
                decode(png).map_or(3.0, |i| i.width() as f32 / i.height().max(1) as f32)
            }
        }
        .clamp(0.2, 20.0)
    }
}

fn bounds(strokes: &[Vec<[f32; 2]>]) -> Option<([f32; 2], [f32; 2])> {
    let mut points = strokes.iter().flatten();
    let first = *points.next()?;
    Some(points.fold((first, first), |(min, max), p| {
        (
            [min[0].min(p[0]), min[1].min(p[1])],
            [max[0].max(p[0]), max[1].max(p[1])],
        )
    }))
}

/// Draws the lines into a box `width` by `height` whose bottom left is the origin, `y` up.
pub(super) fn draw_strokes(strokes: &[Vec<[f32; 2]>], width: f32, height: f32) -> String {
    let Some((min, max)) = bounds(strokes) else {
        return String::new();
    };
    let (w, h) = ((max[0] - min[0]).max(1.0), (max[1] - min[1]).max(1.0));
    let pen = (height * 0.035).clamp(0.6, 2.2);
    let scale = ((width - pen).max(1.0) / w).min((height - pen).max(1.0) / h);
    let (left, bottom) = (pen / 2.0, pen / 2.0);
    let at = |p: [f32; 2]| {
        (
            left + (p[0] - min[0]) * scale,
            bottom + (max[1] - p[1]) * scale,
        )
    };
    let mut out = format!("q {INK} RG {INK} rg {pen:.2} w 1 J 1 j\n");
    for stroke in strokes {
        let points: Vec<(f32, f32)> = stroke.iter().map(|&p| at(p)).collect();
        let Some(&(x, y)) = points.first() else {
            continue;
        };
        let _ = writeln!(out, "{x:.2} {y:.2} m");
        if points.len() == 1 {
            let _ = writeln!(out, "{x:.2} {y:.2} l S");
            continue;
        }
        // Curves through the middle of each step, so a finger's corners come out smooth.
        let mut from = points[0];
        for pair in points.windows(2).skip(1) {
            let (c, next) = (pair[0], pair[1]);
            let to = ((c.0 + next.0) / 2.0, (c.1 + next.1) / 2.0);
            let a = (
                from.0 + (c.0 - from.0) * 2.0 / 3.0,
                from.1 + (c.1 - from.1) * 2.0 / 3.0,
            );
            let b = (
                to.0 + (c.0 - to.0) * 2.0 / 3.0,
                to.1 + (c.1 - to.1) * 2.0 / 3.0,
            );
            let _ = writeln!(
                out,
                "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c",
                a.0, a.1, b.0, b.1, to.0, to.1
            );
            from = to;
        }
        if let Some(&(x, y)) = points.last() {
            let _ = writeln!(out, "{x:.2} {y:.2} l S");
        }
    }
    out.push_str("Q\n");
    out
}

/// The pixels of a kept picture.
pub(super) fn decode(png: &str) -> Result<RgbaImage, ConvertError> {
    let bytes = STANDARD
        .decode(png)
        .map_err(|_| refused("the saved signature is damaged"))?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    reader.limits(limits(4_096));
    reader
        .decode()
        .map(|i| i.to_rgba8())
        .map_err(|_| refused("the saved signature is damaged"))
}

fn limits(edge: u32) -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(edge);
    limits.max_image_height = Some(edge);
    limits.max_alloc = Some(256 << 20);
    limits
}

/// A photo or scan of a signature on paper, made ready to stamp.
pub fn from_photo(bytes: &[u8]) -> Result<Signature, ConvertError> {
    if bytes.len() > MAX_PHOTO_BYTES {
        return Err(ConvertError::TooLarge("that picture is over 15 MB".into()));
    }
    let not_a_picture = |_| refused("that is not a picture HQ can read (use a PNG or JPEG)");
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(ConvertError::Io)?;
    reader.limits(limits(12_000));
    let mut decoder = reader.into_decoder().map_err(not_a_picture)?;
    let orientation = decoder.orientation().ok();
    let mut picture = image::DynamicImage::from_decoder(decoder).map_err(not_a_picture)?;
    if let Some(o) = orientation {
        picture.apply_orientation(o);
    }
    if picture.width() > 1_600 || picture.height() > 1_600 {
        picture = picture.thumbnail(1_600, 1_600);
    }
    let mut ink = picture.to_rgba8();
    clear_paper(&mut ink)?;
    let cut = cut_to_ink(&ink).ok_or_else(|| refused("no signature found in that picture"))?;
    let cut = if cut.width() > MAX_INK_WIDTH {
        let height = (cut.height() * MAX_INK_WIDTH / cut.width()).max(1);
        image::imageops::resize(
            &cut,
            MAX_INK_WIDTH,
            height,
            image::imageops::FilterType::Triangle,
        )
    } else {
        cut
    };
    let mut png = Cursor::new(Vec::new());
    cut.write_to(&mut png, ImageFormat::Png)
        .map_err(|e| ConvertError::Other(e.to_string()))?;
    Ok(Signature::Image {
        png: STANDARD.encode(png.into_inner()),
    })
}

fn light(p: &image::Rgba<u8>) -> u32 {
    (u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000
}

/// Makes the paper clear. How light the paper is is measured, since a phone photo of white paper
/// is often grey; ink fades in between, which keeps its edges smooth.
fn clear_paper(img: &mut RgbaImage) -> Result<(), ConvertError> {
    // A picture that already has clear parts is taken as cut out.
    if img.pixels().filter(|p| p[3] < 16).count() * 4 > (img.width() * img.height()) as usize {
        return Ok(());
    }
    let mut shades = [0u64; 256];
    for p in img.pixels() {
        shades[light(p).min(255) as usize] += 1;
    }
    let total: u64 = shades.iter().sum();
    let mut seen = 0;
    let paper = (0..256)
        .find(|&v| {
            seen += shades[v];
            seen * 2 >= total
        })
        .unwrap_or(255) as u32;
    if paper < 90 {
        return Err(refused(
            "that picture is too dark; photograph the signature on white paper",
        ));
    }
    let (solid, clear) = (paper * 55 / 100, paper * 82 / 100);
    for p in img.pixels_mut() {
        let v = light(p);
        let alpha = if v <= solid {
            255
        } else if v >= clear {
            0
        } else {
            (clear - v) * 255 / (clear - solid)
        };
        p[3] = (u32::from(p[3]) * alpha / 255) as u8;
    }
    Ok(())
}

fn cut_to_ink(img: &RgbaImage) -> Option<RgbaImage> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    let mut inked = 0u64;
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] > 96 {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            inked += 1;
        }
    }
    if inked < 50 || x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(image::imageops::crop_imm(img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image())
}
