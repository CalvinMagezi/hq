//! Triangle meshes. Every solid is either a profile turned around the upright axis or a flat
//! outline pushed back into depth, so two functions make them all.

use std::collections::HashMap;
use std::f32::consts::TAU;

pub(crate) type Vec3 = [f32; 3];
pub(crate) type Triangle = [Vec3; 3];

/// Sides of a full circle. Enough to read as round at the sizes a phone shows.
pub(crate) const SEGMENTS: usize = 40;
/// Sides around a pipe.
const PIPE_SIDES: usize = 20;
/// The most of a turn drawn as one straight piece of a bent pipe, in degrees.
const BEND_STEP: f32 = 12.0;
/// Two legs this nearly in line are one straight run (cosine).
const STRAIGHT: f32 = 0.999_999;
/// Sides of a quarter circle on a rounded edge.
const CORNER_STEPS: usize = 4;
/// Faces meeting at less than this angle are one round surface to the light (cosine of 40 degrees).
const SMOOTH: f32 = 0.766;
/// A corner shared by more faces than this stays flat, so a tangled outline cannot stall a phone.
const MAX_FAN: usize = 128;
/// Two faces this close in direction are the two halves of one flat piece (cosine).
const SAME: f32 = 0.999_99;

pub(crate) fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn normalise(n: Vec3) -> Vec3 {
    // Measured against the largest part first, so that squaring a tiny one does not lose it.
    let large = n.iter().fold(f32::MIN_POSITIVE, |m, v| m.max(v.abs()));
    let n = n.map(|v| v / large);
    let long = dot(n, n).sqrt().max(f32::MIN_POSITIVE);
    n.map(|v| v / long)
}

