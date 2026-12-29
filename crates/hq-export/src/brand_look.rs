//! What a brand kit gives a drawn file: colours by the job they do, the logo as pixels, the font
//! and the title style. Every writer (Word, PDF, slides, HTML) reads the same [`BrandLook`], so
//! the files of one company look like the same company made them.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hq_convert::brand::{BrandKit, TitleAlign, load_brand_kit, note_brand};
use hq_convert::types::ConvertError;

use crate::theme::{DEFAULT_ACCENT, clean_name, contrast_with_white, hex6, tint};

/// White text has to be readable on the colour that carries it.
const STRONG_CONTRAST: f64 = 4.0;
/// Large bold titles are readable in lighter colours than text is.
const TITLE_CONTRAST: f64 = 2.5;
/// A colour this close to white is a fill for cards and banded rows.
const PALE_CONTRAST: f64 = 1.25;
const MAX_LOGO_BYTES: u64 = 10 * 1024 * 1024;
const MAX_LOGO_PIXELS: u64 = 40_000_000;
/// A logo is never drawn larger than this many of its pixels to the inch allow, so a small file
/// stays sharp instead of being blown up.
const LOGO_PIXELS_PER_INCH: f64 = 150.0;

/// A logo ready to place: PNG bytes with the empty margin trimmed off, and its size in pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Logo {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Logo {
    fn load(path: &Path) -> Option<Self> {
        if std::fs::metadata(path).ok()?.len() > MAX_LOGO_BYTES {
            return None;
        }
        let bytes = std::fs::read(path).ok()?;
        let svg = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        Self::from_bytes(&if svg {
            crate::render::svg_logo_png(&bytes)?
        } else {
            bytes
        })
    }

    /// Decodes and re-encodes, so a writer that would choke on a damaged picture never sees one.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (w, h) = image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_LOGO_PIXELS {
            return None;
        }
        let mut picture = image::load_from_memory(bytes).ok()?.to_rgba8();
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        for (x, y, p) in picture.enumerate_pixels() {
            if p.0[3] > 8 {
                (left, top) = (left.min(x), top.min(y));
                (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
            }
        }
        if left >= right || top >= bottom {
            return None;
        }
        let trimmed =
            image::imageops::crop(&mut picture, left, top, right - left, bottom - top).to_image();
        let (width, height) = trimmed.dimensions();
        let mut png = Cursor::new(Vec::new());
        trimmed.write_to(&mut png, image::ImageFormat::Png).ok()?;
        Some(Logo {
            png: png.into_inner(),
            width,
            height,
        })
    }

    /// Width and height in centimetres that fit the box, keep the proportions and stay sharp.
    pub fn fit_cm(&self, max_width: f64, max_height: f64) -> (f64, f64) {
        let (w, h) = (f64::from(self.width), f64::from(self.height));
        let scale = (max_width / w)
            .min(max_height / h)
            .min(2.54 / LOGO_PIXELS_PER_INCH);
        (w * scale, h * scale)
    }
}

/// A brand as the writers use it. Colours are six hex digits with no `#`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrandLook {
    /// The name in the footer.
    pub name: String,
    /// The brand's own colour: the document title and shapes, never small text.
    pub main: String,
    /// Dark enough for white text: headings, table headers, the opening slide.
    pub strong: String,
    /// The pale fill behind every other table row.
    pub band: String,
    /// A thin line under a title, when the kit asks for one.
    pub title_rule: Option<String>,
    /// Titles in the middle, with the logo at the top left. Otherwise titles start at the left
    /// and a slide's logo is at the top right.
    pub centered: bool,
    pub font: Option<String>,
    /// The kit's own font files.
    pub font_dir: Option<PathBuf>,
    /// How to reach the company, a line each: the head of a letter, the foot of a one-pager and a
    /// cover page.
    pub contact: Vec<String>,
    /// The logo for white and pale backgrounds.
    pub logo: Option<Logo>,
    /// The logo for dark backgrounds. The other one is never put on a dark background instead.
    pub logo_dark: Option<Logo>,
}

impl BrandLook {
    /// The kit of `slug` in this vault, ready to draw with.
    pub fn load(vault: &Path, slug: &str) -> Result<Arc<Self>, ConvertError> {
        load_brand_kit(vault, slug).map(|kit| Arc::new(Self::from_kit(&kit)))
    }

    /// The kit of the brand a note is for (`suite_brand` in its frontmatter), `None` for a note
    /// that names none. A brand that cannot be read is an error, so nobody sends a plain file
    /// believing it carries the brand.
    pub fn of_note(vault: &Path, raw: &str) -> Result<Option<Arc<Self>>, ConvertError> {
        note_brand(raw)
            .map(|slug| {
                Self::load(vault, &slug).map_err(|e| {
                    ConvertError::Other(format!("the note's brand (`suite_brand`): {e}"))
                })
            })
            .transpose()
    }

