//! Putting drawings onto pages: the shared font, pictures of words, and the signature.

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use super::geometry::{follow, inherited, number};
use super::signature::{Signature, decode, draw_strokes};
use super::text::FONT;
use crate::types::ConvertError;

fn real(v: f32) -> Object {
    Object::Real(f64::from(v))
}

fn numbers(v: &[f32]) -> Object {
    Object::Array(v.iter().map(|&n| real(n)).collect())
}

/// The one Helvetica every drawing shares.
pub(super) fn font(doc: &mut Document) -> ObjectId {
    let mut font = Dictionary::new();
    font.set("Type", Object::Name(b"Font".to_vec()));
    font.set("Subtype", Object::Name(b"Type1".to_vec()));
    font.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
    font.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
    doc.add_object(font)
}

/// A reusable drawing `width` by `height`.
pub(super) fn drawing(
    doc: &mut Document,
    width: f32,
    height: f32,
    ops: String,
    resources: Dictionary,
) -> ObjectId {
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"XObject".to_vec()));
    dict.set("Subtype", Object::Name(b"Form".to_vec()));
    dict.set("BBox", numbers(&[0.0, 0.0, width, height]));
    dict.set("Resources", resources);
    let mut stream = Stream::new(dict, ops.into_bytes());
    // Left as written when it cannot be packed.
    let _ = stream.compress();
    doc.add_object(stream)
}

/// Resources that let a drawing write words.
pub(super) fn with_font(font: ObjectId) -> Dictionary {
    let mut fonts = Dictionary::new();
    fonts.set(FONT, Object::Reference(font));
    let mut resources = Dictionary::new();
    resources.set("Font", fonts);
    resources
}

/// The signature as a drawing `width` by `height`.
pub(super) fn signature(
    doc: &mut Document,
    signature: &Signature,
    width: f32,
    height: f32,
) -> Result<ObjectId, ConvertError> {
    let png = match signature {
        Signature::Strokes { strokes, .. } => {
            let ops = draw_strokes(strokes, width, height);
            return Ok(drawing(doc, width, height, ops, Dictionary::new()));
        }
        Signature::Image { png } => png,
    };
    let picture = decode(png)?;
    let (w, h) = picture.dimensions();
    let (mut colour, mut alpha) = (Vec::new(), Vec::new());
    for p in picture.pixels() {
        colour.extend_from_slice(&p.0[..3]);
        alpha.push(p[3]);
    }
    let image = |space: &str, data: Vec<u8>, mask: Option<ObjectId>| {
        let mut dict = Dictionary::new();
        dict.set("Type", Object::Name(b"XObject".to_vec()));
        dict.set("Subtype", Object::Name(b"Image".to_vec()));
        dict.set("Width", i64::from(w));
        dict.set("Height", i64::from(h));
        dict.set("ColorSpace", Object::Name(space.as_bytes().to_vec()));
        dict.set("BitsPerComponent", 8);
        if let Some(mask) = mask {
            dict.set("SMask", Object::Reference(mask));
        }
        let mut stream = Stream::new(dict, data);
        let _ = stream.compress();
        stream
    };
    let mask = doc.add_object(image("DeviceGray", alpha, None));
    let ink = doc.add_object(image("DeviceRGB", colour, Some(mask)));
    let mut pictures = Dictionary::new();
    pictures.set("Ink", Object::Reference(ink));
    let mut resources = Dictionary::new();
    resources.set("XObject", pictures);
    // Fitted inside, keeping its shape, standing on the bottom.
    let scale = (width / w as f32).min(height / h as f32);
    let ops = format!(
        "q {:.3} 0 0 {:.3} 0 0 cm /Ink Do Q\n",
        w as f32 * scale,
        h as f32 * scale
    );
    Ok(drawing(doc, width, height, ops, resources))
}

/// A drawing to put on a page: the `cm` that places it and the object to run.
#[derive(Debug, Clone, Copy)]
pub(super) struct Put {
    pub place: [f32; 6],
    pub drawing: ObjectId,
}

