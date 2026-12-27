//! Triangle meshes. Every solid is either a profile turned around the upright axis or a flat
//! outline pushed back into depth, so two functions make them all.

use std::f32::consts::TAU;

pub(crate) type Vec3 = [f32; 3];
pub(crate) type Triangle = [Vec3; 3];

/// Sides of a full circle. Enough to read as round at the sizes a phone shows.
pub(crate) const SEGMENTS: usize = 40;

/// Turns a profile of `(radius, height)` points around the y axis.
pub(crate) fn revolve(profile: &[(f32, f32)]) -> Vec<Triangle> {
    let mut out = Vec::with_capacity(profile.len() * SEGMENTS * 2);
    for i in 0..SEGMENTS {
        let (s0, c0) = (TAU * i as f32 / SEGMENTS as f32).sin_cos();
        let (s1, c1) = (TAU * (i + 1) as f32 / SEGMENTS as f32).sin_cos();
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

/// An outline in the x and y plane given depth along z, centred on z = 0.
pub(crate) fn extrude(outline: &[(f32, f32)], depth: f32) -> Option<Vec<Triangle>> {
    if outline.len() < 3 || crosses_itself(outline) {
        return None;
    }
    let half = depth / 2.0;
    let at = |i: usize, z: f32| [outline[i].0, outline[i].1, z];
    let mut out = Vec::new();
    for [a, b, c] in ears(outline)? {
        out.push([at(a, half), at(b, half), at(c, half)]);
        out.push([at(a, -half), at(c, -half), at(b, -half)]);
    }
    for i in 0..outline.len() {
        let j = (i + 1) % outline.len();
        out.push([at(i, half), at(i, -half), at(j, -half)]);
        out.push([at(i, half), at(j, -half), at(j, half)]);
    }
    Some(out)
}
