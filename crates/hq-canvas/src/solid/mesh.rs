//! A model's triangles as bytes a graphics chip takes as they are, for the apps' turning view.

use super::Solid;

/// Bytes of one corner: position and normal as little-endian floats, then red, green, blue and the
/// finish.
pub(crate) const STRIDE: usize = 28;

/// Every triangle of the model, centred and scaled so that it fits a ball of radius 1 and can be
/// turned any way inside a square.
pub(crate) fn bytes(solid: &Solid) -> Vec<u8> {
    let centre = solid.bounds.centre();
    let corners = || {
        solid
            .pieces
            .iter()
            .flat_map(|p| p.triangles.iter().flatten())
    };
    let radius = corners()
        .map(|p| (0..3).map(|a| (p[a] - centre[a]).powi(2)).sum::<f32>())
        .fold(0.0, f32::max)
        .sqrt()
        .max(f32::MIN_POSITIVE);
    let mut out = Vec::with_capacity(corners().count() * STRIDE);
    for piece in &solid.pieces {
        for (triangle, normals) in piece.triangles.iter().zip(piece.normals()) {
            for (p, n) in triangle.iter().zip(normals) {
                for v in [0, 1, 2]
                    .map(|a| (p[a] - centre[a]) / radius)
                    .iter()
                    .chain(n)
                {
                    out.extend_from_slice(&v.to_le_bytes());
                }
                out.extend_from_slice(&[
                    piece.color.r,
                    piece.color.g,
                    piece.color.b,
                    piece.finish as u8,
                ]);
            }
        }
    }
    out
}

/// [`bytes`] with whole numbers for the floats, which a graphics chip reads back as -1 to 1. A
/// corner is 14 bytes: position (3 int16), normal (3 int8), a pad, then colour and finish.
pub(crate) fn small_bytes(solid: &Solid) -> Vec<u8> {
    let full = bytes(solid);
    let mut out = Vec::with_capacity(full.len() / 2);
    for corner in full.as_chunks::<STRIDE>().0 {
        let number = |i: usize| {
            let at = i * 4;
            f32::from_le_bytes([corner[at], corner[at + 1], corner[at + 2], corner[at + 3]])
        };
        for i in 0..3 {
            let v = (number(i).clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
        for i in 3..6 {
            let v = (number(i).clamp(-1.0, 1.0) * f32::from(i8::MAX)).round() as i8;
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.push(0);
        out.extend_from_slice(&corner[24..28]);
    }
    out
}
