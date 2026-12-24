//! The fonts the canvas draws with, and how wide words are in them.
//!
//! Inter (SIL Open Font Licence, `assets/fonts/INTER-LICENSE.txt`), cut to Latin, punctuation,
//! currency signs and arrows, is built in, so a canvas looks the same on a phone and a server with
//! no fonts installed. Text outside that set falls back to the system's fonts, which are only read
//! when a canvas actually needs them: scanning them is slow on a phone.

use std::sync::{Arc, OnceLock};

use resvg::usvg::fontdb;

pub(crate) const FAMILY: &str = "Inter";

const FACES: [(u16, &[u8]); 4] = [
    (400, include_bytes!("../assets/fonts/Inter-Regular.otf")),
    (500, include_bytes!("../assets/fonts/Inter-Medium.otf")),
    (600, include_bytes!("../assets/fonts/Inter-SemiBold.otf")),
    (700, include_bytes!("../assets/fonts/Inter-Bold.otf")),
];

/// The built-in weight nearest to `weight`.
pub(crate) fn nearest_weight(weight: u16) -> u16 {
    FACES
        .iter()
        .map(|(w, _)| *w)
        .min_by_key(|w| w.abs_diff(weight))
        .unwrap_or(400)
}

fn face(weight: u16) -> &'static rustybuzz::Face<'static> {
    static PARSED: OnceLock<Vec<(u16, rustybuzz::Face<'static>)>> = OnceLock::new();
    let faces = PARSED.get_or_init(|| {
        FACES
            .iter()
            .map(|(w, bytes)| {
                let face = rustybuzz::Face::from_slice(bytes, 0).expect("a built-in font");
                (*w, face)
            })
            .collect()
    });
    let want = nearest_weight(weight);
    &faces
        .iter()
        .find(|(w, _)| *w == want)
        .unwrap_or(&faces[0])
        .1
}

/// Whether the built-in font can draw every character of `text`.
pub(crate) fn covers(text: &str) -> bool {
    let face = face(400);
    text.chars()
        .filter(|c| !c.is_control())
        .all(|c| face.glyph_index(c).is_some())
}

/// How wide one line of `text` is at `size`.
pub(crate) fn width(text: &str, size: f32, weight: u16) -> f32 {
    let face = face(weight);
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let glyphs = rustybuzz::shape(face, &[], buffer);
    let units: i32 = glyphs.glyph_positions().iter().map(|p| p.x_advance).sum();
    units as f32 * size / face.units_per_em() as f32
}

fn built_in() -> fontdb::Database {
    let mut db = fontdb::Database::new();
    for (_, bytes) in FACES {
        db.load_font_data(bytes.to_vec());
    }
    db.set_sans_serif_family(FAMILY);
    db
}

/// The font set the renderer reads: the built-in faces, plus the system's when `everything`.
pub(crate) fn database(everything: bool) -> Arc<fontdb::Database> {
    static SMALL: OnceLock<Arc<fontdb::Database>> = OnceLock::new();
    static FULL: OnceLock<Arc<fontdb::Database>> = OnceLock::new();
    if !everything {
        return SMALL.get_or_init(|| Arc::new(built_in())).clone();
    }
    FULL.get_or_init(|| {
        let mut db = built_in();
        db.load_system_fonts();
        // `fontdb` knows no Android location.
        #[cfg(target_os = "android")]
        for dir in ["/system/fonts", "/product/fonts"] {
            db.load_fonts_dir(dir);
        }
        db.set_sans_serif_family(FAMILY);
        Arc::new(db)
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_measured_and_heavier_ones_are_wider() {
        let regular = width("Continue", 14.0, 400);
        let bold = width("Continue", 14.0, 700);
        assert!(regular > 40.0 && regular < 70.0, "{regular}");
        assert!(bold > regular);
        assert!(covers("UGX 25,000 → Kampala · “ok”"));
        assert!(!covers("日本語"));
    }

    #[test]
    fn every_weight_is_found_by_the_renderer_under_one_family() {
        let db = database(false);
        for (weight, _) in FACES {
            let id = db
                .query(&fontdb::Query {
                    families: &[fontdb::Family::Name(FAMILY)],
                    weight: fontdb::Weight(weight),
                    ..Default::default()
                })
                .expect("a face");
            assert_eq!(db.face(id).unwrap().weight.0, weight);
        }
    }
}
