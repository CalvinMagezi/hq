//! Setting the fields, writing on the page and signing, and saving the result as a new file.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use lopdf::{Dictionary, Document, IncrementalDocument, Object, ObjectId, text_string};
use serde::Deserialize;
use serde_json::Value;

use super::fields::{self, Found, Widget, acro_form, is_widget};
use super::geometry::{Sheet, follow, number};
use super::signature::Signature;
use super::stamp::{self, Put};
use super::text::{self, draw, width, wrap};
use super::{Area, Kind, open, refused, with_room};
use crate::types::ConvertError;

/// Most places one call may write on.
const MAX_PLACEMENTS: usize = 500;
/// Longest value or line of words one place takes.
const MAX_TEXT: usize = 4_000;
/// Letter size for words put on a page when none is given.
const PAGE_SIZE: f32 = 11.0;
/// Below this, a value that had to shrink to fit is worth mentioning.
const SMALL: f32 = 6.0;

/// Something written on a page that has no field for it.
#[derive(Debug, Clone, Deserialize)]
pub struct Placement {
    /// Counted from 1.
    pub page: u32,
    pub x: f32,
    /// The line the words stand on; for a tick, the middle of the box.
    pub y: f32,
    #[serde(default)]
    pub text: Option<String>,
    /// Draw a tick instead of words.
    #[serde(default)]
    pub tick: bool,
    #[serde(default)]
    pub size: Option<f32>,
    /// Wrap the words to this width.
    #[serde(default)]
    pub width: Option<f32>,
}

/// Where a signature goes: a signature field by name, or a place on a page.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SignAt {
    #[serde(default)]
    pub field: Option<String>,
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub x: Option<f32>,
    /// The line to sign on.
    #[serde(default)]
    pub y: Option<f32>,
    #[serde(default)]
    pub width: Option<f32>,
    #[serde(default)]
    pub height: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct Request {
    /// Field name and the value for it.
    pub values: Vec<(String, Value)>,
    pub add: Vec<Placement>,
    pub sign: Vec<SignAt>,
    /// Keep the fields fillable. Otherwise what was filled becomes part of the page, so every
    /// reader and printer shows the same thing.
    pub keep_fields: bool,
}

#[derive(Debug)]
pub struct Filled {
    pub bytes: Vec<u8>,
    /// Pages that changed, counted from 1.
    pub pages: Vec<u32>,
    pub notes: Vec<String>,
}

struct Work<'a> {
    doc: Document,
    fields: Vec<Found>,
    font: Option<ObjectId>,
    notes: Vec<String>,
    pages: BTreeSet<u32>,
    signature: Option<&'a Signature>,
}

/// Fills `bytes` as asked. `signature` is used only for `request.sign`.
pub fn fill(
    bytes: &[u8],
    request: &Request,
    signature: Option<&Signature>,
) -> Result<Filled, ConvertError> {
    with_room(|| write_out(bytes, request, signature))
}

