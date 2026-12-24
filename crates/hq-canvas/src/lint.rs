//! What a person would see wrong. The layout is known, so most faults can be said in words with
//! the element's id, before anyone looks at a picture.

use crate::paint::Rect;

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
