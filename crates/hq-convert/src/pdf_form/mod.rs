//! Filling in and signing PDF forms, on the device.
//!
//! Two kinds of form arrive. One has real fields (AcroForm): its boxes are named, and HQ sets
//! their values. The other is only a page to write on (a flat or scanned form): HQ places words,
//! ticks and the owner's signature where it is told to. Both end as a new PDF; the file that came
//! in is never changed.
//!
//! Every place here is in points from the **top left of the page as shown**, `y` going down,
//! whatever way the page is turned or cropped inside the file ([`geometry`]).

mod fields;
mod fill;
mod geometry;
mod look;
mod signature;
mod stamp;
mod text;
mod widths;

#[cfg(test)]
mod tests;

use serde::Serialize;

pub use fill::{Filled, Placement, Request, SignAt, fill};
pub use look::{Marks, inspect, render_page};
pub use signature::{Signature, from_photo};

use lopdf::Document;

use crate::ingest::pdf_limits;
use crate::types::ConvertError;

/// Largest PDF that is opened.
pub const MAX_BYTES: usize = 25 * 1024 * 1024;
/// Most pages a form may have.
pub const MAX_PAGES: usize = 200;

/// A place on a page: points from the top left of the page as shown.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// What kind of answer a field takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Checkbox,
    /// Pick one of several buttons.
    Radio,
    /// Pick from a list.
    Choice,
    /// A box for a signature.
    Signature,
}

/// One field of a form.
#[derive(Debug, Clone, Serialize)]
pub struct Field {
    /// The name the form gives it, which is what [`fill`] takes.
    pub name: String,
    pub kind: Kind,
    /// Counted from 1.
    pub page: u32,
    pub area: Area,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub value: String,
    /// What may be chosen: the values of a radio group or a list.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// What the form says about it, or the words printed next to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub near: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub readonly: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub multiline: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_len: Option<u32>,
}

/// One line of printed words.
#[derive(Debug, Clone, Serialize)]
pub struct TextLine {
    pub text: String,
    pub x: f32,
    /// Down to the line the letters stand on.
    pub y: f32,
    pub width: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageInfo {
    /// Counted from 1.
    pub page: u32,
    pub width: f32,
    pub height: f32,
    #[serde(skip)]
    pub lines: Vec<TextLine>,
}

/// What a PDF holds that matters for filling it.
#[derive(Debug, Clone, Serialize)]
pub struct Form {
    pub pages: Vec<PageInfo>,
    pub fields: Vec<Field>,
    /// It carries a digital signature, so it must stay as it is and only be added to.
    pub digitally_signed: bool,
    /// An XML form (XFA) with no ordinary fields behind it, which only Adobe's reader can fill.
    pub xfa_only: bool,
}

/// The readers call themselves for each level of nesting in a file, and a form is often a
/// stranger's. On the 2 MB of a pool thread a small hostile file ends all of HQ, so the work gets a
/// thread with the room the other readers have. A panic on it is that file's error.
const READER_STACK: usize = 32 * 1024 * 1024;

fn with_room<T: Send>(
    work: impl FnOnce() -> Result<T, ConvertError> + Send,
) -> Result<T, ConvertError> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("hq-pdf-form".into())
            .stack_size(READER_STACK)
            .spawn_scoped(scope, || hq_panics::guarded(work))?
            .join()
            .unwrap_or_else(|_| Err(refused("this PDF is damaged and cannot be read")))
    })
}

fn refused(why: impl Into<String>) -> ConvertError {
    ConvertError::InboundFailed(why.into())
}

/// Opens a PDF that may come from anyone.
pub(crate) fn open(bytes: &[u8]) -> Result<Document, ConvertError> {
    if bytes.len() > MAX_BYTES {
        return Err(ConvertError::TooLarge(format!(
            "this PDF is over {} MB",
            MAX_BYTES >> 20
        )));
    }
    if !bytes.starts_with(b"%PDF")
        && !bytes[..bytes.len().min(1024)]
            .windows(4)
            .any(|w| w == b"%PDF")
    {
        return Err(refused("this is not a PDF"));
    }
    if !pdf_limits::is_sound(bytes) {
        return Err(refused(
            "this PDF is damaged: it nests or unpacks without end",
        ));
    }
    let doc = Document::load_mem(bytes).map_err(|e| match e {
        lopdf::Error::InvalidPassword | lopdf::Error::Decryption(_) => {
            ConvertError::Encrypted("this PDF needs a password".into())
        }
        e => refused(format!("this PDF is damaged and cannot be opened ({e})")),
    })?;
    // Loading opens a PDF that is locked only against changes. One still locked needs a password.
    if doc.is_encrypted() {
        return Err(ConvertError::Encrypted("this PDF needs a password".into()));
    }
    let pages = doc.get_pages().len();
    if pages == 0 {
        return Err(refused("this PDF has no pages"));
    }
    if pages > MAX_PAGES {
        return Err(ConvertError::TooLarge(format!(
            "this PDF has {pages} pages; a form may have {MAX_PAGES}"
        )));
    }
    Ok(doc)
}
