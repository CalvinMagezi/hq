//! A mind map: a tree drawn from a centre, its branches balanced to the right and left (or all to
//! the right with `direction="right"`). Each branch keeps one colour. One too wide to read on a
//! phone is drawn as [`super::cards`].

use super::{Drawing, Label, PHONE_LIMIT, label, may_be_wide, placed};
use crate::model::Element;
use crate::paint::{Rect, Shape, Style};
use crate::theme::{Rgba, Theme};

const H_GAP: f32 = 40.0;
const V_GAP: f32 = 12.0;
const MARGIN: f32 = 8.0;

struct Node<'a> {
    el: &'a Element,
    label: Label,
    depth: usize,
    tone: Rgba,
    children: Vec<Node<'a>>,
    /// The height the node and everything below it needs.
    tall: f32,
}

fn build<'a>(el: &'a Element, depth: usize, tone: Rgba, theme: &Theme) -> Node<'a> {
    let tone = el.attr("tone").and_then(|t| theme.color(t)).unwrap_or(tone);
    let words = el.words("text");
    let label = match depth {
        0 => label(&words, 19.0, 700, (20.0, 14.0), 220.0),
        1 => label(&words, 16.0, 600, (14.0, 9.0), 180.0),
        _ => label(&words, 14.0, 400, (11.0, 7.0), 180.0),
    };
    let children: Vec<Node> = el
        .children
        .iter()
        .map(|c| build(c, depth + 1, tone, theme))
        .collect();
    let below: f32 = children.iter().map(|c| c.tall).sum::<f32>()
        + V_GAP * children.len().saturating_sub(1) as f32;
    let tall = label.h.max(below);
    Node {
        el,
        label,
        depth,
        tone,
        children,
        tall,
    }
}

/// How far a side reaches from the centre's edge.
fn reach(nodes: &[Node]) -> f32 {
    nodes
        .iter()
        .map(|n| {
            let below = reach(&n.children);
            H_GAP + n.label.w + below
        })
        .fold(0.0, f32::max)
}

fn stack_height(nodes: &[Node]) -> f32 {
    nodes.iter().map(|n| n.tall).sum::<f32>() + V_GAP * nodes.len().saturating_sub(1) as f32
}

/// Draws `nodes` as a column beside `from` (the parent's edge), `dir` +1 to the right, -1 left,
/// centred on `mid`.
fn place(
    drawing: &mut Drawing,
    nodes: &[Node],
    from: (f32, f32),
    mid: f32,
    dir: f32,
    theme: &Theme,
) {
    let mut top = mid - stack_height(nodes) / 2.0;
    for node in nodes {
        let cy = top + node.tall / 2.0;
        let near = from.0 + dir * H_GAP;
        let x = if dir > 0.0 { near } else { near - node.label.w };
        let r = Rect {
            x,
            y: cy - node.label.h / 2.0,
            w: node.label.w,
            h: node.label.h,
        };
        // A curve from the parent's side to this node's nearer side.
        let half = from.0 + dir * H_GAP * 0.5;
        drawing.scene.shapes.push(Shape::Path(
            format!(
                "M {:.2} {:.2} C {half:.2} {:.2} {half:.2} {cy:.2} {near:.2} {cy:.2}",
                from.0, from.1, from.1
            ),
            Style {
                stroke: Some((
                    node.tone.alpha(0.75),
                    if node.depth == 1 { 2.5 } else { 1.5 },
                )),
                ..Default::default()
            },
        ));
        let style = match node.depth {
            1 => Style {
                fill: Some(node.tone.alpha(0.14).over(theme.bg)),
                stroke: Some((node.tone, 1.5)),
                radius: 10.0,
                ..Default::default()
            },
            _ => Style {
                fill: Some(theme.surface),
                stroke: Some((theme.border, 1.0)),
                radius: 8.0,
                ..Default::default()
            },
        };
        drawing.scene.shapes.push(Shape::Rect(r, style));
        node.label.draw(&mut drawing.scene, r, theme.text);
        placed(
            &mut drawing.scene,
            node.el,
            node.depth,
            r,
            &node.el.words("text"),
        );
        let far = if dir > 0.0 { r.right() } else { r.x };
        place(drawing, &node.children, (far, cy), cy, dir, theme);
        top += node.tall + V_GAP;
    }
}

pub(crate) fn mindmap(el: &Element, theme: &Theme, sideways: bool) -> Drawing {
    let mut drawing = Drawing::default();
    // Several top nodes get a centre named after the map.
    let mut roots: Vec<&Element> = el.children.iter().collect();
    let (centre_text, centre_el, branches): (String, &Element, Vec<&Element>) = if roots.len() == 1
    {
        let root = roots.remove(0);
        (root.words("text"), root, root.children.iter().collect())
    } else {
        (el.attr("name").unwrap_or("Ideas").to_string(), el, roots)
    };
    let centre = label(&centre_text, 19.0, 700, (20.0, 16.0), 200.0);

    let nodes: Vec<Node> = branches
        .iter()
        .enumerate()
        .map(|(i, b)| build(b, 1, theme.series(i), theme))
        .collect();
    let one_side = el.attr("direction") == Some("right") || nodes.len() < 4;

    // The first branches go right until that side holds half the height, the rest go left.
    let total: f32 = nodes.iter().map(|n| n.tall).sum();
    let mut right = Vec::new();
    let mut left = Vec::new();
    let mut used = 0.0;
    for node in nodes {
        if one_side || used + node.tall / 2.0 <= total / 2.0 {
            used += node.tall;
            right.push(node);
        } else {
            left.push(node);
        }
    }

    let tall = stack_height(&right).max(stack_height(&left)).max(centre.h);
    let left_reach = reach(&left);
    let right_reach = reach(&right);
    drawing.w = left_reach + centre.w + right_reach + MARGIN * 2.0;
    drawing.h = tall + MARGIN * 2.0;
    let c = Rect {
        x: MARGIN + left_reach,
        y: drawing.h / 2.0 - centre.h / 2.0,
        w: centre.w,
        h: centre.h,
    };
    if drawing.w > PHONE_LIMIT && !may_be_wide(el, sideways) {
        let branches: Vec<&Element> = right.iter().chain(&left).map(|n| n.el).collect();
        return super::cards::cards(centre_el, &centre_text, &branches, theme);
    }
    let mid = drawing.h / 2.0;
    place(&mut drawing, &right, (c.right(), mid), mid, 1.0, theme);
    place(&mut drawing, &left, (c.x, mid), mid, -1.0, theme);
    drawing.scene.shapes.push(Shape::Rect(
        c,
        Style {
            fill: Some(theme.accent),
            radius: 14.0,
            shadow: 2,
            ..Default::default()
        },
    ));
    centre.draw(&mut drawing.scene, c, theme.on_accent);
    placed(&mut drawing.scene, centre_el, 0, c, &centre_text);
    drawing
}
