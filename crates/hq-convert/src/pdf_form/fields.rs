//! Finding the fields of a form. A field is what has a name; its widgets are the boxes drawn on
//! pages. A plain field is both in one dictionary, a radio group is one field with many widgets.

use std::collections::{HashMap, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId, decode_text_string};

use super::Kind;
use super::geometry::{Box4, MAX_DEPTH, follow, inherited, rectangle};

/// Most widgets a form may have.
const MAX_WIDGETS: usize = 5_000;
const MAX_NAME: usize = 300;

const FF_READONLY: i64 = 1;
const FF_REQUIRED: i64 = 1 << 1;
const FF_MULTILINE: i64 = 1 << 12;
const FF_RADIO: i64 = 1 << 15;
const FF_PUSH: i64 = 1 << 16;
const FF_EDIT: i64 = 1 << 18;
const FF_COMB: i64 = 1 << 24;

#[derive(Debug, Clone)]
pub(super) struct Widget {
    pub id: ObjectId,
    /// Counted from 0.
    pub page: usize,
    pub rect: Box4,
    /// The name of the "ticked" look, for a button.
    pub on: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct Found {
    /// The dictionary that holds the value.
    pub id: ObjectId,
    pub name: String,
    pub kind: Kind,
    pub widgets: Vec<Widget>,
    pub flags: i64,
    /// The default appearance: font size and colour.
    pub look: String,
    /// 0 left, 1 centre, 2 right.
    pub align: i64,
    pub max_len: Option<u32>,
    /// What a list offers: what is stored, and what is shown.
    pub choices: Vec<(String, String)>,
    pub tooltip: Option<String>,
    pub value: String,
}

impl Found {
    pub(super) fn readonly(&self) -> bool {
        self.flags & FF_READONLY != 0
    }
    pub(super) fn required(&self) -> bool {
        self.flags & FF_REQUIRED != 0
    }
    pub(super) fn multiline(&self) -> bool {
        self.kind == Kind::Text && self.flags & FF_MULTILINE != 0
    }
    /// One letter to a cell.
    pub(super) fn comb(&self) -> bool {
        self.kind == Kind::Text && self.flags & FF_COMB != 0 && self.max_len.is_some()
    }
    /// A list that also takes what is typed.
    pub(super) fn open_list(&self) -> bool {
        self.flags & FF_EDIT != 0
    }

