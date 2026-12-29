//! A model as a file for another program: STL for printing, GLB for a 3D viewer or editor.
//!
//! Every part is its own closed shell, so parts that overlap stay overlapping. Slicers join
//! overlapping shells, which is what a model built this way means.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::shapes::{Triangle, Vec3, across, dot, normalise};
use super::{Finish, Piece, Solid};

/// Which file to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFile {
    /// Binary STL in millimetres with z up, as slicers expect. It holds no colour.
    Stl,
    /// Binary glTF in metres with y up, one named mesh a part, with its colour and finish.
    Glb,
}

impl ModelFile {
    pub fn extension(self) -> &'static str {
        match self {
            ModelFile::Stl => "stl",
            ModelFile::Glb => "glb",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "stl" => Some(ModelFile::Stl),
            "glb" => Some(ModelFile::Glb),
            _ => None,
        }
    }
}

pub(crate) fn write(solid: &Solid, kind: ModelFile) -> Vec<u8> {
    match kind {
        ModelFile::Stl => stl(solid),
        ModelFile::Glb => glb(solid),
    }
}

/// Millimetres in one of the model's units. An unknown word is read as millimetres.
fn millimetres(units: &str) -> f32 {
    match units.trim().to_ascii_lowercase().as_str() {
        "cm" => 10.0,
        "m" => 1000.0,
        "in" | "inch" | "inches" => 25.4,
        "ft" | "feet" => 304.8,
        _ => 1.0,
    }
}

/// A corner as the exact bits of its numbers, so that two which are the same compare as one.
type Corner = [u32; 3];

/// The triangles with no gaps a printer's software would trip on. A face with holes is drawn in
/// strips, which leaves corners part way along a neighbour's side: corners a hair apart are made
/// one, and a side that another corner lies on is split there.
fn closed(shell: &[Triangle]) -> Vec<Triangle> {
    let mut tris = welded(shell);
    let key = |p: Vec3| -> Corner { p.map(|v| (v + 0.0).to_bits()) };
    let mut sides: HashMap<(Corner, Corner), i32> = HashMap::new();
    for t in &tris {
        for i in 0..3 {
            *sides.entry((key(t[i]), key(t[(i + 1) % 3]))).or_default() += 1;
        }
    }
    // A side that was shared both ways to begin with is left alone. Every other one, whether it
    // was open or has just been made by a split, is looked at for a corner on it.
    let shared = |a: Vec3, b: Vec3| {
        let (a, b) = (key(a), key(b));
        sides
            .get(&(a, b))
            .is_some_and(|n| sides.get(&(b, a)) == Some(n))
    };
    // Only the corners of open sides can lie on one, which keeps this small.
    let mut loose: Vec<Vec3> = Vec::new();
    let mut seen = HashSet::new();
    for t in &tris {
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            if !shared(a, b) {
                loose.extend([a, b].into_iter().filter(|p| seen.insert(key(*p))));
            }
        }
    }
    if loose.is_empty() {
        return tris;
    }
    loose.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let near = reach(shell);
    let mut i = 0;
    while i < tris.len() {
        let t = tris[i];
        let found = (0..3).find_map(|side| {
            let (a, b) = (t[side], t[(side + 1) % 3]);
            if shared(a, b) {
                return None;
            }
            lying_on(a, b, &loose, near).map(|p| (side, p))
        });
        match found {
            // Each half is looked at again, for another corner further along.
            Some((side, p)) => {
                let (a, b, c) = (t[side], t[(side + 1) % 3], t[(side + 2) % 3]);
                tris[i] = [a, p, c];
                tris.push([p, b, c]);
            }
            None => i += 1,
        }
        if tris.len() > shell.len().saturating_mul(8) {
            break;
        }
    }
    tris
}