fn write_out(
    bytes: &[u8],
    request: &Request,
    signature: Option<&Signature>,
) -> Result<Filled, ConvertError> {
    if request.add.len() + request.sign.len() + request.values.len() > MAX_PLACEMENTS {
        return Err(refused("that is too much to write in one go"));
    }
    if !request.sign.is_empty() && signature.is_none() {
        return Err(refused("there is no signature to sign with"));
    }
    let mut doc = open(bytes)?;
    let was_locked = doc.was_encrypted();
    let signed = fields::digitally_signed(&doc);
    let before = signed.then(|| doc.clone());
    let annotations = fields::own_annotations(&mut doc);
    let found = fields::find(&doc, &annotations);
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut work = Work {
        doc,
        fields: found,
        font: None,
        notes: Vec::new(),
        pages: BTreeSet::new(),
        signature,
    };

    work.set_values(&request.values)?;
    let mut puts: BTreeMap<u32, Vec<Put>> = BTreeMap::new();
    work.written(&pages, &request.add, &mut puts)?;
    work.signed(&pages, &request.sign, &mut puts)?;
    work.tidy_form();

    let flatten = !request.keep_fields && !signed;
    if signed {
        work.notes.push(
            "This PDF already carries a digital signature, so it was added to and not rewritten; \
             the fields stay as fields."
                .into(),
        );
    }
    if flatten {
        for (i, ids) in annotations.iter().enumerate() {
            flatten_page(&mut work.doc, pages[i], ids)?;
        }
        if let Ok(catalog) = work.doc.catalog_mut() {
            catalog.remove(b"AcroForm");
        }
    }
    // What was added goes on top of what the fields showed.
    for (number, list) in &puts {
        stamp::onto_page(&mut work.doc, pages[*number as usize - 1], list)?;
    }

    let bytes = match before {
        Some(before) => add_to(bytes, before, &work.doc, was_locked)?,
        None => {
            // Rights a publisher granted to Adobe's reader no longer hold once the file changes,
            // and that reader complains if the grant stays.
            if let Ok(catalog) = work.doc.catalog_mut() {
                catalog.remove(b"Perms");
            }
            work.doc.prune_objects();
            let mut out = Vec::new();
            work.doc
                .save_to(&mut out)
                .map_err(|e| ConvertError::Other(format!("could not write the PDF: {e}")))?;
            out
        }
    };
    Ok(Filled {
        bytes,
        pages: work.pages.into_iter().collect(),
        notes: work.notes,
    })
}

/// The file as a reader that shows fields would show it: each field's look made part of its page.
/// For drawing a picture only, so a digital signature does not matter here.
pub(super) fn for_show(bytes: &[u8]) -> Result<Vec<u8>, ConvertError> {
    let mut doc = open(bytes)?;
    let annotations = fields::own_annotations(&mut doc);
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    for (i, ids) in annotations.iter().enumerate() {
        flatten_page(&mut doc, pages[i], ids)?;
    }
    let mut out = Vec::new();
    doc.save_to(&mut out)
        .map_err(|e| ConvertError::Other(format!("could not draw the PDF: {e}")))?;
    Ok(out)
}

/// Makes what a page's fields show part of the page and takes the fields off it.
fn flatten_page(
    doc: &mut Document,
    page: ObjectId,
    annotations: &[ObjectId],
) -> Result<(), ConvertError> {
    let widgets: Vec<ObjectId> = annotations
        .iter()
        .copied()
        .filter(|&id| is_widget(doc, id))
        .collect();
    if widgets.is_empty() {
        return Ok(());
    }
    let looks: Vec<Put> = widgets
        .iter()
        .filter_map(|&w| stamp::look_of(doc, w))
        .collect();
    let keep: Vec<Object> = annotations
        .iter()
        .filter(|id| !widgets.contains(id))
        .map(|&id| Object::Reference(id))
        .collect();
    if let Ok(dict) = doc.get_dictionary_mut(page) {
        if keep.is_empty() {
            dict.remove(b"Annots");
        } else {
            dict.set("Annots", Object::Array(keep));
        }
    }
    stamp::onto_page(doc, page, &looks)
}

/// Writes only what changed after the file as it came, so that the signature on it still holds.
fn add_to(
    bytes: &[u8],
    before: Document,
    after: &Document,
    was_locked: bool,
) -> Result<Vec<u8>, ConvertError> {
    if was_locked {
        return Err(refused(
            "this PDF is both locked and digitally signed; adding to it would break it",
        ));
    }
    let changed: Vec<(ObjectId, Object)> = after
        .objects
        .iter()
        .filter(|(id, object)| before.objects.get(id) != Some(object))
        .map(|(&id, object)| (id, object.clone()))
        .collect();
    let mut update = IncrementalDocument::create_from(bytes.to_vec(), before);
    for (id, object) in changed {
        update.new_document.set_object(id, object);
    }
    update.new_document.max_id = after.max_id;
    let mut out = Vec::new();
    update
        .save_to(&mut out)
        .map_err(|e| ConvertError::Other(format!("could not write the PDF: {e}")))?;
    Ok(out)
}

