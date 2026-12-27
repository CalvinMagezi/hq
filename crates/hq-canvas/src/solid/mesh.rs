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
