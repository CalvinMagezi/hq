//! 3D models. The agent writes parts with real sizes and says which face of which part each one
//! sits against (a part nested in a part is attached to it); the positions are worked out here.
//! `x` is to the right, `y` is up and `z` comes towards the viewer.

mod files;
mod mesh;
mod raster;
mod shapes;
mod sheet;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

use crate::CanvasError;
use crate::model::{Element, Kind};
use crate::theme::{self, Rgba};
pub use files::ModelFile;
pub(crate) use files::write as model_file;
pub(crate) use mesh::bytes as mesh_bytes;
pub(crate) use mesh::small_bytes as small_mesh_bytes;
pub(crate) use raster::{View, png};
use shapes::{
    SEGMENTS, Triangle, Vec3, bent, corner_normals, extrude, revolve, rounded_box, rounded_profile,
    sweep,
};
pub(crate) use sheet::model;

/// The most triangles one model may hold, so that copies of copies cannot use up a phone.
pub(crate) const MAX_TRIANGLES: usize = 60_000;
/// The most copies one `repeat` or `ring` makes.
const MAX_COPIES: f32 = 64.0;
/// The largest size a part may have, in model units.
const MAX_SIZE: f32 = 100_000.0;
/// The most points of a `lathe` or `extrude` outline.
const MAX_POINTS: usize = 200;
const PART_COLOR: Rgba = Rgba::rgb(0x8fa3b8);
/// The most holes in one flat part, and the sides each is drawn with.
const MAX_HOLES: usize = 64;
const HOLE_SIDES: usize = 24;
/// How many times longer a box's other sides are than its thickness for it to be a flat board.
const FLAT: f32 = 4.0;

/// How a part's surface takes the light. The number is what the apps' views are sent for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Finish {
    Matte = 255,
    Gloss = 170,
    Metal = 85,
}

/// One part's triangles, in the model's space.
#[derive(Debug, Clone)]
pub(crate) struct Piece {
    pub id: String,
    pub color: Rgba,
    pub finish: Finish,
    pub triangles: Vec<Triangle>,
    normals: OnceLock<Vec<[Vec3; 3]>>,
}