/// The way a face looks, as long as twice its area.
pub(crate) fn across(t: &Triangle) -> Vec3 {
    let u = [0, 1, 2].map(|a| t[1][a] - t[0][a]);
    let v = [0, 1, 2].map(|a| t[2][a] - t[0][a]);
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

/// The way each corner looks, so that a curve is lit without stripes and a box keeps its edges.
/// Each direction counts once, by its largest face: a flat face stays flat beside a rounded edge,
/// and it does not matter which way a neighbouring quad was cut in two.
pub(crate) fn corner_normals(triangles: &[Triangle]) -> Vec<[Vec3; 3]> {
    let areas: Vec<Vec3> = triangles.iter().map(across).collect();
    let faces: Vec<Vec3> = areas.iter().map(|n| normalise(*n)).collect();
    // Adding zero makes -0.0 and 0.0 the same corner.
    let key = |p: Vec3| p.map(|v| (v + 0.0).to_bits());
    let mut meeting: HashMap<[u32; 3], Vec<usize>> = HashMap::new();
    for (i, t) in triangles.iter().enumerate() {
        for p in t {
            meeting.entry(key(*p)).or_default().push(i);
        }
    }
    let corner = |i: usize, p: Vec3| {
        let around = &meeting[&key(p)];
        if around.len() > MAX_FAN {
            return faces[i];
        }
        let mut sides: Vec<(Vec3, Vec3)> = Vec::new();
        for &j in around.iter().filter(|&&j| dot(faces[i], faces[j]) > SMOOTH) {
            match sides.iter_mut().find(|side| dot(side.0, faces[j]) > SAME) {
                Some(side) if dot(areas[j], areas[j]) > dot(side.1, side.1) => side.1 = areas[j],
                Some(_) => {}
                None => sides.push((faces[j], areas[j])),
            }
        }
        let sum = sides
            .iter()
            .fold([0.0; 3], |sum, side| [0, 1, 2].map(|a| sum[a] + side.1[a]));
        normalise(sum)
    };
    let each = triangles.iter().enumerate();
    each.map(|(i, t)| t.map(|p| corner(i, p))).collect()
}

/// A quarter circle starting at `from` degrees, as (cosine, sine). Near-zeros are exact zeros so
/// that corners which should meet do.
fn quarter(from: f32) -> impl Iterator<Item = (f32, f32)> {
    let exact = |v: f32| if v.abs() < 1e-6 { 0.0 } else { v };
    (0..=CORNER_STEPS).map(move |i| {
        let (s, c) = (from + 90.0 * i as f32 / CORNER_STEPS as f32)
            .to_radians()
            .sin_cos();
        (exact(c), exact(s))
    })
}

/// A box of half sizes `half` with every edge rounded to `r`, centred on the origin.
pub(crate) fn rounded_box(half: Vec3, r: f32) -> Vec<Triangle> {
    // All but fully rounded is fully rounded, so that no sliver of a flat face is left.
    let core = half.map(|h| if h - r > h * 1e-4 { h - r } else { 0.0 });
    let around: Vec<(f32, f32, f32, f32)> = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
        .into_iter()
        .enumerate()
        .flat_map(|(q, (x, z))| quarter(q as f32 * 90.0).map(move |(c, s)| (x, z, c, s)))
        .collect();
    let rings: Vec<Vec<Vec3>> = [(-1.0, -90.0), (1.0, 0.0)]
        .into_iter()
        .flat_map(|(y, from)| quarter(from).map(move |(c, s)| (y, c, s)))
        .map(|(y, level, rise)| {
            let at = |&(x, z, c, s): &(f32, f32, f32, f32)| {
                [
                    x * core[0] + r * level * c,
                    y * core[1] + r * rise,
                    z * core[2] + r * level * s,
                ]
            };
            around.iter().map(at).collect()
        })
        .collect();
    let n = around.len();
    let mut out = Vec::new();
    for pair in rings.windows(2) {
        for i in 0..n {
            let j = (i + 1) % n;
            out.push([pair[0][i], pair[0][j], pair[1][j]]);
            out.push([pair[0][i], pair[1][j], pair[1][i]]);
        }
    }
    // The flat bottom and top.
    for ring in [&rings[0], &rings[rings.len() - 1]] {
        out.extend((1..n - 1).map(|i| [ring[0], ring[i], ring[i + 1]]));
    }
    // Only faces with two corners in one place go: a thin one still closes the surface.
    out.retain(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]);
    // Convex and centred, so outward is away from the middle.
    for t in &mut out {
        if dot(across(t), t[0]) < 0.0 {
            t.swap(1, 2);
        }
    }
    out
}

/// The profile of an upright cylinder whose two rims are rounded to `k`.
pub(crate) fn rounded_profile(radius: f32, h: f32, k: f32) -> Vec<(f32, f32)> {
    let rim = |from: f32, y: f32| quarter(from).map(move |(c, s)| (radius - k + k * c, y + k * s));
    let mut out = vec![(0.0, 0.0)];
    out.extend(rim(270.0, k));
    out.extend(rim(0.0, h - k));
    out.push((0.0, h));
    // At half the height or the whole radius, two points fall on each other.
    out.dedup();
    out
}

/// Turns a profile of `(radius, height)` points around the y axis.
pub(crate) fn revolve(profile: &[(f32, f32)]) -> Vec<Triangle> {
    let mut out = Vec::with_capacity(profile.len() * SEGMENTS * 2);
    for i in 0..SEGMENTS {
        let (s0, c0) = (TAU * i as f32 / SEGMENTS as f32).sin_cos();
        // Back to the first side exactly, so the seam is lit like the rest.
        let next = (i + 1) % SEGMENTS;
        let (s1, c1) = (TAU * next as f32 / SEGMENTS as f32).sin_cos();
        for pair in profile.windows(2) {
            let ((r0, y0), (r1, y1)) = (pair[0], pair[1]);
            let a = [r0 * c0, y0, r0 * s0];
            let b = [r0 * c1, y0, r0 * s1];
            let c = [r1 * c1, y1, r1 * s1];
            let d = [r1 * c0, y1, r1 * s0];
            // A point on the axis makes one of the two triangles empty.
            if r0 > 0.0 {
                out.push([a, c, b]);
            }
            if r1 > 0.0 {
                out.push([a, d, c]);
            }
        }
    }
    out
}