fn as_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(if *b { "Yes" } else { "No" }.into()),
        _ => None,
    }
}

fn truth(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "yes" | "true" | "on" | "x" | "1" | "tick" | "ticked" | "checked" => Some(true),
            "no" | "false" | "off" | "" | "0" | "unticked" | "unchecked" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

impl Work<'_> {
    /// The field with this name, or the only one whose name ends in it: forms made with Adobe's
    /// tools give names such as `form1[0].page1[0].surname[0]`.
    fn field(&self, name: &str) -> Option<usize> {
        if let Some(i) = self.fields.iter().position(|f| f.name == name) {
            return Some(i);
        }
        let tail = format!(".{name}");
        let mut near = self
            .fields
            .iter()
            .enumerate()
            .filter(|(_, f)| f.name.ends_with(&tail));
        match (near.next(), near.next()) {
            (Some((i, _)), None) => Some(i),
            _ => None,
        }
    }

    fn font(&mut self) -> ObjectId {
        *self.font.get_or_insert_with(|| stamp::font(&mut self.doc))
    }

    fn check_letters(&self, text: &str) -> Result<(), ConvertError> {
        if text.chars().count() > MAX_TEXT {
            return Err(refused("a value is too long"));
        }
        let missing = text::missing(text);
        if !missing.is_empty() {
            let list: String = missing.iter().take(20).collect();
            return Err(refused(format!(
                "these letters cannot be written yet: {list}"
            )));
        }
        Ok(())
    }

    fn set_values(&mut self, values: &[(String, Value)]) -> Result<(), ConvertError> {
        let unknown: Vec<&str> = values
            .iter()
            .filter(|(name, _)| self.field(name).is_none())
            .map(|(name, _)| name.as_str())
            .collect();
        if !unknown.is_empty() {
            return Err(refused(format!(
                "there is no field called {}. Look at the form for the names",
                unknown.join(", ")
            )));
        }
        for (name, value) in values {
            let Some(i) = self.field(name) else { continue };
            let field = self.fields[i].clone();
            if field.readonly() {
                return Err(refused(format!("`{}` is locked by the form", field.name)));
            }
            match field.kind {
                Kind::Signature => {
                    return Err(refused(format!(
                        "`{}` is a signature box; sign it instead",
                        field.name
                    )));
                }
                Kind::Checkbox | Kind::Radio => self.press(&field, value)?,
                Kind::Text | Kind::Choice => self.write(&field, value)?,
            }
            for w in &field.widgets {
                self.pages.insert(w.page as u32 + 1);
            }
        }
        Ok(())
    }

    /// A tick box or a group of buttons.
    fn press(&mut self, field: &Found, value: &Value) -> Result<(), ConvertError> {
        let options = field.options();
        // The chosen look: by its value, or "Yes" for the only kind of tick there is.
        let named = as_text(value).filter(|v| options.iter().any(|o| o == v));
        let chosen: Option<String> = match (named, field.kind) {
            (Some(v), _) => match field.choices.iter().position(|c| c.0 == v) {
                // With a list of values, the looks are numbered.
                Some(n) if field.widgets.iter().all(|w| w.on.as_deref() != Some(&v)) => {
                    Some(n.to_string())
                }
                _ => Some(v),
            },
            (None, Kind::Checkbox) => match truth(value) {
                Some(true) => Some(
                    field
                        .widgets
                        .iter()
                        .find_map(|w| w.on.clone())
                        .unwrap_or_else(|| "Yes".into()),
                ),
                Some(false) => None,
                None => {
                    return Err(refused(format!(
                        "`{}` is a tick box; give it true or false",
                        field.name
                    )));
                }
            },
            (None, _) if truth(value) == Some(false) => None,
            (None, _) => {
                return Err(refused(format!(
                    "`{}` takes one of: {}",
                    field.name,
                    options.join(", ")
                )));
            }
        };
        let off = Object::Name(b"Off".to_vec());
        for widget in &field.widgets {
            // A plain tick box can show on several pages at once, each drawn its own way.
            let own = match (&widget.on, &chosen) {
                (Some(on), Some(c)) if on == c => Some(on.clone()),
                (None, Some(c)) => Some(c.clone()),
                _ => None,
            };
            match &widget.on {
                None => self.draw_tick_box(widget, own.as_deref().unwrap_or("Yes"))?,
                Some(on) if own.is_some() && !stamp::look_works(&self.doc, widget.id, on) => {
                    self.draw_tick_box(widget, on)?;
                }
                Some(_) => {}
            }
            let state = own.map_or_else(|| off.clone(), |o| Object::Name(o.into_bytes()));
            self.widget_mut(widget.id)?.set("AS", state);
        }
        let value = chosen.map_or(off, |c| Object::Name(c.into_bytes()));
        self.widget_mut(field.id)?.set("V", value);
        Ok(())
    }

    fn widget_mut(&mut self, id: ObjectId) -> Result<&mut Dictionary, ConvertError> {
        self.doc
            .get_dictionary_mut(id)
            .map_err(|_| refused("a field of this form is damaged"))
    }

    /// For a tick box that came with no drawings of its own, or with ones that draw nothing. The
    /// empty box the form draws, if it draws one, stays under the tick.
    fn draw_tick_box(&mut self, widget: &Widget, on: &str) -> Result<(), ConvertError> {
        let [x0, y0, x1, y1] = widget.rect;
        let (w, h) = (x1 - x0, y1 - y0);
        let mut resources = Dictionary::new();
        let mut ops = String::new();
        let empty = match stamp::unticked(&self.doc, widget.id) {
            Some((id, bbox)) => {
                let (bw, bh) = ((bbox[2] - bbox[0]).abs(), (bbox[3] - bbox[1]).abs());
                if bw > 0.0 && bh > 0.0 {
                    let mut boxes = Dictionary::new();
                    boxes.set("Box", Object::Reference(id));
                    resources.set("XObject", boxes);
                    let _ = writeln!(ops, "q {:.4} 0 0 {:.4} 0 0 cm /Box Do Q", w / bw, h / bh);
                }
                id
            }
            None => stamp::drawing(&mut self.doc, w, h, String::new(), Dictionary::new()),
        };
        ops.push_str(&tick(w / 2.0, h / 2.0, w.min(h) * 0.8));
        let ticked = stamp::drawing(&mut self.doc, w, h, ops, resources);
        let mut states = Dictionary::new();
        states.set(on.as_bytes().to_vec(), Object::Reference(ticked));
        states.set("Off", Object::Reference(empty));
        let mut looks = Dictionary::new();
        looks.set("N", states);
        self.widget_mut(widget.id)?.set("AP", looks);
        Ok(())
    }

    /// A text box or a list.
    fn write(&mut self, field: &Found, value: &Value) -> Result<(), ConvertError> {
        let Some(mut given) = as_text(value) else {
            return Err(refused(format!("`{}` takes words", field.name)));
        };
        given = given.replace("\r\n", "\n").replace('\r', "\n");
        let mut shown = given.clone();
        if field.kind == Kind::Choice {
            match field.choices.iter().find(|c| c.0 == given || c.1 == given) {
                Some((stored, seen)) => {
                    given = stored.clone();
                    shown = seen.clone();
                }
                None if field.open_list() || given.is_empty() => {}
                None => {
                    return Err(refused(format!(
                        "`{}` takes one of: {}",
                        field.name,
                        field.options().join(", ")
                    )));
                }
            }
        }
        if let Some(most) = field.max_len
            && given.chars().count() > most as usize
        {
            return Err(refused(format!(
                "`{}` takes at most {most} letters",
                field.name
            )));
        }
        if !field.multiline() {
            shown = shown.replace('\n', " ");
        }
        self.check_letters(&shown)?;
        let font = self.font();
        for widget in &field.widgets {
            let turn = self
                .doc
                .get_dictionary(widget.id)
                .ok()
                .and_then(|d| d.get(b"MK").ok())
                .and_then(|m| follow(&self.doc, m).as_dict().ok())
                .and_then(|m| m.get(b"R").ok())
                .and_then(number)
                .map_or(0, |r| (r as i64).rem_euclid(360));
            let [x0, y0, x1, y1] = widget.rect;
            let (mut w, mut h) = (x1 - x0, y1 - y0);
            if turn == 90 || turn == 270 {
                std::mem::swap(&mut w, &mut h);
            }
            let (ops, size) = field_ops(field, &shown, w, h);
            if size < SMALL {
                let note = format!(
                    "`{}` is long for its box and was written very small; a shorter value would read better.",
                    field.name
                );
                if !self.notes.contains(&note) {
                    self.notes.push(note);
                }
            }
            let drawing = stamp::drawing(&mut self.doc, w, h, ops, stamp::with_font(font));
            let matrix: Option<[i64; 6]> = match turn {
                90 => Some([0, 1, -1, 0, 0, 0]),
                180 => Some([-1, 0, 0, -1, 0, 0]),
                270 => Some([0, -1, 1, 0, 0, 0]),
                _ => None,
            };
            if let Some(m) = matrix
                && let Ok(Object::Stream(s)) = self.doc.get_object_mut(drawing)
            {
                let m = m.iter().map(|&n| Object::Integer(n)).collect();
                s.dict.set("Matrix", Object::Array(m));
            }
            let mut looks = Dictionary::new();
            looks.set("N", Object::Reference(drawing));
            let dict = self.widget_mut(widget.id)?;
            dict.set("AP", looks);
            dict.remove(b"AS");
        }
        let dict = self.widget_mut(field.id)?;
        dict.set("V", text_string(&given));
        // Styled text and list positions would show the old value in some readers.
        dict.remove(b"RV");
        dict.remove(b"I");
        Ok(())
    }

    fn sheet_of(&self, pages: &[ObjectId], page: u32) -> Result<Sheet, ConvertError> {
        let id = (page as usize)
            .checked_sub(1)
            .and_then(|i| pages.get(i))
            .ok_or_else(|| {
                refused(format!(
                    "there is no page {page}; this PDF has {}",
                    pages.len()
                ))
            })?;
        Ok(Sheet::of(&self.doc, *id))
    }

    fn written(
        &mut self,
        pages: &[ObjectId],
        add: &[Placement],
        puts: &mut BTreeMap<u32, Vec<Put>>,
    ) -> Result<(), ConvertError> {
        for p in add {
            let sheet = self.sheet_of(pages, p.page)?;
            let (page_w, page_h) = sheet.size();
            if !(p.x.is_finite() && p.y.is_finite())
                || !(0.0..=page_w).contains(&p.x)
                || !(0.0..=page_h).contains(&p.y)
            {
                return Err(refused(format!(
                    "({}, {}) is off page {}, which is {page_w:.0} by {page_h:.0}",
                    p.x, p.y, p.page
                )));
            }
            let size = p.size.unwrap_or(PAGE_SIZE).clamp(4.0, 72.0);
            let words = p.text.as_deref().unwrap_or_default();
            if words.is_empty() && !p.tick {
                return Err(refused("each thing to add needs `text` or `tick`"));
            }
            self.check_letters(words)?;
            // The drawing is page sized with the origin at the bottom left as shown, so that
            // nothing is clipped.
            let mut ops = String::from("0 g\n");
            if p.tick {
                ops.push_str(&tick(
                    p.x,
                    page_h - p.y,
                    p.size.unwrap_or(10.0).clamp(4.0, 72.0),
                ));
            }
            let lines = match p.width {
                Some(room) if room >= size => wrap(words, size, room),
                _ => words.lines().map(str::to_string).collect(),
            };
            for (i, line) in lines.iter().enumerate() {
                let y = page_h - p.y - i as f32 * size * 1.15;
                draw(&mut ops, line, p.x, y, size);
            }
            let font = self.font();
            let drawing =
                stamp::drawing(&mut self.doc, page_w, page_h, ops, stamp::with_font(font));
            puts.entry(p.page).or_default().push(Put {
                place: sheet.upright(0.0, page_h),
                drawing,
            });
            self.pages.insert(p.page);
        }
        Ok(())
    }

    fn signed(
        &mut self,
        pages: &[ObjectId],
        sign: &[SignAt],
        puts: &mut BTreeMap<u32, Vec<Put>>,
    ) -> Result<(), ConvertError> {
        let Some(signature) = self.signature else {
            return Ok(());
        };
        for at in sign {
            let (page, area) = match &at.field {
                Some(name) => {
                    let field = self
                        .field(name)
                        .map(|i| &self.fields[i])
                        .ok_or_else(|| refused(format!("there is no field called {name}")))?;
                    let widget = &field.widgets[0];
                    let page = widget.page as u32 + 1;
                    (page, self.sheet_of(pages, page)?.area(widget.rect))
                }
                None => {
                    let (Some(page), Some(x), Some(y)) = (at.page, at.x, at.y) else {
                        return Err(refused(
                            "say where to sign: a signature field, or page, x and y",
                        ));
                    };
                    let (page_w, page_h) = self.sheet_of(pages, page)?.size();
                    if !(0.0..=page_w).contains(&x) || !(0.0..=page_h).contains(&y) {
                        return Err(refused(format!(
                            "({x}, {y}) is off page {page}, which is {page_w:.0} by {page_h:.0}"
                        )));
                    }
                    let shape = signature.shape();
                    let height = at.height.unwrap_or(36.0).clamp(10.0, 200.0);
                    let width = at
                        .width
                        .unwrap_or_else(|| (height * shape).min(180.0))
                        .clamp(20.0, 400.0);
                    let height = height.min(width / shape).max(8.0);
                    // A signature sits on its line with its tails just below.
                    let area = Area {
                        x,
                        y: y - height * 0.8,
                        width,
                        height,
                    };
                    (page, area)
                }
            };
            if area.width < 4.0 || area.height < 4.0 {
                return Err(refused("that signature box is too small to sign in"));
            }
            let sheet = self.sheet_of(pages, page)?;
            let drawing = stamp::signature(&mut self.doc, signature, area.width, area.height)?;
            puts.entry(page).or_default().push(Put {
                place: sheet.upright(area.x, area.y + area.height),
                drawing,
            });
            self.pages.insert(page);
        }
        Ok(())
    }

    /// Readers are told to show the drawings made here, not to remake them, and an XML copy of
    /// the form, which would still hold the old values, is dropped.
    fn tidy_form(&mut self) {
        let Some(form) = acro_form(&self.doc) else {
            return;
        };
        let mut form = form.clone();
        form.remove(b"XFA");
        form.remove(b"NeedAppearances");
        let place = self
            .doc
            .catalog()
            .ok()
            .and_then(|c| c.get(b"AcroForm").ok())
            .and_then(|f| f.as_reference().ok());
        match place {
            Some(id) => self.doc.set_object(id, form),
            None => {
                if let Ok(catalog) = self.doc.catalog_mut() {
                    catalog.set("AcroForm", form);
                }
            }
        }
    }
}