impl Piece {
    /// The way each triangle's corners look. Worked out when first drawn, which is after
    /// everything is placed, so that checking the markup does not pay for it.
    pub(crate) fn normals(&self) -> &[[Vec3; 3]] {
        self.normals.get_or_init(|| corner_normals(&self.triangles))
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Bounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl Bounds {
    const EMPTY: Bounds = Bounds {
        min: [f32::MAX; 3],
        max: [f32::MIN; 3],
    };

    pub(crate) fn of(triangles: &[Triangle]) -> Bounds {
        let mut b = Bounds::EMPTY;
        for p in triangles.iter().flatten() {
            b.min = [0, 1, 2].map(|a| b.min[a].min(p[a]));
            b.max = [0, 1, 2].map(|a| b.max[a].max(p[a]));
        }
        b
    }

    pub(crate) fn join(self, other: Bounds) -> Bounds {
        let mut b = self;
        for axis in 0..3 {
            b.min[axis] = b.min[axis].min(other.min[axis]);
            b.max[axis] = b.max[axis].max(other.max[axis]);
        }
        b
    }

    pub(crate) fn size(&self) -> Vec3 {
        [0, 1, 2].map(|a| (self.max[a] - self.min[a]).max(0.0))
    }

    pub(crate) fn centre(&self) -> Vec3 {
        [0, 1, 2].map(|a| (self.min[a] + self.max[a]) / 2.0)
    }

    fn touches(&self, other: &Bounds, slack: f32) -> bool {
        (0..3).all(|a| self.min[a] <= other.max[a] + slack && other.min[a] <= self.max[a] + slack)
    }
}

/// A built model: the pieces in the order written, and the box around all of them.
#[derive(Debug, Clone)]
pub(crate) struct Solid {
    pub pieces: Vec<Piece>,
    pub bounds: Bounds,
    /// The model's `name` and the word written after its sizes, for a file or a viewer.
    pub name: String,
    pub units: String,
}

/// What a face name means: the axis it looks along and which way.
fn face(word: &str) -> Option<(usize, f32)> {
    match word {
        "right" => Some((0, 1.0)),
        "left" => Some((0, -1.0)),
        "top" => Some((1, 1.0)),
        "bottom" => Some((1, -1.0)),
        "front" => Some((2, 1.0)),
        "back" => Some((2, -1.0)),
        _ => None,
    }
}

fn axis(word: &str) -> Option<usize> {
    match word {
        "x" => Some(0),
        "y" => Some(1),
        "z" => Some(2),
        _ => None,
    }
}

fn wrong(el: &Element, message: impl std::fmt::Display) -> CanvasError {
    CanvasError::Markup {
        line: el.line,
        message: format!("<{} id=\"{}\">: {message}", el.kind_name(), el.id),
    }
}

/// A number attribute that, when written, must be a sensible size or distance.
fn number(el: &Element, name: &str) -> Result<Option<f32>, CanvasError> {
    if el.attr(name).is_none() {
        return Ok(None);
    }
    match el.number(name) {
        Some(v) if v.abs() <= MAX_SIZE => Ok(Some(v)),
        _ => Err(wrong(
            el,
            format!("`{name}` is not a number up to {MAX_SIZE}"),
        )),
    }
}

fn size(el: &Element, name: &str) -> Result<f32, CanvasError> {
    match number(el, name)? {
        Some(v) if v > 0.0 => Ok(v),
        _ => Err(wrong(el, format!("needs `{name}` above 0"))),
    }
}

/// Numbers separated by spaces or commas.
fn numbers(el: &Element, name: &str) -> Result<Vec<f32>, CanvasError> {
    el.attr(name)
        .unwrap_or_default()
        .split([' ', ','])
        .filter(|s| !s.is_empty())
        .map(|s| match s.parse::<f32>() {
            Ok(v) if v.is_finite() && v.abs() <= MAX_SIZE => Ok(v),
            _ => Err(wrong(el, format!("`{s}` in `{name}` is not a number"))),
        })
        .collect()
}

fn outline(el: &Element) -> Result<Vec<(f32, f32)>, CanvasError> {
    let flat = numbers(el, "points")?;
    if flat.len() < 4 || flat.len() % 2 != 0 || flat.len() > MAX_POINTS * 2 {
        return Err(wrong(el, "`points` is pairs like \"0,0 40,0 40,10\""));
    }
    let pairs = flat.as_chunks::<2>().0;
    Ok(pairs.iter().map(|p| (p[0], p[1])).collect())
}

/// The points written in `name`, one per word, each two or three numbers joined by commas.
fn points(el: &Element, name: &str, what: &str) -> Result<Vec<Vec<f32>>, CanvasError> {
    let written = el.attr(name).unwrap_or_default();
    let mut out = Vec::new();
    for word in written.split_whitespace() {
        let point: Option<Vec<f32>> = word
            .split(',')
            .map(|s| s.parse().ok().filter(|v: &f32| v.abs() <= MAX_SIZE))
            .collect();
        match point {
            Some(p) if (2..=4).contains(&p.len()) => out.push(p),
            _ => return Err(wrong(el, format!("`{word}` in `{name}` is not {what}"))),
        }
    }
    Ok(out)
}

fn path(el: &Element) -> Result<Vec<Vec3>, CanvasError> {
    let written = points(el, "points", "a point like 0,0 or 0,40,10")?;
    if written.len() < 2 || written.len() > MAX_POINTS || written.iter().any(|p| p.len() > 3) {
        return Err(wrong(
            el,
            "a pipe needs from 2 to 200 `points` like \"0,0 0,40 30,40\"",
        ));
    }
    let at = |p: &Vec<f32>| [p[0], p[1], p.get(2).copied().unwrap_or(0.0)];
    Ok(written.iter().map(at).collect())
}

type Flat = (f32, f32);

fn inside_outline(outline: &[Flat], at: Flat) -> bool {
    let wide = |p: Flat| (f64::from(p.0), f64::from(p.1));
    let at = wide(at);
    let mut inside = false;
    for i in 0..outline.len() {
        let (a, b) = (wide(outline[i]), wide(outline[(i + 1) % outline.len()]));
        if (a.1 > at.1) != (b.1 > at.1) && at.0 < a.0 + (b.0 - a.0) * (at.1 - a.1) / (b.1 - a.1) {
            inside = !inside;
        }
    }
    inside
}

/// Whether any side of one outline touches or crosses a side of the other.
fn sides_meet(one: &[Flat], other: &[Flat]) -> bool {
    let sides = |l: &[Flat]| -> Vec<[(f64, f64); 2]> {
        let at = |p: Flat| (f64::from(p.0), f64::from(p.1));
        (0..l.len())
            .map(|i| [at(l[i]), at(l[(i + 1) % l.len()])])
            .collect()
    };
    let turn = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    };
    let overlap = |a: f64, b: f64, c: f64, d: f64| a.min(b) <= c.max(d) && c.min(d) <= a.max(b);
    let others = sides(other);
    sides(one).iter().any(|&[a, b]| {
        others.iter().any(|&[c, d]| {
            overlap(a.0, b.0, c.0, d.0)
                && overlap(a.1, b.1, c.1, d.1)
                && turn(a, b, c) * turn(a, b, d) <= 0.0
                && turn(c, d, a) * turn(c, d, b) <= 0.0
        })
    })
}

/// Cuts a square-cornered hole that reaches a level edge out of the outline itself, as a door at
/// the foot of a wall is. False if it does not reach one, or something else is in the way.
fn notch(outline: &mut Vec<Flat>, (left, right): Flat, (low, high): Flat, slack: f32) -> bool {
    let n = outline.len();
    let side = |i: usize| [outline[i], outline[(i + 1) % n]];
    let found = (0..n).find_map(|i| {
        let [p, q] = side(i);
        let level = (p.1 - q.1).abs() <= slack && p.0.min(q.0) < left && right < p.0.max(q.0);
        if !level || low > p.1 + slack || high < p.1 - slack {
            return None;
        }
        // The end of the hole that lies within the face.
        let far = [high, low].into_iter().find(|&far| {
            (far - p.1).abs() > slack
                && inside_outline(outline, (left, far))
                && inside_outline(outline, (right, far))
        })?;
        Some((i, p.1, far, p.0 < q.0))
    });
    let Some((i, edge, far, rightwards)) = found else {
        return false;
    };
    let cut = [(left, edge), (left, far), (right, far), (right, edge)];
    let blocked = (0..n)
        .filter(|&j| j != i)
        .any(|j| sides_meet(&cut, &side(j)) || inside_outline(&cut, outline[j]));
    if blocked {
        return false;
    }
    let mut corners = cut.to_vec();
    if !rightwards {
        corners.reverse();
    }
    outline.splice(i + 1..i + 1, corners);
    true
}

/// The outline without points written part way along a level side, which would split it.
fn level_points_dropped(outline: &[Flat], slack: f32) -> Vec<Flat> {
    let n = outline.len();
    let along = |i: usize| {
        let (p, q, r) = (outline[(i + n - 1) % n], outline[i], outline[(i + 1) % n]);
        let level = (p.1 - q.1).abs() <= slack && (r.1 - q.1).abs() <= slack;
        level && (q.0 - p.0) * (r.0 - q.0) > 0.0
    };
    (0..n).filter(|&i| !along(i)).map(|i| outline[i]).collect()
}

/// The outline with its notches cut, and the holes inside it: `holes="x,y,dia"` (round) or
/// `"x,y,w,h"` (square cornered), apart from each other.
fn holes(el: &Element, outline: &[Flat]) -> Result<(Vec<Flat>, Vec<Vec<Flat>>), CanvasError> {
    let written = points(el, "holes", "a hole like x,y,dia or x,y,w,h")?;
    if written.len() > MAX_HOLES {
        return Err(wrong(el, "has more than 64 `holes`"));
    }
    let mut outline = outline.to_vec();
    let span = |i: fn(&Flat) -> f32| {
        let all = outline.iter().map(i);
        all.fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)))
    };
    let ((left, right), (bottom, top)) = (span(|p| p.0), span(|p| p.1));
    // Only the rounding of the numbers as written is forgiven, which grows with their size.
    let far_out = left.abs().max(right.abs()).max(bottom.abs()).max(top.abs());
    let slack = far_out * f32::EPSILON * 4.0;
    if !written.is_empty() {
        outline = level_points_dropped(&outline, slack);
    }
    // Notches first, so that the other holes are checked against the face as it ends up.
    let inner: Vec<&Vec<f32>> = written
        .iter()
        .filter(|hole| match hole[..] {
            [x, y, w, h] if w > slack * 2.0 && h > slack * 2.0 => {
                let (a, b) = (w / 2.0, h / 2.0);
                !notch(&mut outline, (x - a, x + a), (y - b, y + b), slack)
            }
            _ => true,
        })
        .collect();
    let mut out: Vec<Vec<Flat>> = Vec::new();
    for hole in inner {
        let (x, y, w, h) = match hole[..] {
            [x, y, dia] => (x, y, dia, dia),
            [x, y, w, h] => (x, y, w, h),
            _ => return Err(wrong(el, "each of `holes` is x,y,dia or x,y,w,h")),
        };
        let (a, b) = (w / 2.0, h / 2.0);
        let around: Vec<Flat> = if hole.len() == 4 {
            vec![
                (x - a, y - b),
                (x + a, y - b),
                (x + a, y + b),
                (x - a, y + b),
            ]
        } else {
            (0..HOLE_SIDES)
                .map(|i| {
                    let (s, c) = (std::f32::consts::TAU * i as f32 / HOLE_SIDES as f32).sin_cos();
                    (x + a * c, y + a * s)
                })
                .collect()
        };
        if w <= 0.0
            || h <= 0.0
            || !inside_outline(&outline, around[0])
            || sides_meet(&around, &outline)
        {
            let message = format!(
                "the hole at {x},{y} is not inside the face, which runs {left} to {right} and {bottom} to {top}; leave an edge, or for a door give x,y,w,h reaching the bottom"
            );
            return Err(wrong(el, message));
        }
        if out.iter().any(|other| {
            sides_meet(&around, other)
                || inside_outline(other, around[0])
                || inside_outline(&around, other[0])
        }) {
            return Err(wrong(el, format!("the hole at {x},{y} runs into another")));
        }
        out.push(around);
    }
    Ok((outline, out))
}