/// Runs each drawing on top of the page, in order, leaving what was there untouched.
pub(super) fn onto_page(
    doc: &mut Document,
    page: ObjectId,
    puts: &[Put],
) -> Result<(), ConvertError> {
    if puts.is_empty() {
        return Ok(());
    }
    let dict = doc
        .get_dictionary(page)
        .map_err(|_| super::refused("a page of this PDF is damaged"))?;
    // A page may inherit what it draws with; it gets its own copy before anything is added.
    let mut resources = inherited(doc, dict, b"Resources")
        .and_then(|r| r.as_dict().ok())
        .cloned()
        .unwrap_or_default();
    let mut drawings = resources
        .get(b"XObject")
        .ok()
        .and_then(|x| follow(doc, x).as_dict().ok())
        .cloned()
        .unwrap_or_default();
    let mut ops = String::from("Q\n");
    let mut next = 0;
    for put in puts {
        let name = loop {
            next += 1;
            let name = format!("HQd{next}");
            if drawings.get(name.as_bytes()).is_err() {
                break name;
            }
        };
        drawings.set(name.as_bytes().to_vec(), Object::Reference(put.drawing));
        let [a, b, c, d, e, f] = put.place;
        ops.push_str(&format!(
            "q {a:.4} {b:.4} {c:.4} {d:.4} {e:.3} {f:.3} cm /{name} Do Q\n"
        ));
    }
    resources.set("XObject", drawings);

    let contents = dict.get(b"Contents").ok().cloned();
    let mut streams = vec![Object::Reference(
        doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec())),
    )];
    match contents {
        Some(Object::Array(list)) => streams.extend(list),
        Some(Object::Reference(id)) => match doc.get_object(id) {
            Ok(Object::Array(list)) => streams.extend(list.clone()),
            _ => streams.push(Object::Reference(id)),
        },
        _ => {}
    }
    let mut tail = Stream::new(Dictionary::new(), ops.into_bytes());
    let _ = tail.compress();
    streams.push(Object::Reference(doc.add_object(tail)));
    let dict = doc
        .get_dictionary_mut(page)
        .map_err(|_| super::refused("a page of this PDF is damaged"))?;
    dict.set("Contents", Object::Array(streams));
    dict.set("Resources", resources);
    Ok(())
}

/// Whether the look a button shows when chosen can be drawn. Some generators write one that
/// asks for a font without naming it, so that the tick never appears.
pub(super) fn look_works(doc: &Document, widget: ObjectId, state: &str) -> bool {
    let stream = || {
        let dict = doc.get_dictionary(widget).ok()?;
        let looks = follow(doc, dict.get(b"AP").ok()?).as_dict().ok()?;
        let states = follow(doc, looks.get(b"N").ok()?).as_dict().ok()?;
        follow(doc, states.get(state.as_bytes()).ok()?)
            .as_stream()
            .ok()
    };
    let Some(stream) = stream() else { return false };
    let Ok(ops) = stream.decompressed_content_with_limit(1 << 20) else {
        // Not packed.
        return stream.dict.get(b"Filter").is_err() && names_fonts(doc, stream, &stream.content);
    };
    names_fonts(doc, stream, &ops)
}

/// The drawing a button shows when it is not chosen, with its bounds.
pub(super) fn unticked(doc: &Document, widget: ObjectId) -> Option<(ObjectId, [f32; 4])> {
    let dict = doc.get_dictionary(widget).ok()?;
    let looks = follow(doc, dict.get(b"AP").ok()?).as_dict().ok()?;
    let states = follow(doc, looks.get(b"N").ok()?).as_dict().ok()?;
    let id = states.get(b"Off").ok()?.as_reference().ok()?;
    let stream = doc.get_object(id).ok()?.as_stream().ok()?;
    let bbox = super::geometry::rectangle(doc, stream.dict.get(b"BBox").ok()?)?;
    stream
        .dict
        .get(b"Subtype")
        .and_then(Object::as_name)
        .is_ok_and(|n| n == b"Form")
        .then_some((id, bbox))
}

