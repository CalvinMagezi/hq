//! A mind map too wide to read on a phone, drawn instead as the centre across the top and one card
//! per branch below it, everything under a branch listed in its card. The cards fill as many
//! columns as bring the picture nearest to square, which is the shape a phone shows largest.

use super::{Drawing, Label, label, placed};
use crate::model::Element;
use crate::paint::{Align, Rect, Shape, Style};
use crate::theme::{Rgba, Theme};

const MARGIN: f32 = 12.0;
const GAP: f32 = 14.0;
const CARD: f32 = 236.0;
/// A single column has the room to be wider.
const LONE_CARD: f32 = 340.0;
const PAD: f32 = 14.0;
/// How far each level under a branch steps in.
const STEP: f32 = 16.0;
const ROW_GAP: f32 = 8.0;
/// The room a bullet takes before its words.
const BULLET: f32 = 14.0;

struct Row<'a> {
    el: &'a Element,
    depth: usize,
    label: Label,
}

struct Card<'a> {
    el: &'a Element,
    tone: Rgba,
    head: Label,
    rows: Vec<Row<'a>>,
}

impl Card<'_> {
    fn height(&self) -> f32 {
        let rows: f32 = self.rows.iter().map(|r| r.label.h + ROW_GAP).sum();
        self.head.h
            + if self.rows.is_empty() {
                0.0
            } else {
                rows + PAD
            }
    }
}

fn gather<'a>(el: &'a Element, depth: usize, width: f32, out: &mut Vec<Row<'a>>) {
    for child in &el.children {
        // Deep trees stop stepping in once there would be no room left for words.
        let indent = STEP * depth.min(5) as f32;
        let room = width - PAD * 2.0 - indent - BULLET;
        out.push(Row {
            el: child,
            depth,
            label: label(&child.words("text"), 15.0, 400, (0.0, 0.0), room),
        });
        gather(child, depth + 1, width, out);
    }
}

fn build<'a>(branches: &[&'a Element], width: f32, theme: &Theme) -> Vec<Card<'a>> {
    branches
        .iter()
        .enumerate()
        .map(|(i, &el)| {
            let tone = el
                .attr("tone")
                .and_then(|t| theme.color(t))
                .unwrap_or_else(|| theme.series(i));
            let head = label(&el.words("text"), 17.0, 600, (PAD, 11.0), width - PAD * 2.0);
            let mut rows = Vec::new();
            gather(el, 0, width, &mut rows);
            Card {
                el,
                tone,
                head,
                rows,
            }
        })
        .collect()
}

/// Which column each card goes in, filling the shortest first, and how tall the tallest is.
fn pack(cards: &[Card], columns: usize) -> (Vec<(usize, f32)>, f32) {
    let mut tall = vec![0.0f32; columns];
    let places = cards
        .iter()
        .map(|c| {
            let col = (0..columns)
                .min_by(|&a, &b| tall[a].total_cmp(&tall[b]))
                .unwrap_or(0);
            let top = tall[col];
            tall[col] += c.height() + GAP;
            (col, top)
        })
        .collect();
    (places, tall.into_iter().fold(0.0, f32::max) - GAP)
}

