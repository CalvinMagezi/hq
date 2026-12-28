//! A model as a drawing for a board: seen from four sides, with its overall size written out.

use std::sync::Arc;

use super::{Bounds, Solid, View, build, floating, raster};
use crate::diagram::{Drawing, label, placed};
use crate::lint::Finding;
use crate::model::Element;
use crate::paint::{Rect, Shape, Style};
use crate::theme::Theme;

const CELL_W: f32 = 360.0;
const CELL_H: f32 = 300.0;
/// Room for a view's name above its picture.
const NAME_H: f32 = 26.0;
const GAP: f32 = 12.0;
const RADIUS: f32 = 10.0;
/// Pixels drawn per unit of the board, so the picture stays sharp on a phone.
const PIXELS_PER_UNIT: u32 = 2;
/// Two views side by side come out under half size on a phone, so the words start large.
const NAME_SIZE: f32 = 17.0;
const OVERALL_SIZE: f32 = 18.0;

const VIEWS: [(&str, &str, View); 4] = [
    ("angled", "Angled", View::ANGLED),
    ("front", "Front", View::FRONT),
    ("side", "Side", View::SIDE),
    ("top", "Top", View::TOP),
];

/// A size as a person writes it: no trailing zeros.
fn tidy(v: f32) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

fn measures(b: &Bounds) -> [String; 3] {
    b.size().map(tidy)
}

fn chosen(el: &Element, findings: &mut Vec<Finding>) -> Vec<(&'static str, &'static str, View)> {
    let asked = el.attr("views").unwrap_or_default();
    let mut views = Vec::new();
    for word in asked.split_whitespace() {
        match VIEWS.iter().find(|v| v.0 == word) {
            // Each view once: every one is a picture of its own to draw.
            Some(v) if views.iter().all(|seen: &(&str, &str, View)| seen.0 != v.0) => {
                views.push(*v);
            }
            Some(_) => {}
            None => findings.push(Finding::new(
                &el.id,
                format!("`{word}` is not a view; use angled, front, side, top"),
            )),
        }
    }
    if views.is_empty() {
        views = VIEWS.to_vec();
    }
    views
}

/// Where each part sits in the cell at `cell`, seen from `view`, for outlines and edits.
fn parts_in(solid: &Solid, view: View, unit: f32, cell: Rect) -> Vec<(String, Rect)> {
    let centre = solid.bounds.centre();
    let mut out: Vec<(String, Rect)> = Vec::new();
    for piece in &solid.pieces {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in piece.triangles.iter().flatten() {
            let q = view.apply([0, 1, 2].map(|a| p[a] - centre[a]));
            let x = cell.x + cell.w / 2.0 + q[0] * unit;
            let y = cell.y + cell.h / 2.0 - q[1] * unit;
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        match out.iter_mut().find(|(id, _)| *id == piece.id) {
            Some((_, r)) => {
                let (right, bottom) = (r.right().max(x1), r.bottom().max(y1));
                (r.x, r.y) = (r.x.min(x0), r.y.min(y0));
                (r.w, r.h) = (right - r.x, bottom - r.y);
            }
            None => out.push((
                piece.id.clone(),
                Rect {
                    x: x0,
                    y: y0,
                    w: x1 - x0,
                    h: y1 - y0,
                },
            )),
        }
    }
    out
}

/// Writes one line centred on `x`, with its top at `y`, and returns its height.
fn words(drawing: &mut Drawing, text: &str, size: f32, color: crate::theme::Rgba, y: f32) -> f32 {
    let line = label(text, size, 500, (0.0, 0.0), drawing.w);
    let r = Rect {
        x: 0.0,
        y,
        w: drawing.w,
        h: line.h,
    };
    line.draw(&mut drawing.scene, r, color);
    line.h
}

fn record(el: &Element, depth: usize, found: &[(String, Rect)], scene: &mut Drawing) {
    for child in &el.children {
        if let Some((_, r)) = found.iter().find(|(id, _)| *id == child.id) {
            let text = child.attr("shape").unwrap_or("box");
            placed(&mut scene.scene, child, depth, *r, text);
        }
        record(child, depth + 1, found, scene);
    }
}

pub(crate) fn model(el: &Element, theme: &Theme, findings: &mut Vec<Finding>) -> Drawing {
    let mut drawing = Drawing::default();
    // Parsing built it once already, so a failure here means the two disagree.
    let solid = match build(el) {
        Ok(solid) => Arc::new(solid),
        Err(e) => {
            findings.push(Finding::new(&el.id, e.to_string()));
            return drawing;
        }
    };
    for (id, more) in floating(&solid) {
        let what = match more {
            0 => "touches no other part".to_string(),
            1 => "touches nothing else but the part joined to it".to_string(),
            n => format!("touches nothing else but the {n} parts joined to it"),
        };
        findings.push(Finding::new(
            id,
            format!("{what}, so it would fall off; check `side`, `gap` and `offset`, or stand it with `align=\"floor\"`"),
        ));
    }

    let views = chosen(el, findings);
    let columns = if views.len() == 1 { 1 } else { 2 };
    drawing.w = CELL_W * columns as f32 + GAP * (columns - 1) as f32;

    let only: Vec<View> = views.iter().map(|v| v.2).collect();
    let unit = raster::fit(&solid, &only, CELL_W, CELL_H);
    let mut bottom = 0.0;
    for (i, (_, name, view)) in views.iter().enumerate() {
        let x = (CELL_W + GAP) * (i % columns) as f32;
        let y = (CELL_H + NAME_H + GAP) * (i / columns) as f32;
        let cell = Rect {
            x,
            y: y + NAME_H,
            w: CELL_W,
            h: CELL_H,
        };
        let title = label(name, NAME_SIZE, 600, (0.0, 0.0), CELL_W);
        let at = Rect {
            x,
            y: y + (NAME_H - title.h) / 2.0,
            w: CELL_W,
            h: title.h,
        };
        title.draw(&mut drawing.scene, at, theme.muted);
        drawing.scene.shapes.push(Shape::Rect(
            cell,
            Style {
                fill: Some(theme.surface),
                stroke: Some((theme.border, 1.0)),
                radius: RADIUS,
                ..Default::default()
            },
        ));
        drawing.scene.shapes.push(Shape::Solid {
            rect: cell,
            solid: solid.clone(),
            view: *view,
            unit,
            density: PIXELS_PER_UNIT,
        });
        if i == 0 {
            let found = parts_in(&solid, *view, unit, cell);
            record(el, 1, &found, &mut drawing);
        }
        bottom = cell.bottom();
    }

    let [w, h, d] = measures(&solid.bounds);
    let units = el.attr("units").unwrap_or("mm");
    let overall = format!("{w} wide, {h} high, {d} deep ({units})");
    bottom += GAP;
    bottom += words(&mut drawing, &overall, OVERALL_SIZE, theme.text, bottom);
    drawing.h = bottom;
    drawing
}