/// How close two corners are taken to be one, which grows with the size of the shell.
fn reach(shell: &[Triangle]) -> f32 {
    let far = shell
        .iter()
        .flatten()
        .flatten()
        .fold(0.0f32, |m, v| m.max(v.abs()));
    far.max(1.0) * 2e-6
}

/// Corners all but on top of each other made the same, and what that flattens dropped.
fn welded(shell: &[Triangle]) -> Vec<Triangle> {
    let near = reach(shell);
    let mut corners: Vec<(usize, usize)> = (0..shell.len())
        .flat_map(|t| (0..3).map(move |c| (t, c)))
        .collect();
    corners.sort_by(|a, b| shell[a.0][a.1][0].total_cmp(&shell[b.0][b.1][0]));
    let mut out = shell.to_vec();
    let mut kept: Vec<Vec3> = Vec::new();
    for (t, c) in corners {
        let p = shell[t][c];
        let found = kept
            .iter()
            .rev()
            .take_while(|k| p[0] - k[0] <= near)
            .find(|k| (0..3).all(|a| (p[a] - k[a]).abs() <= near));
        match found {
            Some(&k) => out[t][c] = k,
            None => kept.push(p),
        }
    }
    out.retain(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]);
    out
}

/// The corner of `loose` (sorted by x) that lies on the side from `a` to `b`, between its ends.
fn lying_on(a: Vec3, b: Vec3, loose: &[Vec3], near: f32) -> Option<Vec3> {
    let along = [0, 1, 2].map(|i| b[i] - a[i]);
    let long = dot(along, along);
    let (low, high) = (a[0].min(b[0]) - near, a[0].max(b[0]) + near);
    let from = loose.partition_point(|p| p[0] < low);
    loose[from..]
        .iter()
        .take_while(|p| p[0] <= high)
        .copied()
        .find(|&p| {
            if p == a || p == b {
                return false;
            }
            let to = [0, 1, 2].map(|i| p[i] - a[i]);
            let part = dot(to, along) / long;
            let off = [0, 1, 2].map(|i| to[i] - along[i] * part);
            part > 0.0 && part < 1.0 && dot(off, off) <= near * near * 4.0
        })
}

/// The piece's triangles, all facing out: a shell whose volume comes out negative is inside out.
fn outward(piece: &Piece) -> Vec<Triangle> {
    let Some(&[from, ..]) = piece.triangles.first() else {
        return Vec::new();
    };
    // Measured from a corner of the piece, so that a part far from the middle keeps its digits.
    let volume: f64 = piece
        .triangles
        .iter()
        .map(|t| {
            let t = t.map(|p| [0, 1, 2].map(|a| p[a] - from[a]));
            f64::from(dot(t[0], across(&t)))
        })
        .sum();
    let mut out = closed(&piece.triangles);
    if volume < 0.0 {
        out.iter_mut().for_each(|t| t.swap(1, 2));
    }
    out
}