/// A box with holes from the front, or through a flat board's face, so that a shelf or a grate is holed from above and
/// a wall from the front. Holes are x then y, or x then front, or front then y.
fn holed_box(el: &Element) -> Result<Vec<Triangle>, CanvasError> {
    let size = [size(el, "w")?, size(el, "h")?, size(el, "d")?];
    // A flat board is holed through its flat face; anything chunkier from the front.
    let flat = |a: usize| {
        (0..3)
            .filter(|&other| other != a)
            .all(|other| size[a] * FLAT <= size[other])
    };
    let thin = [1, 0].into_iter().find(|&a| flat(a)).unwrap_or(2);
    let (u, v) = [(2, 1), (0, 2), (0, 1)][thin];
    let (a, b) = (size[u] / 2.0, size[v] / 2.0);
    let face = [(-a, -b), (a, -b), (a, b), (-a, b)];
    let (face, inner) = holes(el, &face)?;
    let mut triangles =
        extrude(&face, &inner, size[thin]).ok_or_else(|| wrong(el, "cannot be drawn"))?;
    for p in triangles.iter_mut().flatten() {
        let [x, y, z] = *p;
        *p = match thin {
            0 => [-z, y, x],
            1 => [x, -z, y],
            _ => [x, y, z],
        };
    }
    Ok(triangles)
}