/// A tick `size` across with its middle at `(x, y)`, `y` up.
fn tick(x: f32, y: f32, size: f32) -> String {
    format!(
        "q 0 G {:.2} w 1 J 1 j {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S Q\n",
        (size * 0.14).max(0.8),
        x - size * 0.4,
        y + size * 0.02,
        x - size * 0.1,
        y - size * 0.3,
        x + size * 0.4,
        y + size * 0.36,
    )
}

/// The colour and letter size a field asks for. A size of 0 means "whatever fits".
fn default_look(look: &str) -> (String, f32) {
    let words: Vec<&str> = look.split_whitespace().collect();
    let mut colour = String::from("0 g");
    let mut size = 0.0;
    for (i, word) in words.iter().enumerate() {
        let operands = match *word {
            "g" => 1,
            "rg" => 3,
            "k" => 4,
            "Tf" if i >= 1 => {
                size = words[i - 1].parse::<f32>().unwrap_or(0.0).clamp(0.0, 200.0);
                continue;
            }
            _ => continue,
        };
        if i >= operands
            && words[i - operands..i]
                .iter()
                .all(|w| w.parse::<f32>().is_ok())
        {
            colour = format!("{} {word}", words[i - operands..i].join(" "));
        }
    }
    (colour, size)
}

/// The drawing of a text value in a box `w` by `h`, and the letter size used.
fn field_ops(field: &Found, value: &str, w: f32, h: f32) -> (String, f32) {
    let (colour, asked) = default_look(&field.look);
    let pad = 2.0_f32.min(w * 0.05);
    let room = (w - 2.0 * pad).max(1.0);
    let mut ops = format!("/Tx BMC\nq 0 0 {w:.2} {h:.2} re W n\n{colour}\n");
    let size;
    let align = |line: &str, size: f32| match field.align {
        1 => ((w - width(line, size)) / 2.0).max(pad),
        2 => (w - pad - width(line, size)).max(pad),
        _ => pad,
    };
    if field.comb() {
        let cells = field.max_len.unwrap_or(1).max(1);
        let cell = w / cells as f32;
        size = if asked > 0.0 {
            asked
        } else {
            (h * 0.65).min(cell * 1.4).clamp(4.0, 14.0)
        };
        let baseline = ((h - 0.72 * size) / 2.0).max(1.0);
        for (i, c) in value.chars().enumerate() {
            let c = c.to_string();
            let x = i as f32 * cell + (cell - width(&c, size)) / 2.0;
            draw(&mut ops, &c, x, baseline, size);
        }
    } else if field.multiline() {
        let mut s = if asked > 0.0 { asked } else { 11.0 };
        let mut lines = wrap(value, s, room);
        while s > 4.0 && lines.len() as f32 * s * 1.15 > h - 2.0 {
            s -= 0.5;
            lines = wrap(value, s, room);
        }
        size = s;
        for (i, line) in lines.iter().enumerate() {
            let y = h - 1.0 - size * 0.85 - i as f32 * size * 1.15;
            draw(&mut ops, line, align(line, size), y, size);
        }
    } else {
        let mut s = if asked > 0.0 {
            asked
        } else {
            (h * 0.65).clamp(4.0, 12.0)
        };
        let long = width(value, s);
        if long > room {
            s = (s * room / long).max(3.0);
        }
        size = s;
        let baseline = ((h - 0.72 * size) / 2.0).max(1.0);
        draw(&mut ops, value, align(value, size), baseline, size);
    }
    let _ = write!(ops, "Q\nEMC\n");
    (ops, size)
}

/// The value a field holds after filling, for tests and checks.
#[cfg(test)]
pub(super) fn stored(bytes: &[u8], name: &str) -> Option<String> {
    let mut doc = open(bytes).ok()?;
    let annotations = fields::own_annotations(&mut doc);
    let found = fields::find(&doc, &annotations);
    let field = found.iter().find(|f| f.name == name)?;
    let dict = doc.get_dictionary(field.id).ok()?;
    dict.get(b"V").ok().map(fields::text_of)
}