/// Whether every font the drawing asks for is in its resources.
fn names_fonts(doc: &Document, stream: &Stream, ops: &[u8]) -> bool {
    let fonts = stream
        .dict
        .get(b"Resources")
        .ok()
        .and_then(|r| follow(doc, r).as_dict().ok())
        .and_then(|r| r.get(b"Font").ok())
        .and_then(|f| follow(doc, f).as_dict().ok());
    let words: Vec<&[u8]> = ops
        .split(|b| b.is_ascii_whitespace())
        .filter(|w| !w.is_empty())
        .collect();
    words.windows(3).filter(|w| w[2] == b"Tf").all(|w| {
        w[0].strip_prefix(b"/")
            .is_some_and(|name| fonts.is_some_and(|f| f.get(name).is_ok()))
    })
}

/// Where a widget's current look goes on the page, so that it can stay after the field is gone.
pub(super) fn look_of(doc: &mut Document, widget: ObjectId) -> Option<Put> {
    let dict = doc.get_dictionary(widget).ok()?;
    let flags = dict
        .get(b"F")
        .ok()
        .and_then(|f| f.as_i64().ok())
        .unwrap_or(0);
    // Hidden, or not for showing.
    if flags & (1 << 1 | 1 << 5) != 0 {
        return None;
    }
    let rect = super::geometry::rectangle(doc, dict.get(b"Rect").ok()?)?;
    let looks = follow(doc, dict.get(b"AP").ok()?).as_dict().ok()?;
    let mut normal = looks.get(b"N").ok()?.clone();
    if let Ok(states) = follow(doc, &normal).as_dict() {
        let state = dict
            .get(b"AS")
            .ok()
            .and_then(|s| s.as_name().ok())
            .unwrap_or(b"Off");
        normal = states.get(state).ok()?.clone();
    }
    let id = normal.as_reference().ok()?;
    let stream = doc.get_object(id).ok()?.as_stream().ok()?;
    let list = |key: &[u8]| -> Option<Vec<f32>> {
        let a = follow(doc, stream.dict.get(key).ok()?).as_array().ok()?;
        Some(a.iter().filter_map(number).collect())
    };
    let bbox = list(b"BBox").filter(|b| b.len() == 4)?;
    let m = list(b"Matrix")
        .filter(|m| m.len() == 6)
        .unwrap_or_else(|| vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    // The box the drawing's own matrix gives, which is stretched onto the widget's rectangle.
    let corners = [
        (bbox[0], bbox[1]),
        (bbox[2], bbox[1]),
        (bbox[0], bbox[3]),
        (bbox[2], bbox[3]),
    ]
    .map(|(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]));
    let low = |f: fn(f32, f32) -> f32, pick: fn(&(f32, f32)) -> f32| {
        corners.iter().map(pick).fold(pick(&corners[0]), f)
    };
    let (x0, x1) = (low(f32::min, |c| c.0), low(f32::max, |c| c.0));
    let (y0, y1) = (low(f32::min, |c| c.1), low(f32::max, |c| c.1));
    if x1 - x0 < 0.01 || y1 - y0 < 0.01 {
        return None;
    }
    let (sx, sy) = (
        (rect[2] - rect[0]) / (x1 - x0),
        (rect[3] - rect[1]) / (y1 - y0),
    );
    // A drawing may lean on the form's shared fonts, which go away with the form.
    let shared = super::fields::acro_form(doc)
        .and_then(|a| a.get(b"DR").ok())
        .cloned();
    // Some files leave these two out, and a page may only run a drawing that says what it is.
    if let Ok(Object::Stream(stream)) = doc.get_object_mut(id) {
        stream.dict.set("Type", Object::Name(b"XObject".to_vec()));
        stream.dict.set("Subtype", Object::Name(b"Form".to_vec()));
        if let Some(shared) = shared
            && stream.dict.get(b"Resources").is_err()
        {
            stream.dict.set("Resources", shared);
        }
    }
    Some(Put {
        place: [sx, 0.0, 0.0, sy, rect[0] - x0 * sx, rect[1] - y0 * sy],
        drawing: id,
    })
}