fn cross(o: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
}

fn inside(p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
    cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
}

/// Whether two sides of the outline that do not share a corner cross each other.
fn crosses_itself(points: &[(f32, f32)]) -> bool {
    let n = points.len();
    let edge = |i: usize| (points[i], points[(i + 1) % n]);
    (0..n).any(|i| {
        (i + 2..n).filter(|&j| (j + 1) % n != i).any(|j| {
            let ((a, b), (c, d)) = (edge(i), edge(j));
            cross(a, b, c) * cross(a, b, d) < 0.0 && cross(c, d, a) * cross(c, d, b) < 0.0
        })
    })
}

/// Cuts a simple polygon into triangles by clipping ears. `None` when the outline crosses itself.
fn ears(points: &[(f32, f32)]) -> Option<Vec<[usize; 3]>> {
    let mut ring: Vec<usize> = (0..points.len()).collect();
    let area: f32 = (0..points.len())
        .map(|i| cross((0.0, 0.0), points[i], points[(i + 1) % points.len()]))
        .sum();
    if area < 0.0 {
        ring.reverse();
    }
    let mut out = Vec::with_capacity(points.len().saturating_sub(2));
    while ring.len() > 3 {
        let n = ring.len();
        let ear = (0..n).find(|&i| {
            let (a, b, c) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            cross(points[a], points[b], points[c]) > 0.0
                && !ring.iter().any(|&p| {
                    p != a && p != b && p != c && inside(points[p], points[a], points[b], points[c])
                })
        })?;
        out.push([ring[(ear + n - 1) % n], ring[ear], ring[(ear + 1) % n]]);
        ring.remove(ear);
    }
    out.push([ring[0], ring[1], ring[2]]);
    Some(out)
}

type Flat = (f32, f32);

/// Fills an outline that has holes, in level strips. Across a strip, what lies between the first
/// and second edge is inside, between the second and third outside, and so on.
fn strips(loops: &[&[Flat]]) -> Vec<[Flat; 3]> {
    let edges: Vec<(Flat, Flat)> = loops
        .iter()
        .flat_map(|l| (0..l.len()).map(move |i| (l[i], l[(i + 1) % l.len()])))
        .collect();
    let mut levels: Vec<f32> = edges.iter().map(|e| e.0.1).collect();
    levels.sort_by(f32::total_cmp);
    levels.dedup();
    let mut out = Vec::new();
    for level in levels.windows(2) {
        let (low, high) = (level[0], level[1]);
        // No corner lies between two levels, so an edge either spans the strip or misses it.
        let mut crossing: Vec<(f32, f32)> = edges
            .iter()
            .filter(|(a, b)| a.1.min(b.1) <= low && a.1.max(b.1) >= high)
            .map(|&(a, b)| {
                let x = |y: f32| a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1);
                (x(low), x(high))
            })
            .collect();
        // Added exactly, so that two edges a hair apart do not sort as one.
        let middle = |c: &(f32, f32)| f64::from(c.0) + f64::from(c.1);
        crossing.sort_by(|a, b| middle(a).total_cmp(&middle(b)));
        for pair in crossing.as_chunks::<2>().0 {
            let [(l0, l1), (r0, r1)] = *pair;
            out.push([(l0, low), (r0, low), (r1, high)]);
            out.push([(l0, low), (r1, high), (l1, high)]);
        }
    }
    out.retain(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]);
    out
}

