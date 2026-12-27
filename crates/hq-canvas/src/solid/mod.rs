//! 3D models. The agent writes parts with real sizes and says which face of which part each one
//! sits against (a part nested in a part is attached to it); the positions are worked out here.
//! `x` is to the right, `y` is up and `z` comes towards the viewer.

mod mesh;
mod raster;
mod shapes;
mod sheet;

use std::sync::OnceLock;

use crate::CanvasError;
use crate::model::{Element, Kind};
use crate::theme::{self, Rgba};
pub(crate) use mesh::bytes as mesh_bytes;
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
            Some(p) if p.len() == 2 || p.len() == 3 => out.push(p),
            _ => return Err(wrong(el, format!("`{word}` in `{name}` is not {what}"))),
        }
    }
    Ok(out)
}

fn path(el: &Element) -> Result<Vec<Vec3>, CanvasError> {
    let written = points(el, "points", "a point like 0,0 or 0,40,10")?;
    if written.len() < 2 || written.len() > MAX_POINTS {
        return Err(wrong(
            el,
            "a pipe needs from 2 to 200 `points` like \"0,0 0,40 30,40\"",
        ));
    }
    let at = |p: &Vec<f32>| [p[0], p[1], p.get(2).copied().unwrap_or(0.0)];
    Ok(written.iter().map(at).collect())
}

/// Whether `at` is inside the outline and further than `r` from each of its sides.
fn clear_of(outline: &[(f32, f32)], at: (f32, f32), r: f32) -> bool {
    let mut inside = false;
    for i in 0..outline.len() {
        let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
        if (a.1 > at.1) != (b.1 > at.1) && at.0 < a.0 + (b.0 - a.0) * (at.1 - a.1) / (b.1 - a.1) {
            inside = !inside;
        }
        let side = (b.0 - a.0, b.1 - a.1);
        let long = (side.0 * side.0 + side.1 * side.1).max(f32::MIN_POSITIVE);
        let t = (((at.0 - a.0) * side.0 + (at.1 - a.1) * side.1) / long).clamp(0.0, 1.0);
        if (at.0 - a.0 - t * side.0).hypot(at.1 - a.1 - t * side.1) <= r {
            return false;
        }
    }
    inside
}