    /// The values that may be set on a button group or a list.
    pub(super) fn options(&self) -> Vec<String> {
        match self.kind {
            Kind::Radio | Kind::Checkbox if !self.choices.is_empty() => {
                self.choices.iter().map(|c| c.0.clone()).collect()
            }
            Kind::Radio => {
                let mut seen = HashSet::new();
                self.widgets
                    .iter()
                    .filter_map(|w| w.on.clone())
                    .filter(|on| seen.insert(on.clone()))
                    .collect()
            }
            Kind::Choice => self.choices.iter().map(|c| c.0.clone()).collect(),
            _ => Vec::new(),
        }
    }
}

pub(super) fn text_of(o: &Object) -> String {
    match o {
        Object::Name(n) => String::from_utf8_lossy(n).into_owned(),
        o => decode_text_string(o).unwrap_or_default(),
    }
}

fn str_of(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<String> {
    inherited(doc, dict, key).map(text_of)
}

/// Gives every annotation of every page an object of its own, so it can be changed and pointed at.
/// Returns them in page order.
pub(super) fn own_annotations(doc: &mut Document) -> Vec<Vec<ObjectId>> {
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut all = Vec::with_capacity(pages.len());
    let mut total = 0;
    for page in pages {
        let list: Vec<Object> = doc
            .get_dictionary(page)
            .ok()
            .and_then(|d| d.get(b"Annots").ok())
            .and_then(|a| follow(doc, a).as_array().ok())
            .cloned()
            .unwrap_or_default();
        let mut ids = Vec::new();
        let mut made = false;
        for item in list {
            if total >= MAX_WIDGETS {
                break;
            }
            total += 1;
            match item {
                Object::Reference(id) => ids.push(id),
                direct @ Object::Dictionary(_) => {
                    ids.push(doc.add_object(direct));
                    made = true;
                }
                _ => {}
            }
        }
        if made && let Ok(dict) = doc.get_dictionary_mut(page) {
            let refs = ids.iter().copied().map(Object::Reference).collect();
            dict.set("Annots", Object::Array(refs));
        }
        all.push(ids);
    }
    all
}

pub(super) fn is_widget(doc: &Document, id: ObjectId) -> bool {
    doc.get_dictionary(id).is_ok_and(|d| {
        d.get(b"Subtype")
            .and_then(Object::as_name)
            .is_ok_and(|n| n == b"Widget")
    })
}

/// The names of a button widget's looks, other than "Off".
fn on_state(doc: &Document, widget: &Dictionary) -> Option<String> {
    let looks = widget.get(b"AP").ok().map(|a| follow(doc, a))?;
    let normal = looks.as_dict().ok()?.get(b"N").ok()?;
    let states = follow(doc, normal).as_dict().ok()?;
    states
        .iter()
        .map(|(k, _)| String::from_utf8_lossy(k).into_owned())
        .find(|k| k != "Off")
}

fn choices(doc: &Document, dict: &Dictionary) -> Vec<(String, String)> {
    let Some(list) = inherited(doc, dict, b"Opt").and_then(|o| o.as_array().ok()) else {
        return Vec::new();
    };
    list.iter()
        .take(2_000)
        .map(|item| match follow(doc, item) {
            Object::Array(pair) if pair.len() == 2 => (
                text_of(follow(doc, &pair[0])),
                text_of(follow(doc, &pair[1])),
            ),
            single => (text_of(single), text_of(single)),
        })
        .collect()
}

/// The chain from a widget up to the top of the form, widget first.
fn chain(doc: &Document, widget: ObjectId) -> Vec<ObjectId> {
    let mut ids = vec![widget];
    let mut at = widget;
    while ids.len() < MAX_DEPTH {
        let parent = doc
            .get_dictionary(at)
            .and_then(|d| d.get(b"Parent"))
            .and_then(Object::as_reference);
        match parent {
            Ok(up) if !ids.contains(&up) => {
                ids.push(up);
                at = up;
            }
            _ => break,
        }
    }
    ids
}

/// Every field that shows on a page, in the order the pages list them.
pub(super) fn find(doc: &Document, annotations: &[Vec<ObjectId>]) -> Vec<Found> {
    let defaults = acro_form(doc);
    let default_look = defaults
        .and_then(|a| a.get(b"DA").ok())
        .map(|o| text_of(follow(doc, o)));
    let default_align = defaults
        .and_then(|a| a.get(b"Q").ok())
        .and_then(|o| follow(doc, o).as_i64().ok());

    let mut fields: Vec<Found> = Vec::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (page, ids) in annotations.iter().enumerate() {
        for &id in ids {
            if !is_widget(doc, id) {
                continue;
            }
            let Ok(dict) = doc.get_dictionary(id) else {
                continue;
            };
            let Some(rect) = dict.get(b"Rect").ok().and_then(|r| rectangle(doc, r)) else {
                continue;
            };
            let up = chain(doc, id);
            let parts: Vec<(ObjectId, String)> = up
                .iter()
                .filter_map(|&i| {
                    let t = doc.get_dictionary(i).ok()?.get(b"T").ok()?;
                    Some((i, text_of(follow(doc, t))))
                })
                .collect();
            // The nearest dictionary with a name is the field.
            let Some(&(owner, _)) = parts.first() else {
                continue;
            };
            let mut name: String = parts
                .iter()
                .rev()
                .map(|p| p.1.as_str())
                .collect::<Vec<_>>()
                .join(".");
            if name.len() > MAX_NAME {
                name = name.chars().take(MAX_NAME).collect();
            }
            let flags = inherited(doc, dict, b"Ff")
                .and_then(|o| o.as_i64().ok())
                .unwrap_or(0);
            let kind = match inherited(doc, dict, b"FT").and_then(|o| o.as_name().ok()) {
                Some(b"Tx") => Kind::Text,
                Some(b"Btn") if flags & FF_PUSH != 0 => continue,
                Some(b"Btn") if flags & FF_RADIO != 0 => Kind::Radio,
                Some(b"Btn") => Kind::Checkbox,
                Some(b"Ch") => Kind::Choice,
                Some(b"Sig") => Kind::Signature,
                _ => continue,
            };
            let widget = Widget {
                id,
                page,
                rect,
                on: matches!(kind, Kind::Checkbox | Kind::Radio)
                    .then(|| on_state(doc, dict))
                    .flatten(),
            };
            if let Some(&i) = by_name.get(&name) {
                fields[i].widgets.push(widget);
                continue;
            }
            let value = match kind {
                Kind::Signature => String::new(),
                _ => str_of(doc, dict, b"V").unwrap_or_default(),
            };
            let value = match (kind, value.as_str()) {
                (Kind::Checkbox | Kind::Radio, "Off") => String::new(),
                _ => value,
            };
            by_name.insert(name.clone(), fields.len());
            fields.push(Found {
                id: owner,
                name,
                kind,
                widgets: vec![widget],
                flags,
                look: str_of(doc, dict, b"DA")
                    .or_else(|| default_look.clone())
                    .unwrap_or_default(),
                align: inherited(doc, dict, b"Q")
                    .and_then(|o| o.as_i64().ok())
                    .or(default_align)
                    .unwrap_or(0),
                max_len: inherited(doc, dict, b"MaxLen")
                    .and_then(|o| o.as_i64().ok())
                    .filter(|n| (1..=10_000).contains(n))
                    .map(|n| n as u32),
                choices: choices(doc, dict),
                tooltip: str_of(doc, dict, b"TU").filter(|t| !t.trim().is_empty()),
                value,
            });
        }
    }
    fields
}

/// The form's own dictionary.
pub(super) fn acro_form(doc: &Document) -> Option<&Dictionary> {
    let form = doc.catalog().ok()?.get(b"AcroForm").ok()?;
    follow(doc, form).as_dict().ok()
}

/// Whether a signature field holds a digital signature, which a rewrite of the file would break.
/// The "usage rights" mark some government forms carry is not one.
pub(super) fn digitally_signed(doc: &Document) -> bool {
    doc.objects.values().any(|o| {
        let Ok(d) = o.as_dict() else { return false };
        d.get(b"FT")
            .and_then(Object::as_name)
            .is_ok_and(|t| t == b"Sig")
            && d.get(b"V")
                .ok()
                .is_some_and(|v| follow(doc, v).as_dict().is_ok())
    })
}