/// An outline in the x and y plane given depth along z, centred on z = 0. Holes must lie inside
/// it and apart from each other.
pub(crate) fn extrude(outline: &[Flat], holes: &[Vec<Flat>], depth: f32) -> Option<Vec<Triangle>> {
    if outline.len() < 3 || crosses_itself(outline) {
        return None;
    }
    let half = depth / 2.0;
    let faces = if holes.is_empty() {
        let corners = ears(outline)?;
        corners.iter().map(|t| t.map(|i| outline[i])).collect()
    } else {
        let mut loops = vec![outline];
        loops.extend(holes.iter().map(Vec::as_slice));
        strips(&loops)
    };
    let mut out = Vec::new();
    for [a, b, c] in faces {
        let at = |p: Flat, z: f32| [p.0, p.1, z];
        out.push([at(a, half), at(b, half), at(c, half)]);
        out.push([at(a, -half), at(c, -half), at(b, -half)]);
    }
    // The outline runs anticlockwise and a hole clockwise, however each was written, so that
    // every wall looks away from the solid.
    let turned = |l: &[Flat], anticlockwise: bool| {
        let area: f32 = (0..l.len())
            .map(|i| cross((0.0, 0.0), l[i], l[(i + 1) % l.len()]))
            .sum();
        let mut l = l.to_vec();
        if (area > 0.0) != anticlockwise {
            l.reverse();
        }
        l
    };
    let mut walls = vec![turned(outline, true)];
    walls.extend(holes.iter().map(|h| turned(h, false)));
    for wall in walls {
        for i in 0..wall.len() {
            let (p, q) = (wall[i], wall[(i + 1) % wall.len()]);
            out.push([[p.0, p.1, half], [p.0, p.1, -half], [q.0, q.1, -half]]);
            out.push([[p.0, p.1, half], [q.0, q.1, -half], [q.0, q.1, half]]);
        }
    }
    Some(out)
}

fn plus(a: Vec3, b: Vec3) -> Vec3 {
    [0, 1, 2].map(|i| a[i] + b[i])
}

fn minus(a: Vec3, b: Vec3) -> Vec3 {
    [0, 1, 2].map(|i| a[i] - b[i])
}

fn times(a: Vec3, by: f32) -> Vec3 {
    a.map(|v| v * by)
}

fn cross3(a: Vec3, b: Vec3) -> Vec3 {
    across(&[[0.0; 3], a, b])
}

fn long(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}

/// The line a pipe of radius `r` follows: the written points with each corner bent to about
/// `bend`, and never so tightly that the pipe folds into itself.
pub(crate) fn bent(points: &[Vec3], bend: f32, r: f32) -> Result<Vec<Vec3>, &'static str> {
    const NOWHERE: &str = "`points` must go somewhere and not double back";
    const TIGHT: &str = "`points` turn more tightly than the pipe is thick; lengthen the legs \
                         or use a smaller `dia`";
    let mut points = points.to_vec();
    points.dedup();
    // A loop starts in the middle of a side, so that every corner bends and the ends meet straight.
    if points.len() > 3 && points.first() == points.last() {
        let middle = times(plus(points[0], points[1]), 0.5);
        points[0] = middle;
        points.push(middle);
    }
    if points.len() < 2 {
        return Err(NOWHERE);
    }
    // A point part way along a straight run is no corner, and would only shorten the room beside it.
    let end = points[points.len() - 1];
    let mut corners = vec![points[0]];
    for pair in points[1..].windows(2) {
        let from = corners[corners.len() - 1];
        let on = dot(
            normalise(minus(pair[0], from)),
            normalise(minus(pair[1], pair[0])),
        );
        if on <= STRAIGHT {
            corners.push(pair[0]);
        }
    }
    corners.push(end);
    let points = corners;
    let mut out = vec![points[0]];
    for (i, corner) in points.windows(3).enumerate() {
        let (a, p, b) = (corner[0], corner[1], corner[2]);
        let (u, v) = (normalise(minus(a, p)), normalise(minus(b, p)));
        let between = dot(u, v).clamp(-1.0, 1.0);
        if between > 0.999 {
            return Err(NOWHERE);
        }
        let angle = between.acos();
        // A leg between two corners is shared by both bends; an end leg belongs to one.
        let before = long(minus(a, p)) / if i == 0 { 1.0 } else { 2.0 };
        let after = long(minus(b, p)) / if i + 3 == points.len() { 1.0 } else { 2.0 };
        let room = before.min(after);
        let (sin, cos) = (angle / 2.0).sin_cos();
        // The curve is tightest half way round, where its radius is `reach * sin² / cos`.
        let least = r * cos / (sin * sin);
        if room < least {
            return Err(TIGHT);
        }
        let reach = (bend * cos / sin).max(least).min(room);
        let (from, to) = (plus(p, times(u, reach)), plus(p, times(v, reach)));
        let turned = (std::f32::consts::PI - angle).to_degrees();
        let steps = (turned / BEND_STEP).ceil().max(1.0) as usize;
        out.extend((0..=steps).map(|i| {
            let s = i as f32 / steps as f32;
            let ends = plus(times(from, (1.0 - s) * (1.0 - s)), times(to, s * s));
            plus(ends, times(p, 2.0 * s * (1.0 - s)))
        }));
    }
    out.push(end);
    // Two bends that meet half way leave points all but on top of each other.
    out.dedup_by(|a, b| long(minus(*a, *b)) <= r * 1e-3);
    if out.len() < 2 {
        return Err(NOWHERE);
    }
    // Exactly, so that a loop is known by its ends.
    let last = out.len() - 1;
    out[last] = end;
    Ok(out)
}

