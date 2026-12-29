//! HQ's design canvas.
//!
//! An agent writes what is on the canvas (boards, rows, columns, text, parts of a screen, mind
//! maps, flowcharts) and never where. This crate does the geometry, draws it, and says what a
//! person would see wrong. The markup is described in [`REFERENCE`].
//!
//! The path from words to pixels is one way: `parse` (markup to a tree) then `scene` (tree to
//! laid out drawing, with every element's box) then `render` (drawing to PNG, JPG or SVG).
//! `lint` reads the laid out scene, and `edit` changes the markup by element id.
//!
//! Nothing here opens a file or a socket: pictures come in through [`Assets`].

mod diagram;
mod edit;
mod error;
pub mod fonts;
mod icons;
mod layout;
mod lint;
mod model;
mod paint;
mod parse;
mod parts;
mod render;
mod solid;
mod theme;
mod tidy;
mod widgets;

pub use edit::{Edit, outline};
pub use error::CanvasError;
pub use lint::Finding;
pub use model::{Canvas, Element};
pub use parse::{normalize, parse, tidy};
pub use parts::{Part, Replaced, parts, pin, replace_part};
pub use render::{Format, Picture, RenderOptions};
pub use solid::ModelFile;

pub use edit::{Applied, Place, apply, apply_noted, markup_of};
pub use tidy::Tidied;

/// The names [`Edit`] and `<icon name="…">` accept.
pub fn icon_names() -> impl Iterator<Item = &'static str> {
    icons::ICONS.iter().map(|(n, _)| *n)
}

/// The markup, for the model that writes it. Short on purpose: it is read on demand.
pub const REFERENCE: &str = include_str!("../assets/REFERENCE.md");

/// Where pictures named by `<image src="…">` and `<avatar src="…">` come from. The caller decides
/// what may be read; `None` means the picture is not available, which the check reports.
pub trait Assets {
    fn read(&self, src: &str) -> Option<Vec<u8>>;

    /// The look `<canvas brand="name">` asks for. A brand's logo is read as `brand:name/light`
    /// or `brand:name/dark`.
    fn brand(&self, _name: &str) -> Option<Brand> {
        None
    }
}

/// What every board of one product shares. Colours are hex; what is unset keeps the theme's own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Brand {
    pub accent: String,
    /// The colours charts and map branches take after the accent.
    pub others: Vec<String>,
    pub bg: Option<String>,
    pub surface: Option<String>,
    pub text: Option<String>,
    /// Corner radius of cards, buttons, inputs and pictures.
    pub radius: Option<f32>,
    pub dark: bool,
}

/// No pictures at all.
pub struct NoAssets;

impl Assets for NoAssets {
    fn read(&self, _src: &str) -> Option<Vec<u8>> {
        None
    }
}

/// One element's place on its board, for outlines and edits.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub id: String,
    pub kind: &'static str,
    pub depth: usize,
    /// Position and size on the board, in canvas units.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// The first words of the element's text, if it has any.
    pub text: String,
}

/// A laid out board.
#[derive(Debug)]
pub struct Board {
    pub id: String,
    pub name: String,
    /// Where the board sits on the infinite plane.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// How many pixels a unit is drawn at unless asked otherwise.
    pub scale: f32,
    pub(crate) bg: theme::Rgba,
    pub(crate) scene: paint::Scene,
}

impl Board {
    /// Every element on the board, outermost first.
    pub fn elements(&self) -> &[Placed] {
        &self.scene.placed
    }

    /// The first 3D model on the board, for a view that turns it: three corners to a triangle,
    /// 28 bytes a corner (x, y, z, then the face's normal, as little-endian floats, then red,
    /// green, blue, 255), centred and fitting a ball of radius 1.
    pub fn mesh(&self) -> Option<Vec<u8>> {
        self.solid().map(solid::mesh_bytes)
    }

    /// [`mesh`](Self::mesh) in half the bytes, for a view that is sent its model in a message:
    /// 14 bytes a corner (x, y, z as 16-bit and the normal as 8-bit whole numbers, both scaled
    /// to their full range, one unused byte, then red, green, blue and the finish).
    pub fn view_mesh(&self) -> Option<Vec<u8>> {
        self.solid().map(solid::small_mesh_bytes)
    }

    pub fn has_model(&self) -> bool {
        self.solid().is_some()
    }

    /// The first 3D model on the board as a file another program opens.
    pub fn model_file(&self, kind: ModelFile) -> Option<Vec<u8>> {
        self.solid().map(|solid| solid::model_file(solid, kind))
    }

    /// The first 3D model on the board: its name, its width, height and depth, and the word
    /// its sizes are written in.
    pub fn model_about(&self) -> Option<(&str, [f32; 3], &str)> {
        self.solid()
            .map(|s| (s.name.as_str(), s.bounds.size(), s.units.as_str()))
    }

    fn solid(&self) -> Option<&solid::Solid> {
        self.scene.shapes.iter().find_map(|shape| match shape {
            paint::Shape::Solid { solid, .. } => Some(solid.as_ref()),
            _ => None,
        })
    }
}

/// A laid out canvas: every board placed on the plane, with what is wrong on it.
#[derive(Debug)]
pub struct Layout {
    pub boards: Vec<Board>,
    pub findings: Vec<Finding>,
    pub(crate) background: String,
}

/// Lays every board out and checks it.
pub fn layout(canvas: &Canvas, assets: &dyn Assets) -> Result<Layout, CanvasError> {
    layout::layout(canvas, assets)
}

/// Draws one board (by id or name) or, with `None`, the whole canvas.
pub fn render(
    laid: &Layout,
    board: Option<&str>,
    opts: &RenderOptions,
) -> Result<Picture, CanvasError> {
    render::render(laid, board, opts)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_finish;
#[cfg(test)]
mod tests_phone;