pub(super) fn cards(
    centre_el: &Element,
    centre_text: &str,
    branches: &[&Element],
    theme: &Theme,
) -> Drawing {
    // Try each number of columns and keep the one nearest square.
    let squareness = |columns: usize| {
        let width = if columns == 1 { LONE_CARD } else { CARD };
        let (_, height) = pack(&build(branches, width, theme), columns);
        let wide = width * columns as f32 + GAP * (columns - 1) as f32;
        (wide / (height + 80.0).max(1.0)).ln().abs()
    };
    // Three columns would be too wide to read.
    let columns = (1..=branches.len().clamp(1, 2))
        .min_by(|&a, &b| squareness(a).total_cmp(&squareness(b)))
        .unwrap_or(1);
    let width = if columns == 1 { LONE_CARD } else { CARD };
    let cards = build(branches, width, theme);
    let (places, below) = pack(&cards, columns);
    let inner = width * columns as f32 + GAP * (columns - 1) as f32;

    let mut drawing = Drawing::default();
    let centre = label(centre_text, 20.0, 700, (20.0, 16.0), inner - 40.0);
    let top = Rect {
        x: MARGIN,
        y: MARGIN,
        w: inner,
        h: centre.h,
    };
    drawing.scene.shapes.push(Shape::Rect(
        top,
        Style {
            fill: Some(theme.accent),
            radius: 14.0,
            shadow: 2,
            ..Default::default()
        },
    ));
    centre.draw(&mut drawing.scene, top, theme.on_accent);
    placed(&mut drawing.scene, centre_el, 0, top, centre_text);

    let start = top.bottom() + GAP;
    for (card, &(col, down)) in cards.iter().zip(&places) {
        draw(
            &mut drawing,
            card,
            MARGIN + col as f32 * (width + GAP),
            start + down,
            width,
            theme,
        );
    }
    drawing.w = inner + MARGIN * 2.0;
    drawing.h = start + below.max(0.0) + MARGIN;
    drawing
}

fn draw(drawing: &mut Drawing, card: &Card, x: f32, y: f32, width: f32, theme: &Theme) {
    let whole = Rect {
        x,
        y,
        w: width,
        h: card.height(),
    };
    let tint = card.tone.alpha(0.14).over(theme.bg);
    drawing.scene.shapes.push(Shape::Rect(
        whole,
        Style {
            fill: Some(theme.surface),
            radius: 12.0,
            ..Default::default()
        },
    ));
    let head = Rect {
        h: card.head.h,
        ..whole
    };
    drawing.scene.shapes.push(Shape::Rect(
        head,
        Style {
            fill: Some(tint),
            radius: 12.0,
            ..Default::default()
        },
    ));
    if !card.rows.is_empty() {
        // Square off the header's lower corners where the list begins.
        drawing.scene.shapes.push(Shape::Rect(
            Rect {
                y: head.bottom() - 12.0,
                h: 12.0,
                ..head
            },
            Style {
                fill: Some(tint),
                ..Default::default()
            },
        ));
    }
    drawing.scene.shapes.push(Shape::Rect(
        whole,
        Style {
            stroke: Some((card.tone.alpha(0.55), 1.5)),
            radius: 12.0,
            ..Default::default()
        },
    ));
    words(drawing, &card.head, head.x + PAD, head.y + 11.0, theme.text);
    placed(&mut drawing.scene, card.el, 1, head, &card.el.words("text"));

    let mut top = head.bottom() + PAD * 0.75;
    for row in &card.rows {
        let left = x + PAD + STEP * row.depth.min(5) as f32;
        let middle = top + row.label.lines.line_height / 2.0;
        drawing.scene.shapes.push(Shape::Ellipse(
            Rect {
                x: left + 1.0,
                y: middle - 3.0,
                w: 6.0,
                h: 6.0,
            },
            if row.depth == 0 {
                Style {
                    fill: Some(card.tone),
                    ..Default::default()
                }
            } else {
                Style {
                    stroke: Some((card.tone, 1.3)),
                    ..Default::default()
                }
            },
        ));
        words(drawing, &row.label, left + BULLET, top, theme.text);
        let area = Rect {
            x: left,
            y: top,
            w: x + width - PAD - left,
            h: row.label.h,
        };
        placed(
            &mut drawing.scene,
            row.el,
            row.depth + 2,
            area,
            &row.el.words("text"),
        );
        top += row.label.h + ROW_GAP;
    }
}

/// Writes a label's lines from their left edge.
fn words(drawing: &mut Drawing, label: &Label, x: f32, y: f32, color: Rgba) {
    for (i, line) in label.lines.lines.iter().enumerate() {
        drawing.scene.text(Shape::Text {
            x,
            y: y + label.lines.baseline(i),
            text: line.clone(),
            size: label.size,
            weight: label.weight,
            color,
            anchor: Align::Start,
            strike: false,
        });
    }
}
