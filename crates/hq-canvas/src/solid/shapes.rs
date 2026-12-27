//! Triangle meshes. Every solid is either a profile turned around the upright axis or a flat
//! outline pushed back into depth, so two functions make them all.

use std::collections::HashMap;
use std::f32::consts::TAU;

pub(crate) type Vec3 = [f32; 3];
pub(crate) type Triangle = [Vec3; 3];

/// Sides of a full circle. Enough to read as round at the sizes a phone shows.
pub(crate) const SEGMENTS: usize = 40;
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
