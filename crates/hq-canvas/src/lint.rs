//! What a person would see wrong. The layout is known, so most faults can be said in words with
//! the element's id, before anyone looks at a picture.

use crate::paint::{Align, Rect, Shape};

/// One fault, on one element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub id: String,
    pub message: String,
}

impl Finding {
    pub(crate) fn new(id: &str, message: impl Into<String>) -> Self {
        Finding {
            id: id.to_string(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}: {}", self.id, self.message)
    }
}

/// An element's box on its board, as the checks need it.
pub(crate) struct Seen {
    pub id: String,
    pub rect: Rect,
    /// Index of the nearest drawn ancestor element.
    pub parent: Option<usize>,
    /// Placed by `x` and `y`, so it can sit on top of its neighbours.
    pub free: bool,
    /// Something a finger presses.
    pub tappable: bool,
}

/// The smallest side of a touch target, a little under the usual 44 so that a 40 row passes.
const TOUCH: f32 = 40.0;

/// How wide a phone held upright is, in the points a picture is shown at, and turned sideways.
const PHONE: f32 = 360.0;
const PHONE_SIDEWAYS: f32 = 720.0;
/// Words that come out smaller than this on a phone cannot be read without zooming in.
const READABLE: f32 = 7.0;

/// How a whole board is judged, which depends on what it is for.
pub(crate) struct Page {
    /// Read as a picture on a phone, so its words must survive being fitted to the screen. Not so
    /// for a mockup of a larger screen or a printed page, which are looked at closely.
    pub on_phone: bool,
    pub sideways: bool,
    /// A fixed shape that the content should fill: a slide, a poster, a desktop screen. Not a
    /// phone screen or a document, where room left at the bottom is normal.
    pub filled: bool,
}

/// What is wrong with a board as a whole: words too small once it is on a phone, or everything
/// bunched in one corner of it.
pub(crate) fn page(
    shapes: &[Shape],
    board_id: &str,
    (w, h): (f32, f32),
    page: &Page,
    out: &mut Vec<Finding>,
) {
    let mut smallest = f32::MAX;
    let mut drawn: Option<(f32, f32, f32, f32)> = None;
    // Where the group being read sits and how much it is scaled.
    let mut groups = vec![(0.0f32, 0.0f32, 1.0f32)];
    // The first shape is the board's own background.
    for shape in shapes.iter().skip(1) {
        let (dx, dy, k) = *groups.last().unwrap_or(&(0.0, 0.0, 1.0));
        let rect = match shape {
            Shape::Shift(x, y, scale) => {
                groups.push((dx + x * k, dy + y * k, k * scale));
                continue;
            }
            Shape::EndShift => {
                groups.pop();
                continue;
            }
            Shape::Rect(r, style) | Shape::Ellipse(r, style) => {
                if style.fill.is_none() && style.stroke.is_none() {
                    continue;
                }
                *r
            }
            Shape::Icon(r, ..) => *r,
            Shape::Image { rect, .. } | Shape::Solid { rect, .. } => *rect,
            Shape::Text {
                x,
                y,
                text,
                size,
                weight,
                anchor,
                ..
            } => {
                smallest = smallest.min(size * k);
                let wide = crate::fonts::width(text, *size, *weight);
                let left = match anchor {
                    Align::Start => *x,
                    Align::Center => x - wide / 2.0,
                    Align::End => x - wide,
                };
                Rect {
                    x: left,
                    y: y - size,
                    w: wide,
                    h: size * 1.3,
                }
            }
            Shape::Path(..) | Shape::Fade(_) | Shape::EndFade => continue,
        };
        let (l, t) = (dx + rect.x * k, dy + rect.y * k);
        let (r, b) = (l + rect.w * k, t + rect.h * k);
        drawn = Some(drawn.map_or((l, t, r, b), |d| {
            (d.0.min(l), d.1.min(t), d.2.max(r), d.3.max(b))
        }));
    }

    let screen = if page.sideways { PHONE_SIDEWAYS } else { PHONE };
    let shown = smallest * (screen / w).min(1.0);
    if page.on_phone && smallest < f32::MAX && shown < READABLE {
        out.push(Finding::new(
            board_id,
            format!(
                "on a phone its smallest words come out about {shown:.0} points high and cannot be \
                 read; put fewer things side by side, give it size=\"auto\", split it, or make the \
                 words larger"
            ),
        ));
    }
    let Some((left, top, right, bottom)) = drawn else {
        return;
    };
    if !page.filled {
        return;
    }
    let (spare_right, spare_below) = ((w - right) / w, (h - bottom) / h);
    if spare_right > 0.35 && left / w < 0.12 {
        out.push(Finding::new(
            board_id,
            format!(
                "leaves the right {:.0}% empty; centre the content, let it grow, or give the board \
                 size=\"auto\"",
                spare_right * 100.0
            ),
        ));
    }
    if spare_below > 0.45 && top / h < 0.12 {
        out.push(Finding::new(
            board_id,
            format!(
                "leaves the bottom {:.0}% empty; centre the content, let it grow, or give the board \
                 h=\"hug\"",
                spare_below * 100.0
            ),
        ));
    }
}

pub(crate) fn boxes(
    seen: &[Seen],
    board_id: &str,
    board: (f32, f32),
    touch_screen: bool,
    out: &mut Vec<Finding>,
) {
    let (w, h) = board;
    for (i, s) in seen.iter().enumerate() {
        let r = s.rect;
        let inside_parent = |p: Rect| {
            r.right() <= p.right() + 1.0
                && r.bottom() <= p.bottom() + 1.0
                && r.x >= p.x - 1.0
                && r.y >= p.y - 1.0
        };
        let page = Rect {
            x: 0.0,
            y: 0.0,
            w,
            h,
        };
        let parent = s.parent.map(|p| &seen[p]);
        // Say it once, at the outermost element that sticks out.
        let parent_out = parent.is_some_and(|p| {
            p.rect.right() > w + 1.0 || p.rect.bottom() > h + 1.0 || p.rect.x < -1.0
        });
        if !inside_parent(page) && !parent_out {
            let side = if r.bottom() > h + 1.0 {
                format!("bottom by {:.0}", r.bottom() - h)
            } else if r.right() > w + 1.0 {
                format!("right edge by {:.0}", r.right() - w)
            } else {
                "top or left edge".to_string()
            };
            out.push(Finding::new(
                &s.id,
                format!("runs past the {side} of board `{board_id}`, so it is cut off"),
            ));
        } else if let Some(p) = parent
            && !parent_out
            && !s.free
            && !inside_parent(p.rect)
        {
            out.push(Finding::new(
                &s.id,
                format!("does not fit inside #{} and spills out of it", p.id),
            ));
        }
        if touch_screen && s.tappable && (r.h < TOUCH || r.w < TOUCH) {
            out.push(Finding::new(
                &s.id,
                format!(
                    "is {:.0} by {:.0}, too small to tap reliably; give it 44 or more",
                    r.w, r.h
                ),
            ));
        }
        if s.free {
            for other in seen.iter().skip(i + 1) {
                if other.free && other.parent == s.parent {
                    let (ox, oy) = r.overlap(&other.rect);
                    // A badge sitting fully inside what it marks is meant.
                    let holds = |a: Rect, b: Rect| {
                        a.x <= b.x
                            && a.y <= b.y
                            && a.right() >= b.right()
                            && a.bottom() >= b.bottom()
                    };
                    if ox > 2.0 && oy > 2.0 && !holds(r, other.rect) && !holds(other.rect, r) {
                        out.push(Finding::new(
                            &s.id,
                            format!("overlaps #{} by {ox:.0} by {oy:.0}", other.id),
                        ));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(id: &str, x: f32, y: f32, w: f32, h: f32, free: bool) -> Seen {
        Seen {
            id: id.into(),
            rect: Rect { x, y, w, h },
            parent: None,
            free,
            tappable: false,
        }
    }

    #[test]
    fn cut_off_and_overlapping_boxes_are_named() {
        let mut out = Vec::new();
        boxes(
            &[
                seen("a", 0.0, 0.0, 50.0, 50.0, true),
                seen("b", 40.0, 40.0, 50.0, 50.0, true),
                seen("c", 0.0, 180.0, 50.0, 40.0, false),
            ],
            "home",
            (200.0, 200.0),
            false,
            &mut out,
        );
        let words: Vec<String> = out.iter().map(Finding::to_string).collect();
        assert_eq!(
            words,
            [
                "#a: overlaps #b by 10 by 10",
                "#c: runs past the bottom by 20 of board `home`, so it is cut off"
            ]
        );
    }
}