fn finish(el: &Element) -> Result<Finish, CanvasError> {
    match el.attr("finish").unwrap_or("matte") {
        "matte" => Ok(Finish::Matte),
        "gloss" => Ok(Finish::Gloss),
        "metal" => Ok(Finish::Metal),
        _ => Err(wrong(el, "`finish` is matte, gloss or metal")),
    }
}

/// The part's own triangles, centred on the origin, before it is turned or placed.
fn shape(el: &Element) -> Result<Vec<Triangle>, CanvasError> {
    let kind = el.attr("shape").unwrap_or("box");
    let holed = el.attr("holes").is_some();
    if holed && !matches!(kind, "extrude" | "box") {
        return Err(wrong(el, "`holes` go through a box or an extrude"));
    }
    // Rounding is a finish: where it cannot be had the part is drawn square, not refused.
    let straight = kind == "box" && !holed || kind == "cylinder" && el.attr("top").is_none();
    let round = number(el, "round")?.unwrap_or(0.0).max(0.0);
    let round = if straight { round } else { 0.0 };
    let mut triangles = match kind {
        "box" if round > 0.0 => {
            let half = [size(el, "w")?, size(el, "h")?, size(el, "d")?].map(|v| v / 2.0);
            rounded_box(half, half.into_iter().fold(round, f32::min))
        }
        "box" if holed => holed_box(el)?,
        "box" => {
            let (w, h) = (size(el, "w")? / 2.0, size(el, "h")? / 2.0);
            let face = [(-w, -h), (w, -h), (w, h), (-w, h)];
            extrude(&face, &[], size(el, "d")?).ok_or_else(|| wrong(el, "cannot be drawn"))?
        }
        "pipe" => {
            let dia = size(el, "dia")?;
            let bend = number(el, "bend")?.unwrap_or(dia);
            let line = bent(&path(el)?, bend, dia / 2.0).map_err(|why| wrong(el, why))?;
            sweep(&line, dia / 2.0)
        }
        "cylinder" | "cone" => {
            let (r, h) = (size(el, "dia")? / 2.0, size(el, "h")?);
            let top = match (kind, number(el, "top")?) {
                (_, Some(v)) => v.max(0.0) / 2.0,
                ("cone", None) => 0.0,
                _ => r,
            };
            if round > 0.0 {
                revolve(&rounded_profile(r, h, round.min(r).min(h / 2.0)))
            } else {
                revolve(&[(0.0, 0.0), (r, 0.0), (top, h), (0.0, h)])
            }
        }
        "tube" => {
            let (r, h) = (size(el, "dia")? / 2.0, size(el, "h")?);
            let inner = r - size(el, "wall")?;
            if inner <= 0.0 {
                return Err(wrong(el, "`wall` is as thick as the tube; use a cylinder"));
            }
            revolve(&[(inner, 0.0), (r, 0.0), (r, h), (inner, h), (inner, 0.0)])
        }
        "sphere" => {
            let r = size(el, "dia")? / 2.0;
            let half = SEGMENTS / 2;
            let arc: Vec<(f32, f32)> = (0..=half)
                .map(|i| {
                    let (s, c) = (std::f32::consts::PI * i as f32 / half as f32).sin_cos();
                    (if i == 0 || i == half { 0.0 } else { r * s }, -r * c)
                })
                .collect();
            revolve(&arc)
        }
        "torus" => {
            let (r, thick) = (size(el, "dia")? / 2.0, size(el, "tube")? / 2.0);
            if thick >= r {
                return Err(wrong(el, "`tube` must be smaller than half of `dia`"));
            }
            let sides = SEGMENTS / 2;
            let ring: Vec<(f32, f32)> = (0..=sides)
                .map(|i| {
                    let (s, c) =
                        (std::f32::consts::TAU * (i % sides) as f32 / sides as f32).sin_cos();
                    (r - thick + thick * c, thick * s)
                })
                .collect();
            revolve(&ring)
        }
        "lathe" => {
            let profile = outline(el)?;
            if profile.iter().any(|p| p.0 < 0.0) {
                return Err(wrong(
                    el,
                    "a lathe point is radius,height, so no radius below 0",
                ));
            }
            revolve(&profile)
        }
        "extrude" => {
            let mut round = outline(el)?;
            // Closing an outline by writing its first point again is a habit worth allowing.
            if round.first() == round.last() {
                round.pop();
            }
            let (round, inner) = holes(el, &round)?;
            extrude(&round, &inner, size(el, "d")?)
                .ok_or_else(|| wrong(el, "`points` must go round the outline without crossing"))?
        }
        other => {
            return Err(wrong(
                el,
                format!(
                    "there is no shape `{other}`; use box, cylinder, cone, tube, sphere, torus, \
                     lathe, extrude or pipe"
                ),
            ));
        }
    };
    if triangles.is_empty() {
        return Err(wrong(el, "encloses nothing; give its `points` some width"));
    }
    if triangles.len() > MAX_TRIANGLES {
        return Err(wrong(el, "has too much detail; use fewer points or holes"));
    }
    turn(&mut triangles, &numbers(el, "turn")?);
    Ok(triangles)
}

