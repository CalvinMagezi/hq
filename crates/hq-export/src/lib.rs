//! hq-export: turn a vault note into shareable files without any external tool.
//!
//! A note is parsed once into a [`doc::Document`]. Writers then render that
//! model: [`render`] uses an embedded Typst engine for PDF, PNG and SVG, and the
//! other writers produce HTML, Markdown, spreadsheets, JSON, XML, LaTeX,
//! notebooks and Jira markup. [`export`] is the single entry point.
//! Nothing here shells out, so an export works the same on a laptop, a server
//! and a container.

mod assets;
pub mod brand_look;
pub mod chart;
mod code;
pub mod doc;
mod docx;
mod docx_brand;
pub mod error;
mod formats;
mod html;
mod jira;
pub mod layout;
pub mod markdown;
mod note;
mod notebook;
pub mod render;
mod svg;
mod table_fit;
mod tables;
pub mod theme;
mod typst_brand;
mod typst_markup;
mod util;

pub use brand_look::{BrandLook, Logo};
pub use doc::Document;
pub use error::ExportError;
pub use formats::{ExportOptions, Format, Output, export};
pub use layout::Layout;
pub use note::{
    NoteExport, PageLook, export_note, export_note_blocking, export_note_text,
    export_note_text_with, note_pages_png,
};
pub use render::RenderOptions;
pub use theme::{Theme, contrast_with_white, hex6, tint};