/// The round holes written as `holes="x,y,dia"`, each inside the outline and apart from the rest.
fn holes(el: &Element, outline: &[(f32, f32)]) -> Result<Vec<Vec<(f32, f32)>>, CanvasError> {
    let written = points(el, "holes", "a hole like x,y,dia")?;
    if written.len() > MAX_HOLES {
        return Err(wrong(el, "has more than 64 `holes`"));
    }
    let mut placed: Vec<(f32, f32, f32)> = Vec::new();
    let mut out = Vec::new();
    for hole in &written {
        let [x, y, dia] = hole[..] else {
            return Err(wrong(el, "each of `holes` is x,y,dia"));
        };
        // Far from zero a corner lands less exactly, so holes there keep further apart.
        let r = dia / 2.0;
        let spare = r + (x.abs() + y.abs()) * f32::EPSILON * 4.0;
        if r <= 0.0 || !clear_of(outline, (x, y), spare) {
            return Err(wrong(
                el,
                format!("the hole at {x},{y} is not inside the outline"),
            ));
        }
        if placed
            .iter()
            .any(|&(px, py, pr)| (x - px).hypot(y - py) <= spare + pr)
        {
            return Err(wrong(el, format!("the hole at {x},{y} runs into another")));
        }
        placed.push((x, y, spare));
        let around = (0..HOLE_SIDES).map(|i| {
            let (s, c) = (std::f32::consts::TAU * i as f32 / HOLE_SIDES as f32).sin_cos();
            (x + r * c, y + r * s)
        });
        out.push(around.collect());
    }
    Ok(out)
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
    let round = number(el, "round")?.unwrap_or(0.0).max(0.0);
    let straight = kind == "box" || (kind == "cylinder" && el.attr("top").is_none());
    if round > 0.0 && !straight {
        return Err(wrong(el, "`round` is for a box or a straight cylinder"));
    }
    let holed = el.attr("holes").is_some();
    if holed && !(kind == "extrude" || kind == "box" && round == 0.0) {
        return Err(wrong(
            el,
            "`holes` go through a box without `round`, or an extrude",
        ));
    }
    let mut triangles = match kind {
        "box" if round > 0.0 => {
            let half = [size(el, "w")?, size(el, "h")?, size(el, "d")?].map(|v| v / 2.0);
            rounded_box(half, half.into_iter().fold(round, f32::min))
        }
        "box" => {
            let (w, h) = (size(el, "w")? / 2.0, size(el, "h")? / 2.0);
            let face = [(-w, -h), (w, -h), (w, h), (-w, h)];
            extrude(&face, &holes(el, &face)?, size(el, "d")?)
                .ok_or_else(|| wrong(el, "cannot be drawn"))?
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
            extrude(&round, &holes(el, &round)?, size(el, "d")?)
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
    for word in el.attr("align").unwrap_or_default().split_whitespace() {
        if word == "center" || word == "centre" {
            continue;
        }
        let (axis, way) = face(word)
            .ok_or_else(|| wrong(el, "`align` takes left, right, top, bottom, front, back"))?;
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
        let centre = host.centre();
        let template = group;
        group = Vec::new();
        for i in 0..ring {
            group.extend(template.iter().cloned().map(|mut p| {
                shift(&mut p.triangles, [-centre[0], 0.0, -centre[2]]);
                turn(&mut p.triangles, &[0.0, 360.0 * i as f32 / ring as f32]);
                shift(&mut p.triangles, [centre[0], 0.0, centre[2]]);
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

/// A part with everything attached to it, placed against `host`.
fn part(el: &Element, host: Option<&Bounds>) -> Result<Vec<Piece>, CanvasError> {
    let mut triangles = shape(el)?;
    let own = Bounds::of(&triangles);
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
    for child in &el.children {
        group.extend(part(child, Some(&placed))?);
        let total: usize = group.iter().map(|p| p.triangles.len()).sum();
        if total > MAX_TRIANGLES {
            return Err(wrong(el, "has too much detail; split the model"));
        }
    }
    match host {
        Some(host) => copies(el, group, host),
        None => Ok(group),
    }
}

/// Builds a `<model>`. Parts written straight under it after the first one attach to the first.
pub(crate) fn build(el: &Element) -> Result<Solid, CanvasError> {
    debug_assert_eq!(el.kind, Kind::Model);
    let mut pieces: Vec<Piece> = Vec::new();
    let mut base: Option<Bounds> = None;
    if let Some(first) = el.children.first() {
        let placing = [
            "side", "align", "gap", "inset", "offset", "mirror", "repeat", "ring",
        ];
        if let Some(name) = placing.iter().find(|name| first.attr(name).is_some()) {
            let message = format!("the first part stands on the floor, so it takes no `{name}`");
            return Err(wrong(first, message));
        }
    }
    for child in &el.children {
        let group = part(child, base.as_ref())?;
        base = base.or_else(|| group.first().map(|p| Bounds::of(&p.triangles)));
        pieces.extend(group);
        let total: usize = pieces.iter().map(|p| p.triangles.len()).sum();
        if total > MAX_TRIANGLES {
            return Err(wrong(el, "has too much detail; split the model"));
        }
    }
    if pieces.is_empty() {
        return Err(wrong(el, "holds no <part>"));
    }
    let bounds = bounds(&pieces);
    Ok(Solid { pieces, bounds })
}

/// The ids of parts that touch nothing else, which a real object would drop.
pub(crate) fn floating(solid: &Solid) -> Vec<&str> {
    let boxes: Vec<Bounds> = solid
        .pieces
        .iter()
        .map(|p| Bounds::of(&p.triangles))
        .collect();
    let slack = solid.bounds.size().into_iter().fold(0.0, f32::max) / 1000.0;
    let mut alone: Vec<&str> = boxes
        .iter()
        .enumerate()
        .filter(|(i, b)| {
            boxes.len() > 1
                && !boxes
                    .iter()
                    .enumerate()
                    .any(|(j, other)| *i != j && b.touches(other, slack))
        })
        .map(|(i, _)| solid.pieces[i].id.as_str())
        .collect();
    alone.dedup();
    alone
}

#[cfg(test)]
mod tests;