/// Turns about x, then y, then z, in degrees.
fn turn(triangles: &mut [Triangle], degrees: &[f32]) {
    for (axis, angle) in degrees.iter().take(3).enumerate() {
        if *angle == 0.0 {
            continue;
        }
        let (s, c) = angle.to_radians().sin_cos();
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for p in triangles.iter_mut().flatten() {
            let (a, b) = (p[u], p[v]);
            p[u] = a * c - b * s;
            p[v] = a * s + b * c;
        }
    }
}

fn shift(triangles: &mut [Triangle], by: Vec3) {
    for p in triangles.iter_mut().flatten() {
        for axis in 0..3 {
            p[axis] += by[axis];
        }
    }
}

/// How far to move a part of bounds `own` so that it sits against `host` as its attributes say.
fn placement(el: &Element, own: &Bounds, host: &Bounds) -> Result<Vec3, CanvasError> {
    let gap = number(el, "gap")?.unwrap_or(0.0);
    let inset = number(el, "inset")?.unwrap_or(0.0);
    let (at, size) = (host.centre(), own.size());
    let mut centre = at;

    let side = el.attr("side").unwrap_or("top");
    let against = match side {
        "center" | "centre" | "inside" => None,
        word => Some(face(word).ok_or_else(|| {
            wrong(
                el,
                "`side` is top, bottom, left, right, front, back or center",
            )
        })?),
    };
    if let Some((axis, way)) = against {
        let reach = (host.size()[axis] + size[axis]) / 2.0;
        centre[axis] += way * (reach + gap);
    }
    for word in aligned(el) {
        // The floor is found once everything is built.
        if matches!(word, "center" | "centre" | "floor") {
            continue;
        }
        let (axis, way) = face(word).ok_or_else(|| {
            wrong(
                el,
                "`align` takes left, right, top, bottom, front, back, floor",
            )
        })?;
        centre[axis] = at[axis] + way * ((host.size()[axis] - size[axis]) / 2.0 - inset);
    }
    let nudge = numbers(el, "offset")?;
    let own_centre = own.centre();
    Ok([0, 1, 2].map(|a| centre[a] + nudge.get(a).copied().unwrap_or(0.0) - own_centre[a]))
}

