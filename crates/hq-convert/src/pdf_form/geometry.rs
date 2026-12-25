//! From the page as shown to the page as the file stores it, and back.
//!
//! A PDF page measures up from its bottom left corner, may be cropped, and may be turned by a
//! quarter for showing. A person, and a model looking at a picture, measure down from the top left
//! of what they see. Only this module knows the difference.

use lopdf::{Dictionary, Document, Object, ObjectId};

use super::Area;

/// Parents followed before a page tree or field tree is taken to loop.
pub(super) const MAX_DEPTH: usize = 32;

/// A rectangle in the file's own coordinates: `[left, bottom, right, top]`.
pub(super) type Box4 = [f32; 4];

pub(super) fn number(o: &Object) -> Option<f32> {
    match o {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(r) => Some(*r as f32),
        _ => None,
    }
}

/// The object itself, following a reference.
pub(super) fn follow<'a>(doc: &'a Document, o: &'a Object) -> &'a Object {
    doc.dereference(o).map_or(o, |(_, inner)| inner)
}

/// A rectangle written in either corner order.
pub(super) fn rectangle(doc: &Document, o: &Object) -> Option<Box4> {
    let list = follow(doc, o).as_array().ok()?;
    let v: Vec<f32> = list.iter().filter_map(|n| number(follow(doc, n))).collect();
    let [a, b, c, d] = v[..] else { return None };
    v.iter()
        .all(|n| n.is_finite() && n.abs() < 1e6)
        .then(|| [a.min(c), b.min(d), a.max(c), b.max(d)])
}

/// `key` on a page or field, or on the nearest parent that has it.
pub(super) fn inherited<'a>(
    doc: &'a Document,
    mut dict: &'a Dictionary,
    key: &[u8],
) -> Option<&'a Object> {
    for _ in 0..MAX_DEPTH {
        if let Ok(found) = dict.get(key) {
            return Some(follow(doc, found));
        }
        let parent = dict.get(b"Parent").ok()?;
        dict = follow(doc, parent).as_dict().ok()?;
    }
    None
}

/// How one page is shown.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sheet {
    crop: Box4,
    /// 0, 90, 180 or 270: how far it is turned clockwise for showing.
    turn: i64,
}

impl Sheet {
    pub(super) fn of(doc: &Document, page: ObjectId) -> Self {
        let letter = [0.0, 0.0, 612.0, 792.0];
        let dict = doc.get_dictionary(page).ok();
        let get = |key: &[u8]| dict.and_then(|d| inherited(doc, d, key));
        let media = get(b"MediaBox")
            .and_then(|o| rectangle(doc, o))
            .filter(|b| b[2] - b[0] >= 1.0 && b[3] - b[1] >= 1.0)
            .unwrap_or(letter);
        // What is shown is the crop box as far as it lies on the paper.
        let crop = get(b"CropBox")
            .and_then(|o| rectangle(doc, o))
            .map(|c| {
                [
                    c[0].max(media[0]),
                    c[1].max(media[1]),
                    c[2].min(media[2]),
                    c[3].min(media[3]),
                ]
            })
            .filter(|c| c[2] - c[0] >= 1.0 && c[3] - c[1] >= 1.0)
            .unwrap_or(media);
        let turn = get(b"Rotate")
            .and_then(|o| o.as_i64().ok())
            .unwrap_or(0)
            .rem_euclid(360);
        Sheet {
            crop,
            turn: turn - turn % 90,
        }
    }

    /// Width and height as shown.
    pub(super) fn size(&self) -> (f32, f32) {
        let (w, h) = (self.crop[2] - self.crop[0], self.crop[3] - self.crop[1]);
        if self.turn % 180 == 0 { (w, h) } else { (h, w) }
    }

    /// The point of the file that is shown at `(x, y)`.
    pub(super) fn to_file(self, x: f32, y: f32) -> (f32, f32) {
        let [x0, y0, x1, y1] = self.crop;
        match self.turn {
            90 => (x0 + y, y0 + x),
            180 => (x1 - x, y0 + y),
            270 => (x1 - y, y1 - x),
            _ => (x0 + x, y1 - y),
        }
    }

    fn to_shown(self, fx: f32, fy: f32) -> (f32, f32) {
        let [x0, y0, x1, y1] = self.crop;
        match self.turn {
            90 => (fy - y0, fx - x0),
            180 => (x1 - fx, fy - y0),
            270 => (y1 - fy, x1 - fx),
            _ => (fx - x0, y1 - fy),
        }
    }

    /// Where a rectangle of the file is shown.
    pub(super) fn area(&self, b: Box4) -> Area {
        let (ax, ay) = self.to_shown(b[0], b[1]);
        let (bx, by) = self.to_shown(b[2], b[3]);
        Area {
            x: ax.min(bx),
            y: ay.min(by),
            width: (ax - bx).abs(),
            height: (ay - by).abs(),
        }
    }

    /// The `cm` numbers that make drawing upright on the page as shown, with its origin at the
    /// shown point `(x, y)`, `x` to the right and `y` **up**.
    pub(super) fn upright(&self, x: f32, y: f32) -> [f32; 6] {
        let (e, f) = self.to_file(x, y);
        match self.turn {
            90 => [0.0, 1.0, -1.0, 0.0, e, f],
            180 => [-1.0, 0.0, 0.0, -1.0, e, f],
            270 => [0.0, -1.0, 1.0, 0.0, e, f],
            _ => [1.0, 0.0, 0.0, 1.0, e, f],
        }
    }
}
