//! Draws a model to pixels on the processor, with a depth buffer. No GPU, so it works the same
//! on a server, a laptop and the phone that hosts HQ.

use std::io::Cursor;

use image::{ImageFormat, RgbaImage};

use super::shapes::{Vec3, across, dot, normalise};
use super::{Finish, Solid};

/// Samples along each side of one output pixel.
const SAMPLES: usize = 2;
/// Light from above, a little to the left and in front of the viewer.
const LIGHT: Vec3 = [-0.37, 0.56, 0.74];
/// The share of its colour every face keeps, what the light adds, and what the sky adds to faces
/// that look up. The apps' turning views use the same four numbers.
const AMBIENT: f32 = 0.45;
const KEY: f32 = 0.48;
const SKY: f32 = 0.15;
/// White added where a face looks into the light, so that dark parts still show their shape.
const SHEEN: f32 = 0.10;
/// Half way between the light and the viewer, where a shiny face throws the light back.
const GLINT: Vec3 = [-0.198, 0.299, 0.933];
/// A colour with every channel under this takes a lighter line, not a darker one.
const DARK: u8 = 70;
const DARK_LIFT: u8 = 50;
/// How much nearer, in samples, a later face must be to cover an earlier one, so that two faces
/// in the same plane do not speckle.
const TIE: f32 = 0.002;
/// Faces meeting at a sharper angle than this get a line between them (cosine).
const CREASE: f32 = 0.82;
/// How dark the lines around parts and creases are.
const LINE_SHADE: f32 = 0.45;
/// The most samples tested for one picture, about two seconds of a phone's core. Real objects use
/// a small part of it; thousands of large faces stacked on each other stop here.
const MAX_TESTED: usize = 150_000_000;
/// Room around the model in its cell, as a share of the cell.
const MARGIN: f32 = 0.08;

/// Where the viewer stands: turned `yaw` degrees around the upright axis, then `pitch` above.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct View {
    pub yaw: f32,
    pub pitch: f32,
}

impl View {
    pub(crate) const ANGLED: View = View {
        yaw: -35.0,
        pitch: 25.0,
    };
    pub(crate) const FRONT: View = View {
        yaw: 0.0,
        pitch: 0.0,
    };
    pub(crate) const SIDE: View = View {
        yaw: -90.0,
        pitch: 0.0,
    };
    pub(crate) const TOP: View = View {
        yaw: 0.0,
        pitch: 90.0,
    };

    /// A model point as the viewer sees it: right, up and towards the eye.
    pub(crate) fn apply(&self, p: Vec3) -> Vec3 {
        let (sy, cy) = self.yaw.to_radians().sin_cos();
        let (sp, cp) = self.pitch.to_radians().sin_cos();
        let (x, z) = (p[0] * cy + p[2] * sy, p[2] * cy - p[0] * sy);
        [x, p[1] * cp - z * sp, p[1] * sp + z * cp]
    }
}

/// The pixels one unit of the model takes so that it fits a cell from every one of `views`.
pub(crate) fn fit(solid: &Solid, views: &[View], w: f32, h: f32) -> f32 {
    let centre = solid.bounds.centre();
    let (mut half_w, mut half_h) = (f32::MIN_POSITIVE, f32::MIN_POSITIVE);
    for view in views {
        for p in solid
            .pieces
            .iter()
            .flat_map(|p| p.triangles.iter().flatten())
        {
            let q = view.apply([0, 1, 2].map(|a| p[a] - centre[a]));
            half_w = half_w.max(q[0].abs());
            half_h = half_h.max(q[1].abs());
        }
    }
    let room = 1.0 - MARGIN * 2.0;
    (w * room / (half_w * 2.0)).min(h * room / (half_h * 2.0))
}

#[derive(Clone, Copy)]
struct Sample {
    depth: f32,
    /// Which piece, counted from 1; 0 is the background.
    piece: u32,
    normal: Vec3,
    color: [u8; 3],
    /// Whether the part's own colour is dark, which decides the colour of its lines.
    dark: bool,
}

const EMPTY: Sample = Sample {
    depth: f32::MIN,
    piece: 0,
    normal: [0.0; 3],
    color: [0; 3],
    dark: false,
};

/// One triangle as the viewer sees it.
struct Face {
    piece: u32,
    normal: Vec3,
    dark: bool,
    /// The colour at each corner, blended across the face as the apps' views do.
    corners: [[f32; 3]; 3],
}

/// The apps' views do the same sums, so change them together.
fn lit(color: [f32; 3], finish: Finish, n: Vec3) -> [f32; 3] {
    let key = dot(n, LIGHT).max(0.0);
    let shade = AMBIENT + KEY * key + SKY * (0.5 + 0.5 * n[1]);
    let shine = dot(n, GLINT).max(0.0);
    color.map(|c| {
        let out = match finish {
            Finish::Matte => c * shade + SHEEN * key * key * 255.0,
            Finish::Gloss => c * shade + 0.5 * shine.powi(30) * 255.0,
            Finish::Metal => {
                let mirrored = 0.2 * n[1].max(0.0) + 0.6 * shine.powi(6);
                c * (0.7 * shade + mirrored) + 0.35 * shine.powi(30) * 255.0
            }
        };
        out.min(255.0)
    })
}