    /// Reads the logo files, so this does disk work.
    pub fn from_kit(kit: &BrandKit) -> Self {
        let main = hex6(&kit.primary_color)
            .or_else(|| hex6(DEFAULT_ACCENT))
            .unwrap_or_else(|| "1F4E79".into());
        let others: Vec<String> = kit
            .secondary_colors
            .iter()
            .filter_map(|c| hex6(c))
            .collect();
        BrandLook {
            name: kit.name.trim().chars().take(60).collect(),
            strong: strong(&main, &others),
            band: others
                .iter()
                .find(|c| {
                    let k = contrast_with_white(c);
                    k > 1.01 && k <= PALE_CONTRAST
                })
                .cloned()
                .unwrap_or_else(|| tint(&main, 0.88)),
            title_rule: kit.title_rule.as_deref().and_then(hex6),
            centered: kit.title_align == TitleAlign::Center,
            font: clean_name(&kit.font),
            font_dir: kit.font_dir.clone(),
            contact: contact(&kit.contact),
            logo: kit.logo_light.as_deref().and_then(Logo::load),
            logo_dark: kit.logo_dark.as_deref().and_then(Logo::load),
            main,
        }
    }

    /// The colour of a large title: the brand's own, unless it is too pale to read on white.
    pub fn title_color(&self) -> &str {
        if contrast_with_white(&self.main) >= TITLE_CONTRAST {
            &self.main
        } else {
            &self.strong
        }
    }

    pub fn font_dirs(&self) -> Vec<PathBuf> {
        self.font_dir.iter().cloned().collect()
    }

    /// What a person would miss in a file of this brand: no logo, or (`drawn`, a PDF or a picture
    /// made here) a font this machine does not have.
    pub fn gaps(&self, drawn: bool) -> Vec<String> {
        let mut out = Vec::new();
        if self.logo.is_none() {
            out.push(format!(
                "The {} brand kit has no logo that can be read (`logo_light`), so the file carries only its colours and font.",
                self.name
            ));
        }
        if let Some(font) = self.font.as_ref().filter(|_| drawn)
            && !crate::render::has_font(font, &self.font_dirs())
        {
            out.push(format!(
                "The font {font} is not on this device, so the pages use another one. Put its .ttf files in the brand's `Branding/Fonts/` folder."
            ));
        }
        out
    }
}

/// Contact lines fit for a letterhead: at most six, one line of 90 characters each.
fn contact(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            l.chars()
                .filter(|c| !c.is_control())
                .take(90)
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .filter(|l| !l.is_empty())
        .take(6)
        .collect()
}

/// The brand's own colour when white text reads well on it, else the first of its other colours
/// that is dark enough, else its own colour darkened.
fn strong(main: &str, others: &[String]) -> String {
    if contrast_with_white(main) >= STRONG_CONTRAST {
        return main.to_string();
    }
    if let Some(c) = others
        .iter()
        .find(|c| contrast_with_white(c) >= STRONG_CONTRAST)
    {
        return c.clone();
    }
    let channel = |i: usize| f64::from(u8::from_str_radix(&main[i..i + 2], 16).unwrap_or(0));
    (1..20)
        .map(|step| {
            let keep = 1.0 - f64::from(step) * 0.05;
            let c = |i| (channel(i) * keep).round() as u8;
            format!("{:02X}{:02X}{:02X}", c(0), c(2), c(4))
        })
        .find(|c| contrast_with_white(c) >= STRONG_CONTRAST)
        .unwrap_or_else(|| "1F4E79".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: u32, h: u32, ink: (u32, u32, u32, u32)) -> Vec<u8> {
        let mut img = image::RgbaImage::new(w, h);
        for x in ink.0..ink.2 {
            for y in ink.1..ink.3 {
                img.put_pixel(x, y, image::Rgba([10, 120, 60, 255]));
            }
        }
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn colours_get_the_job_they_can_do() {
        let others = |c: &[&str]| c.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(strong("0B6E4F", &others(&["000000"])), "0B6E4F");
        assert_eq!(
            strong("30B040", &others(&["E0F5E3", "207A2C", "111111"])),
            "207A2C",
            "a light green cannot carry white text, so the kit's darker green does"
        );
        let darkened = strong("F5D90A", &[]);
        assert!(contrast_with_white(&darkened) >= STRONG_CONTRAST);
    }

    #[test]
    fn a_logo_loses_its_empty_margin_and_is_never_blown_up() {
        let logo = Logo::from_bytes(&picture(400, 200, (100, 50, 300, 150))).unwrap();
        assert_eq!((logo.width, logo.height), (200, 100));
        let (w, h) = logo.fit_cm(20.0, 20.0);
        assert!(
            (w - 200.0 / 150.0 * 2.54).abs() < 1e-6 && (w / h - 2.0).abs() < 1e-6,
            "{w} x {h}"
        );
        assert!((logo.fit_cm(2.0, 5.0).0 - 2.0).abs() < 1e-6);
        assert!(
            Logo::from_bytes(&picture(4, 4, (0, 0, 0, 0))).is_none(),
            "empty"
        );
        assert!(Logo::from_bytes(b"\x89PNG not really").is_none());
    }

    #[test]
    fn an_svg_logo_is_drawn_to_pixels() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("l.svg");
        std::fs::write(
            &path,
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><rect x="50" y="0" width="100" height="100" fill="#0b6e4f"/></svg>"##,
        )
        .unwrap();
        let logo = Logo::load(&path).unwrap();
        assert_eq!(
            logo.width, logo.height,
            "the clear sides are trimmed: {}x{}",
            logo.width, logo.height
        );
        assert!(logo.width >= 400);
    }
}