/// The copies `repeat`, `ring` and `mirror` make of a part and everything on it.
fn copies(el: &Element, group: Vec<Piece>, host: &Bounds) -> Result<Vec<Piece>, CanvasError> {
    let count = |name: &str| -> Result<usize, CanvasError> {
        Ok(number(el, name)?.map_or(1.0, |n| n.clamp(1.0, MAX_COPIES)) as usize)
    };
    let room = |pieces: &[Piece], times: usize| -> Result<(), CanvasError> {
        let total: usize = pieces.iter().map(|p| p.triangles.len()).sum();
        if total.saturating_mul(times) > MAX_TRIANGLES {
            return Err(wrong(el, "makes the model too detailed; use fewer copies"));
        }
        Ok(())
    };
    let mut group = group;

    let repeat = count("repeat")?;
    if repeat > 1 {
        room(&group, repeat)?;
        let along =
            axis(el.attr("axis").unwrap_or("x")).ok_or_else(|| wrong(el, "`axis` is x, y or z"))?;
        let inset = number(el, "inset")?.unwrap_or(0.0);
        let own = bounds(&group);
        let (own_size, extent) = (own.size()[along], host.size()[along] - inset * 2.0);
        // Equal space before, between and after.
        let space = (extent - own_size * repeat as f32) / (repeat + 1) as f32;
        let first = host.min[along] + inset + space;
        let template = group;
        group = Vec::new();
        for i in 0..repeat {
            let mut by = [0.0; 3];
            by[along] = first + (own_size + space) * i as f32 - own.min[along];
            group.extend(template.iter().cloned().map(|mut p| {
                shift(&mut p.triangles, by);
                p
            }));
        }
    }

    let ring = count("ring")?;
    if ring > 1 {
        room(&group, ring)?;
        // With `repeat`, `axis` is the row's, and the ring stays round the upright.
        let written = el.attr("axis").filter(|_| repeat <= 1).unwrap_or("y");
        let about = axis(written).ok_or_else(|| wrong(el, "`axis` is x, y or z"))?;
        let mut centre = host.centre();
        centre[about] = 0.0;
        let template = group;
        group = Vec::new();
        for i in 0..ring {
            group.extend(template.iter().cloned().map(|mut p| {
                let mut degrees = [0.0; 3];
                degrees[about] = 360.0 * i as f32 / ring as f32;
                shift(&mut p.triangles, centre.map(|v| -v));
                turn(&mut p.triangles, &degrees);
                shift(&mut p.triangles, centre);
                p
            }));
        }
    }

    for word in el.attr("mirror").unwrap_or_default().chars() {
        let across = axis(&word.to_string()).ok_or_else(|| wrong(el, "`mirror` is x, z or xz"))?;
        room(&group, 2)?;
        let middle = host.centre()[across];
        let other: Vec<Piece> = group
            .iter()
            .cloned()
            .map(|mut p| {
                for triangle in &mut p.triangles {
                    for point in triangle.iter_mut() {
                        point[across] = 2.0 * middle - point[across];
                    }
                    triangle.swap(1, 2);
                }
                p
            })
            .collect();
        group.extend(other);
    }
    Ok(group)
}