/// Returns how many samples it tested.
fn fill(buffer: &mut [Sample], w: usize, h: usize, t: &[Vec3; 3], face: &Face) -> usize {
    let [a, b, c] = *t;
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area.abs() < 1e-6 {
        return 0;
    }
    let low = |v: f32, max: usize| (v.floor().max(0.0) as usize).min(max);
    let high = |v: f32, max: usize| (v.ceil().max(0.0) as usize).min(max);
    let (x0, x1) = (
        low(a[0].min(b[0]).min(c[0]), w),
        high(a[0].max(b[0]).max(c[0]), w),
    );
    let (y0, y1) = (
        low(a[1].min(b[1]).min(c[1]), h),
        high(a[1].max(b[1]).max(c[1]), h),
    );
    for y in y0..y1 {
        let py = y as f32 + 0.5;
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            let edge = |p: Vec3, q: Vec3| {
                ((q[0] - p[0]) * (py - p[1]) - (q[1] - p[1]) * (px - p[0])) / area
            };
            let (wa, wb, wc) = (edge(b, c), edge(c, a), edge(a, b));
            if wa < 0.0 || wb < 0.0 || wc < 0.0 {
                continue;
            }
            let depth = wa * a[2] + wb * b[2] + wc * c[2];
            let at = &mut buffer[y * w + x];
            if depth > at.depth + TIE {
                let [ca, cb, cc] = face.corners;
                *at = Sample {
                    depth,
                    piece: face.piece,
                    normal: face.normal,
                    dark: face.dark,
                    color: [0, 1, 2].map(|i| (wa * ca[i] + wb * cb[i] + wc * cc[i]) as u8),
                };
            }
        }
    }
    x1.saturating_sub(x0) * y1.saturating_sub(y0)
}

/// Whether a line is drawn between a sample and its neighbour, on its right or else below it.
fn edge_between(a: &Sample, b: &Sample, step: f32, right: bool) -> bool {
    if a.piece != b.piece {
        return true;
    }
    let dot: f32 = (0..3).map(|i| a.normal[i] * b.normal[i]).sum();
    // How much deeper the neighbour would be if a face carried on to it. A step in depth is what
    // neither face explains, so that one seen almost edge on is not taken for a line.
    let slope = |n: Vec3| if right { -n[0] / n[2] } else { n[1] / n[2] };
    let deeper = b.depth - a.depth;
    let jump = (deeper - slope(a.normal))
        .abs()
        .min((deeper - slope(b.normal)).abs());
    a.piece != 0 && (dot < CREASE || jump > step)
}

/// The model seen from `view`, `w` by `h` pixels at `unit` pixels per model unit, on nothing.
pub(crate) fn png(solid: &Solid, view: View, w: u32, h: u32, unit: f32) -> Option<Vec<u8>> {
    let (bw, bh) = (w as usize * SAMPLES, h as usize * SAMPLES);
    let mut buffer = vec![EMPTY; bw.checked_mul(bh)?];
    let centre = solid.bounds.centre();
    let scale = unit * SAMPLES as f32;
    let mut left = MAX_TESTED;
    for (i, piece) in solid.pieces.iter().enumerate() {
        let color = [piece.color.r, piece.color.g, piece.color.b].map(f32::from);
        for (triangle, corners) in piece.triangles.iter().zip(piece.normals()) {
            let seen = triangle.map(|p| view.apply([0, 1, 2].map(|a| p[a] - centre[a])));
            let mut n = normalise(across(&seen));
            let mut corners = corners.map(|c| view.apply(c));
            // Either side of a face may be the one in sight (an open lathe profile).
            if n[2] < 0.0 {
                n = n.map(|v| -v);
                corners = corners.map(|c| c.map(|v| -v));
            }
            let on_screen = seen.map(|p| {
                [
                    bw as f32 / 2.0 + p[0] * scale,
                    bh as f32 / 2.0 - p[1] * scale,
                    p[2] * scale,
                ]
            });
            let face = Face {
                piece: i as u32 + 1,
                normal: n,
                dark: [piece.color.r, piece.color.g, piece.color.b]
                    .iter()
                    .all(|c| *c < DARK),
                corners: corners.map(|c| lit(color, piece.finish, c)),
            };
            if left > 0 {
                left = left.saturating_sub(fill(&mut buffer, bw, bh, &on_screen, &face));
            }
        }
    }

    // A jump in depth of this many sample widths is a step the eye should see.
    let step = 6.0 * SAMPLES as f32;
    let mut out = RgbaImage::new(w, h);
    for (x, y, pixel) in out.enumerate_pixels_mut() {
        let mut sum = [0u32; 4];
        for (dx, dy) in (0..SAMPLES).flat_map(|dy| (0..SAMPLES).map(move |dx| (dx, dy))) {
            let (sx, sy) = (x as usize * SAMPLES + dx, y as usize * SAMPLES + dy);
            let at = buffer[sy * bw + sx];
            let line = (sx + 1 < bw && edge_between(&at, &buffer[sy * bw + sx + 1], step, true))
                || (sy + 1 < bh && edge_between(&at, &buffer[(sy + 1) * bw + sx], step, false));
            let rgba = match (line, at.piece) {
                (false, 0) => continue,
                (true, 0) => [40, 46, 54, 255],
                (true, _) => {
                    let [r, g, b] = at.color.map(|c| match at.dark {
                        true => c + DARK_LIFT,
                        false => (f32::from(c) * LINE_SHADE) as u8,
                    });
                    [r, g, b, 255]
                }
                (false, _) => [at.color[0], at.color[1], at.color[2], 255],
            };
            // Weighted by coverage, so edges fade out instead of darkening.
            for i in 0..3 {
                sum[i] += u32::from(rgba[i]);
            }
            sum[3] += 1;
        }
        let covered = sum[3];
        if covered > 0 {
            let alpha = covered * 255 / (SAMPLES * SAMPLES) as u32;
            pixel.0 = [
                (sum[0] / covered) as u8,
                (sum[1] / covered) as u8,
                (sum[2] / covered) as u8,
                alpha as u8,
            ];
        }
    }
    let mut bytes = Cursor::new(Vec::new());
    out.write_to(&mut bytes, ImageFormat::Png).ok()?;
    Some(bytes.into_inner())
}
