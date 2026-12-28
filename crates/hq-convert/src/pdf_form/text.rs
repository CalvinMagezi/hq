//! Words as drawing instructions.
//!
//! What Helvetica can write is written as text, so it can be searched and copied. A letter it
//! lacks (ŋ in Luganda, for one) is drawn as the outline of a font HQ ships, so it reads right in
//! every viewer without putting a font in the file.

use std::fmt::Write as _;
use std::sync::OnceLock;

use super::widths::HELVETICA;

/// The resource name the drawing instructions use for Helvetica.
pub(super) const FONT: &str = "HQHelv";

/// The WinAnsi code of a letter.
fn code(c: char) -> Option<u8> {
    let special = match c {
        ' '..='~' | '\u{A0}'..='\u{FF}' => return Some(c as u8),
        '€' => 0x80,
        '‚' => 0x82,
        'ƒ' => 0x83,
        '„' => 0x84,
        '…' => 0x85,
        '†' => 0x86,
        '‡' => 0x87,
        'ˆ' => 0x88,
        '‰' => 0x89,
        'Š' => 0x8A,
        '‹' => 0x8B,
        'Œ' => 0x8C,
        'Ž' => 0x8E,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '˜' => 0x98,
        '™' => 0x99,
        'š' => 0x9A,
        '›' => 0x9B,
        'œ' => 0x9C,
        'ž' => 0x9E,
        'Ÿ' => 0x9F,
        _ => return None,
    };
    Some(special)
}

/// Whether a font can be borrowed from: it has ŋ and is upright and regular.
fn plain(face: &ttf_parser::Face<'_>) -> bool {
    face.glyph_index('ŋ').is_some() && !face.is_bold() && !face.is_italic()
}

/// A font with the letters Helvetica lacks. A computer takes one HQ ships, without serifs if it can,
/// so that a single borrowed letter does not stand out.
#[cfg(not(target_os = "android"))]
fn borrowed_face() -> Option<ttf_parser::Face<'static>> {
    let faces = || typst_assets::fonts().filter_map(|data| ttf_parser::Face::parse(data, 0).ok());
    faces()
        .find(|f| plain(f) && f.is_monospaced())
        .or_else(|| faces().find(|f| plain(f)))
}

/// A phone takes one of its own: the build leaves HQ's fonts out.
#[cfg(target_os = "android")]
fn borrowed_face() -> Option<ttf_parser::Face<'static>> {
    face_in(std::path::Path::new("/system/fonts"))
}

/// Where Android keeps fonts that have these letters, the closest to Helvetica first.
#[cfg(any(target_os = "android", test))]
const PHONE_FONTS: &[&str] = &[
    "Roboto-Regular.ttf",
    "NotoSans-Regular.ttf",
    "DroidSansMono.ttf",
];

/// The first of [`PHONE_FONTS`] in `dir` that can be borrowed from. Its bytes stay for as long as
/// the program runs: it is read once.
#[cfg(any(target_os = "android", test))]
fn face_in(dir: &std::path::Path) -> Option<ttf_parser::Face<'static>> {
    let data = PHONE_FONTS
        .iter()
        .filter_map(|name| std::fs::read(dir.join(name)).ok())
        .find(|data| ttf_parser::Face::parse(data, 0).is_ok_and(|face| plain(&face)))?;
    ttf_parser::Face::parse(Box::leak(data.into_boxed_slice()), 0).ok()
}

fn outline_face() -> Option<&'static ttf_parser::Face<'static>> {
    static FACE: OnceLock<Option<ttf_parser::Face<'static>>> = OnceLock::new();
    FACE.get_or_init(borrowed_face).as_ref()
}

/// Borrowed letters are drawn a little narrower, to sit with Helvetica's.
const SQUEEZE: f32 = 0.92;

/// How wide one letter is at a letter size.
fn advance(c: char, size: f32) -> f32 {
    if let Some(c) = code(c) {
        return f32::from(HELVETICA[usize::from(c)]) * size / 1000.0;
    }
    outline_face()
        .and_then(|face| {
            let units = face.glyph_hor_advance(face.glyph_index(c)?)?;
            Some(f32::from(units) * SQUEEZE * size / f32::from(face.units_per_em()))
        })
        .unwrap_or(size * 0.5)
}

