//! Mind maps and flowcharts. The agent writes nodes and links; the positions are worked out here,
//! so two boxes can never overlap. Each diagram becomes one drawing of a known size, which sits on
//! a board like any other element.

mod cards;
mod chart;
mod flow;
#[cfg(test)]
mod kind_tests;
mod mindmap;
mod sequence;
mod table;
mod timeline;

pub(crate) use chart::chart;
pub(crate) use flow::flow;
pub(crate) use mindmap::mindmap;
pub(crate) use sequence::sequence;
pub(crate) use table::table;
pub(crate) use timeline::timeline;

use crate::Finding;
use crate::layout::text::{Wrapped, wrap};
use crate::model::Element;
use crate::paint::{Align, Rect, Scene, Shape};
use crate::theme::Rgba;

/// The widest a diagram may be and still have words a person can read on a phone held upright
/// (about 390 points wide). A wider one is drawn another way, unless the markup or the board asks
/// for the wide shape.
pub(crate) const PHONE_LIMIT: f32 = 640.0;

/// Whether a diagram may stay wide: a slide is watched sideways, and `layout="map"` asks for the
/// branches or the direction as written.
fn may_be_wide(el: &crate::model::Element, sideways: bool) -> bool {
    sideways || el.attr("layout") == Some("map")
}

/// A diagram, drawn with its top left corner at (0, 0).
#[derive(Debug, Default)]
pub(crate) struct Drawing {
    pub scene: Scene,
    pub w: f32,
    pub h: f32,
}

/// The words of one diagram node, wrapped, with the size of the box around them.
pub(crate) struct Label {
    pub lines: Wrapped,
    pub size: f32,
    pub weight: u16,
    pub w: f32,
    pub h: f32,
}

pub(crate) fn label(text: &str, size: f32, weight: u16, pad: (f32, f32), max: f32) -> Label {
    let lines = wrap(text, size, weight, max, None);
    let w = lines.width + pad.0 * 2.0;
    let h = lines.height() + pad.1 * 2.0;
    Label {
        lines,
        size,
        weight,
        w,
        h,
    }
}

impl Label {
    /// Writes the words centred in `r`.
    pub(crate) fn draw(&self, scene: &mut Scene, r: Rect, color: Rgba) {
        let top = r.y + (r.h - self.lines.height()) / 2.0;
        for (i, line) in self.lines.lines.iter().enumerate() {
            scene.text(Shape::Text {
                x: r.x + r.w / 2.0,
                y: top + self.lines.baseline(i),
                text: line.clone(),
                size: self.size,
                weight: self.weight,
                color,
                anchor: Align::Center,
                strike: false,
            });
        }
    }
}

/// Records where an element of a diagram ended up.
pub(crate) fn placed(scene: &mut Scene, el: &Element, depth: usize, r: Rect, text: &str) {
    scene.placed.push(crate::Placed {
        id: el.id.clone(),
        kind: el.kind_name(),
        depth,
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
        text: crate::layout::excerpt(text),
    });
}

/// A drawing that fits itself to the width its place gives it: a chart, a table, a timeline.
pub(crate) trait Fluid {
    /// The width it takes when nothing holds it back.
    fn natural_width(&self) -> f32;
    /// The narrowest it can be drawn and still read.
    fn min_width(&self) -> f32;
    /// Whether it uses whatever height it is given at `width`, as a plot does.
    fn fills_height(&self, _width: f32) -> bool {
        false
    }
    /// How tall it is at `width`.
    fn height(&self, width: f32) -> f32;
    /// Draws it, saying what does not fit at this size.
    fn draw(&self, width: f32, height: f32, findings: &mut Vec<Finding>) -> Drawing;
}

/// Writes wrapped words with the top of the first line at `top`; `x` is where the anchor sits.
pub(crate) fn block(
    scene: &mut Scene,
    words: &Wrapped,
    (x, top): (f32, f32),
    (size, weight): (f32, u16),
    color: Rgba,
    anchor: Align,
) {
    for (i, line) in words.lines.iter().enumerate() {
        scene.text(Shape::Text {
            x,
            y: top + words.baseline(i),
            text: line.clone(),
            size,
            weight,
            color,
            anchor,
            strike: false,
        });
    }
}

/// Records where a part of a fitted drawing ended up, so it can be named in an edit.
pub(crate) fn mark(
    scene: &mut Scene,
    id: &str,
    kind: &'static str,
    depth: usize,
    r: Rect,
    text: &str,
) {
    scene.placed.push(crate::Placed {
        id: id.to_string(),
        kind,
        depth,
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
        text: crate::layout::excerpt(text),
    });
}

/// The box of a drawing that fits itself to the width it is given.
pub(crate) fn fluid(diagram: Box<dyn Fluid>) -> crate::layout::Block {
    crate::layout::Block {
        content: crate::layout::Content::Fluid(diagram),
        ..Default::default()
    }
}