/// A round rod of radius `r` along `path`, with flat ends.
pub(crate) fn sweep(path: &[Vec3], r: f32) -> Vec<Triangle> {
    let last = path.len() - 1;
    let ahead = |i: usize| normalise(minus(path[(i + 1).min(last)], path[i.saturating_sub(1)]));
    // Any direction across the first stretch starts the rings; each one carries it on, so that
    // the rod does not twist.
    let first = ahead(0);
    let away = if first[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let mut side = normalise(cross3(first, away));
    let frames: Vec<(Vec3, Vec3)> = (0..path.len())
        .map(|i| {
            let along = ahead(i);
            side = normalise(minus(side, times(along, dot(side, along))));
            (along, side)
        })
        .collect();
    // A loop comes back with its ring turned; that turn is shared out so that the ends meet.
    let closed = last > 1 && path[0] == path[last];
    let (end, start) = (frames[last].1, frames[0].1);
    let twist = if closed {
        dot(frames[0].0, cross3(end, start)).atan2(dot(end, start))
    } else {
        0.0
    };
    let mut rings: Vec<Vec<Vec3>> = path
        .iter()
        .zip(&frames)
        .enumerate()
        .map(|(i, (&p, &(along, side)))| {
            let up = cross3(along, side);
            let turned = twist * i as f32 / last as f32;
            (0..PIPE_SIDES)
                .map(|k| {
                    let (s, c) = (TAU * k as f32 / PIPE_SIDES as f32 + turned).sin_cos();
                    plus(p, plus(times(side, r * c), times(up, r * s)))
                })
                .collect()
        })
        .collect();
    if closed {
        rings[last] = rings[0].clone();
    }
    let next = |k: usize| (k + 1) % PIPE_SIDES;
    let mut out = Vec::new();
    for pair in rings.windows(2) {
        for k in 0..PIPE_SIDES {
            out.push([pair[0][k], pair[0][next(k)], pair[1][next(k)]]);
            out.push([pair[0][k], pair[1][next(k)], pair[1][k]]);
        }
    }
    for k in (0..PIPE_SIDES).filter(|_| !closed) {
        out.push([path[0], rings[0][next(k)], rings[0][k]]);
        out.push([path[last], rings[last][k], rings[last][next(k)]]);
    }
    out
}