fn stl(solid: &Solid) -> Vec<u8> {
    let scale = millimetres(&solid.units);
    let triangles: Vec<Triangle> = solid
        .pieces
        .iter()
        .flat_map(outward)
        // y up becomes z up by turning about x, which keeps every face looking out.
        .map(|t| t.map(|p| [p[0] * scale, -p[2] * scale, p[1] * scale]))
        .collect();
    let mut out = Vec::with_capacity(84 + triangles.len() * 50);
    let mut header = [0u8; 80];
    // A binary file must not begin with the word "solid", which marks the text form.
    header[..10].copy_from_slice(b"HQ canvas ");
    out.extend_from_slice(&header);
    out.extend_from_slice(&(triangles.len() as u32).to_le_bytes());
    for t in &triangles {
        for v in std::iter::once(normalise(across(t))).chain(*t) {
            v.iter()
                .for_each(|n| out.extend_from_slice(&n.to_le_bytes()));
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out
}

/// One channel of a hex colour in the linear light glTF wants.
fn linear(v: u8) -> f32 {
    let v = f32::from(v) / 255.0;
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn material(piece: &Piece) -> Value {
    let (metallic, roughness) = match piece.finish {
        Finish::Matte => (0.0, 0.85),
        Finish::Gloss => (0.0, 0.25),
        Finish::Metal => (1.0, 0.35),
    };
    let c = piece.color;
    json!({ "pbrMetallicRoughness": {
        "baseColorFactor": [linear(c.r), linear(c.g), linear(c.b), 1.0],
        "metallicFactor": metallic,
        "roughnessFactor": roughness,
    } })
}

fn glb(solid: &Solid) -> Vec<u8> {
    let metres = millimetres(&solid.units) / 1000.0;
    let mut bin: Vec<u8> = Vec::new();
    let (mut views, mut accessors) = (Vec::new(), Vec::new());
    let (mut meshes, mut nodes, mut materials) = (Vec::new(), Vec::new(), Vec::<Value>::new());
    for piece in &solid.pieces {
        let triangles = outward(piece);
        if triangles.is_empty() {
            continue;
        }
        // The same smooth edges the drawn pictures have, worked out on the faces as written out.
        let normals = super::corner_normals(&triangles);
        let positions: Vec<Vec3> = triangles
            .iter()
            .flatten()
            .map(|p| p.map(|v| v * metres))
            .collect();
        let normals: Vec<Vec3> = normals.into_iter().flatten().collect();
        let mut attribute = |values: &[Vec3], bounded: bool| {
            let (offset, index) = (bin.len(), accessors.len());
            values
                .iter()
                .flatten()
                .for_each(|n| bin.extend_from_slice(&n.to_le_bytes()));
            views.push(json!({
                "buffer": 0, "byteOffset": offset, "byteLength": bin.len() - offset, "target": 34962
            }));
            let mut accessor = json!({
                "bufferView": views.len() - 1, "componentType": 5126,
                "count": values.len(), "type": "VEC3"
            });
            if bounded {
                let fold = |from: f32, pick: fn(f32, f32) -> f32| {
                    values
                        .iter()
                        .fold([from; 3], |m, v| [0, 1, 2].map(|a| pick(m[a], v[a])))
                };
                accessor["min"] = json!(fold(f32::MAX, f32::min));
                accessor["max"] = json!(fold(f32::MIN, f32::max));
            }
            accessors.push(accessor);
            index
        };
        let position = attribute(&positions, true);
        let normal = attribute(&normals, false);
        let look = material(piece);
        let look = materials
            .iter()
            .position(|m| *m == look)
            .unwrap_or_else(|| {
                materials.push(look);
                materials.len() - 1
            });
        meshes.push(json!({ "primitives": [{
            "attributes": { "POSITION": position, "NORMAL": normal }, "material": look
        }] }));
        nodes.push(json!({ "mesh": meshes.len() - 1, "name": piece.id }));
    }
    let root = nodes.len();
    nodes.push(json!({ "name": solid.name, "children": (0..root).collect::<Vec<_>>() }));
    let document = json!({
        "asset": { "version": "2.0", "generator": "HQ canvas" },
        "scene": 0,
        "scenes": [{ "nodes": [root] }],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{ "byteLength": bin.len() }],
    });
    // Each chunk ends on a multiple of four: text with spaces, bytes with zeros.
    let mut text = document.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    bin.resize(bin.len().next_multiple_of(4), 0);
    let total = 12 + 8 + text.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    let word = |v: u32, out: &mut Vec<u8>| out.extend_from_slice(&v.to_le_bytes());
    word(0x4654_6c67, &mut out);
    word(2, &mut out);
    word(total as u32, &mut out);
    word(text.len() as u32, &mut out);
    word(0x4e4f_534a, &mut out);
    out.extend_from_slice(&text);
    word(bin.len() as u32, &mut out);
    word(0x004e_4942, &mut out);
    out.extend_from_slice(&bin);
    out
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