/// Letters no font here can draw, so the caller can say so.
pub(super) fn missing(s: &str) -> Vec<char> {
    let face = outline_face();
    let mut out: Vec<char> = s
        .chars()
        .filter(|&c| {
            !c.is_whitespace()
                && code(c).is_none()
                && face.is_none_or(|f| f.glyph_index(c).is_none())
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// How wide a line is at a letter size.
pub(super) fn width(s: &str, size: f32) -> f32 {
    s.chars().map(|c| advance(c, size)).sum()
}

/// Writes one line with its baseline starting at `(x, y)`. The fill colour is whatever is set.
pub(super) fn draw(out: &mut String, s: &str, x: f32, y: f32, size: f32) {
    if s.is_empty() {
        return;
    }
    let borrowed = s.chars().any(|c| code(c).is_none());
    if borrowed {
        // Says what the line reads, for copying and searching.
        out.push_str("/Span <</ActualText <FEFF");
        for unit in s.encode_utf16() {
            let _ = write!(out, "{unit:04X}");
        }
        out.push_str(">>> BDC\n");
    }
    let mut at = x;
    let mut run = Vec::new();
    let mut run_at = x;
    let flush = |out: &mut String, run: &mut Vec<u8>, from: f32| {
        if run.is_empty() {
            return;
        }
        let _ = write!(out, "BT /{FONT} {size:.2} Tf {from:.2} {y:.2} Td <");
        for c in run.drain(..) {
            let _ = write!(out, "{c:02X}");
        }
        out.push_str("> Tj ET\n");
    };
    for c in s.chars() {
        if let Some(c) = code(c) {
            if run.is_empty() {
                run_at = at;
            }
            run.push(c);
        } else {
            flush(out, &mut run, run_at);
            outline(out, c, at, y, size);
        }
        at += advance(c, size);
    }
    flush(out, &mut run, run_at);
    if borrowed {
        out.push_str("EMC\n");
    }
}

fn outline(out: &mut String, c: char, x: f32, y: f32, size: f32) {
    let Some(face) = outline_face() else { return };
    let Some(glyph) = face.glyph_index(c) else {
        return;
    };
    let scale = size / f32::from(face.units_per_em());
    let mut pen = Pen {
        out: &mut *out,
        x,
        y,
        scale,
        last: (0.0, 0.0),
        drew: false,
    };
    face.outline_glyph(glyph, &mut pen);
    if pen.drew {
        out.push_str("f\n");
    }
}

struct Pen<'a> {
    out: &'a mut String,
    x: f32,
    y: f32,
    scale: f32,
    /// In font units.
    last: (f32, f32),
    drew: bool,
}

impl Pen<'_> {
    fn point(&mut self, x: f32, y: f32) {
        let _ = write!(
            self.out,
            "{:.2} {:.2} ",
            self.x + x * self.scale * SQUEEZE,
            self.y + y * self.scale
        );
        self.drew = true;
    }
}

impl ttf_parser::OutlineBuilder for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.point(x, y);
        self.out.push_str("m\n");
        self.last = (x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.point(x, y);
        self.out.push_str("l\n");
        self.last = (x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (px, py) = self.last;
        self.curve_to(
            px + (cx - px) * 2.0 / 3.0,
            py + (cy - py) * 2.0 / 3.0,
            x + (cx - x) * 2.0 / 3.0,
            y + (cy - y) * 2.0 / 3.0,
            x,
            y,
        );
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.point(ax, ay);
        self.point(bx, by);
        self.point(x, y);
        self.out.push_str("c\n");
        self.last = (x, y);
    }
    fn close(&mut self) {
        self.out.push_str("h\n");
    }
}

/// Breaks words into lines no wider than `room`. A word longer than a line is cut.
pub(super) fn wrap(text: &str, size: f32, room: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let mut joined = line.clone();
            if !joined.is_empty() {
                joined.push(' ');
            }
            joined.push_str(word);
            if width(&joined, size) <= room {
                line = joined;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            for c in word.chars() {
                let mut longer = line.clone();
                longer.push(c);
                if !line.is_empty() && width(&longer, size) > room {
                    lines.push(std::mem::replace(&mut line, c.to_string()));
                } else {
                    line = longer;
                }
            }
        }
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod phone_font_tests {
    use super::*;

    /// What a phone does: no fonts in the program, only a font folder.
    #[test]
    fn a_phone_borrows_from_its_own_fonts() {
        let dir = tempfile::tempdir().unwrap();
        assert!(face_in(dir.path()).is_none(), "an empty folder has none");

        // A file that is no font is passed over for the next name.
        std::fs::write(dir.path().join(PHONE_FONTS[0]), b"not a font").unwrap();
        let data = typst_assets::fonts()
            .find(|data| ttf_parser::Face::parse(data, 0).is_ok_and(|f| plain(&f)))
            .unwrap();
        std::fs::write(dir.path().join(PHONE_FONTS[2]), data).unwrap();

        let face = face_in(dir.path()).unwrap();
        assert!(face.glyph_index('ŋ').is_some());
    }
}
