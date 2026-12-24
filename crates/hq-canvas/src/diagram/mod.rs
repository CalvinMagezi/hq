//! Mind maps and flowcharts. The agent writes nodes and links; the positions are worked out here,
//! so two boxes can never overlap. Each diagram becomes one drawing of a known size, which sits on
//! a board like any other element.

mod flow;
mod mindmap;

pub(crate) use flow::flow;
pub(crate) use mindmap::mindmap;

use crate::layout::text::{Wrapped, wrap};
use crate::model::Element;
use crate::paint::{Align, Rect, Scene, Shape};
use crate::theme::Rgba;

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