fn bounds(pieces: &[Piece]) -> Bounds {
    pieces
        .iter()
        .fold(Bounds::EMPTY, |b, p| b.join(Bounds::of(&p.triangles)))
}

/// Where a part that some `on` asks for ended up. `None` until it is built.
type Named<'a> = HashMap<&'a str, Option<Bounds>>;

fn record(named: &mut Named, group: &[Piece]) {
    let mut done = HashSet::new();
    for piece in group {
        // Of the copies of a part, the first is the one `on` means.
        if let Some(slot) = named.get_mut(piece.id.as_str())
            && done.insert(&piece.id)
        {
            *slot = Some(Bounds::of(&piece.triangles));
        }
    }
}

/// A part with everything attached to it, placed against `host`, or against the part it is `on`.
fn part<'a>(
    el: &'a Element,
    parent: Option<(&str, &Bounds)>,
    named: &mut Named<'a>,
    standing: &mut Standing<'a>,
) -> Result<Vec<Piece>, CanvasError> {
    let mut triangles = shape(el)?;
    let own = Bounds::of(&triangles);
    let on = match el.attr("on") {
        Some(name) => {
            let found = named.get(name).copied().flatten().ok_or_else(|| {
                let message =
                    format!("`on` names `{name}`, which is no part written before this one");
                wrong(el, message)
            })?;
            Some((name, found))
        }
        None => None,
    };
    // What it is put against, which `on` chooses over where it is written.
    let against = on.as_ref().map(|(name, found)| (*name, found)).or(parent);
    let host = against.map(|(_, bounds)| bounds);
    // It goes down with what it is put against, or stands on the floor itself. Beside something,
    // its own word comes first, since that does not hold it up.
    let hosts = against.and_then(|(name, _)| standing.get(name).copied());
    let side = el.attr("side").unwrap_or("top");
    let floored = aligned(el).any(|word| word == "floor");
    let own_floor = floored.then(|| (el.span.start, side == "bottom"));
    let stands = if matches!(side, "left" | "right" | "front" | "back") {
        own_floor.or(hosts)
    } else {
        hosts.or(own_floor)
    };
    if let Some(stands) = stands {
        standing.insert(el.id.as_str(), stands);
    }
    // The first part stands on the floor in the middle.
    let by = match host {
        Some(host) => placement(el, &own, host)?,
        None => [-own.centre()[0], -own.min[1], -own.centre()[2]],
    };
    shift(&mut triangles, by);
    let placed = Bounds::of(&triangles);
    let color = match el.attr("color") {
        Some(c) => theme::parse_hex(c.trim())
            .ok_or_else(|| wrong(el, "`color` is a hex colour like #a06b3b"))?,
        None => PART_COLOR,
    };
    let mut group = vec![Piece {
        id: el.id.clone(),
        color,
        finish: finish(el)?,
        triangles,
        normals: OnceLock::new(),
    }];
    record(named, &group);
    for child in &el.children {
        let under = (el.id.as_str(), &placed);
        group.extend(part(child, Some(under), named, standing)?);
        let total: usize = group.iter().map(|p| p.triangles.len()).sum();
        if total > MAX_TRIANGLES {
            return Err(wrong(el, "has too much detail; split the model"));
        }
    }
    let Some(host) = host else {
        record(named, &group);
        return Ok(group);
    };
    let group = copies(el, group, host)?;
    record(named, &group);
    Ok(group)
}

fn aligned(el: &Element) -> impl Iterator<Item = &str> {
    el.attr("align").unwrap_or_default().split_whitespace()
}

/// For each part that stands on the floor: which `align="floor"` part it moves with, and whether
/// that one is underneath its host, as a leg is, and so says where the floor is.
type Standing<'a> = HashMap<&'a str, (usize, bool)>;

/// Puts what stands on the floor level with it. The floor is the lowest point of everything that
/// is not stood there, and of the legs that are.
fn stand(pieces: &mut [Piece], standing: &Standing) {
    let mut floor = f32::MAX;
    let mut lows: BTreeMap<usize, f32> = BTreeMap::new();
    for piece in pieces.iter() {
        let low = Bounds::of(&piece.triangles).min[1];
        let stands = standing.get(piece.id.as_str());
        if stands.is_none_or(|&(_, under)| under) {
            floor = floor.min(low);
        }
        if let Some(&(group, _)) = stands {
            let lowest = lows.entry(group).or_insert(low);
            *lowest = lowest.min(low);
        }
    }
    for piece in pieces {
        let stands = standing.get(piece.id.as_str());
        if let Some(low) = stands.and_then(|(group, _)| lows.get(group)) {
            shift(&mut piece.triangles, [0.0, floor - low, 0.0]);
        }
    }
}

/// Builds a `<model>`. Parts written straight under it after the first one attach to the first.
pub(crate) fn build(el: &Element) -> Result<Solid, CanvasError> {
    debug_assert_eq!(el.kind, Kind::Model);
    let mut pieces: Vec<Piece> = Vec::new();
    let mut base: Option<(&str, Bounds)> = None;
    if let Some(first) = el.children.first() {
        let placing = [
            "side", "align", "gap", "inset", "offset", "mirror", "repeat", "ring", "on",
        ];
        if let Some(name) = placing.iter().find(|name| first.attr(name).is_some()) {
            let message = format!("the first part stands on the floor, so it takes no `{name}`");
            return Err(wrong(first, message));
        }
    }
    let mut all = Vec::new();
    el.walk(&mut all);
    let mut named: Named = all
        .iter()
        .filter_map(|e| Some((e.attr("on")?, None)))
        .collect();
    let mut standing = Standing::new();
    for child in &el.children {
        let under = base.as_ref().map(|(id, bounds)| (*id, bounds));
        let group = part(child, under, &mut named, &mut standing)?;
        base = base.or_else(|| {
            let first = group.first()?;
            Some((child.id.as_str(), Bounds::of(&first.triangles)))
        });
        pieces.extend(group);
        let total: usize = pieces.iter().map(|p| p.triangles.len()).sum();
        if total > MAX_TRIANGLES {
            return Err(wrong(el, "has too much detail; split the model"));
        }
    }
    if pieces.is_empty() {
        return Err(wrong(el, "holds no <part>"));
    }
    stand(&mut pieces, &standing);
    let bounds = bounds(&pieces);
    Ok(Solid {
        pieces,
        bounds,
        name: el.attr("name").unwrap_or("Model").to_string(),
        units: el.attr("units").unwrap_or("mm").to_string(),
    })
}

/// Parts that nothing holds up: each group joined neither to the first part nor to the floor it
/// stands on, as the id of its first part and how many more are in it.
pub(crate) fn floating(solid: &Solid) -> Vec<(&str, usize)> {
    let boxes: Vec<Bounds> = solid
        .pieces
        .iter()
        .map(|p| Bounds::of(&p.triangles))
        .collect();
    let slack = solid.bounds.size().into_iter().fold(0.0, f32::max) / 1000.0;
    // Those not yet in a group, so that a model held together is walked once.
    let mut loose: Vec<usize> = (0..boxes.len()).collect();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    while !loose.is_empty() {
        let mut joined = vec![loose.remove(0)];
        let mut next = 0;
        while next < joined.len() {
            let from = boxes[joined[next]];
            loose.retain(|&i| {
                let held = from.touches(&boxes[i], slack);
                if held {
                    joined.push(i);
                }
                !held
            });
            next += 1;
        }
        groups.push(joined);
    }
    let low = |joined: &[usize]| {
        joined
            .iter()
            .fold(f32::MAX, |low, &i| low.min(boxes[i].min[1]))
    };
    let floor = groups.first().map_or(0.0, |first| low(first));
    let mut seen = HashSet::new();
    let mut out: Vec<(&str, usize)> = Vec::new();
    for joined in groups.iter().skip(1) {
        let id = solid.pieces[joined[0]].id.as_str();
        // Copies of one part share its id, and one word on it is enough.
        if (low(joined) - floor).abs() > slack && seen.insert(id) {
            out.push((id, joined.len() - 1));
        }
    }
    out
}

#[cfg(test)]
mod tests;
