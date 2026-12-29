use std::collections::HashMap;

use super::*;
use crate::parse;
use crate::solid::build;

fn solid(markup: &str) -> Solid {
    let canvas = parse(markup).unwrap();
    build(&canvas.root.children[0]).unwrap()
}

/// Every shape, turned, mirrored and ringed, with holes and a notch.
const ALL: &str = r##"<model name="All &quot;shapes&quot;" units="cm">
  <part id="box" w="60" h="10" d="40" color="#a06b3b">
    <part id="round" w="10" h="10" d="10" round="2" side="top" align="left" finish="gloss"/>
    <part id="cyl" shape="cylinder" dia="8" h="12" round="1" side="top" align="right" finish="metal"/>
    <part id="cone" shape="cone" dia="8" h="10" side="front"/>
    <part id="tube" shape="tube" dia="10" h="12" wall="2" side="back"/>
    <part id="ball" shape="sphere" dia="8" side="left" mirror="x"/>
    <part id="ring" shape="torus" dia="14" tube="3" side="bottom" turn="20 0 0"/>
    <part id="cup" shape="lathe" points="0,0 4,0 9,6 8,6 3,1 0,1" side="top"/>
    <part id="wall" shape="extrude" points="0,0 30,0 30,20 15,28 0,20" d="3" holes="7,10,6 15,10,5,5 23,4,6,8" side="back" mirror="z"/>
    <part id="back" shape="extrude" points="0,0 0,10 10,10 10,0" d="2" side="top" align="back"/>
    <part id="shelf" w="50" h="3" d="20" holes="-10,0,5 10,0,6,6" side="bottom"/>
    <part id="rod" shape="pipe" points="0,0 0,10 8,10" dia="2" side="right" ring="3"/>
  </part>
</model>"##;

fn triangles(stl: &[u8]) -> Vec<([f32; 3], Triangle)> {
    let count = u32::from_le_bytes(stl[80..84].try_into().unwrap()) as usize;
    assert_eq!(stl.len(), 84 + count * 50);
    let number = |at: usize| f32::from_le_bytes(stl[at..at + 4].try_into().unwrap());
    let vector = |at: usize| [number(at), number(at + 4), number(at + 8)];
    (0..count)
        .map(|i| {
            let at = 84 + i * 50;
            let t = [vector(at + 12), vector(at + 24), vector(at + 36)];
            (vector(at), t)
        })
        .collect()
}

#[test]
fn stl_is_in_millimetres_with_z_up_and_stands_on_the_floor() {
    let model = solid(r#"<model units="cm"><part w="3" h="5" d="7"/></model>"#);
    let out = triangles(&write(&model, ModelFile::Stl));
    assert_eq!(out.len(), 12);
    let all: Vec<Triangle> = out.iter().map(|(_, t)| *t).collect();
    let bounds = crate::solid::Bounds::of(&all);
    assert_eq!(bounds.size().map(f32::round), [30.0, 70.0, 50.0]);
    assert!(bounds.min[2].abs() < 1e-4, "{bounds:?}");
    // Each written normal looks away from the middle of the box.
    for (normal, t) in out {
        let off = [0, 1, 2].map(|a| (t[0][a] + t[1][a] + t[2][a]) / 3.0 - bounds.centre()[a]);
        assert!(dot(normal, off) > 0.0, "{normal:?} {t:?}");
    }
}

#[test]
fn every_shell_faces_out_and_has_no_holes_in_it() {
    let model = solid(ALL);
    for piece in &model.pieces {
        let shell = outward(piece);
        let volume: f64 = shell
            .iter()
            .map(|t| f64::from(dot(t[0], across(t))))
            .sum::<f64>();
        assert!(volume > 0.0, "{} is inside out", piece.id);
        // Closed: the area vectors of a shell with no gaps add up to nothing.
        let sum = shell
            .iter()
            .map(across)
            .fold([0.0; 3], |s, n| [0, 1, 2].map(|a| s[a] + f64::from(n[a])));
        let area: f64 = shell
            .iter()
            .map(|t| f64::from(dot(across(t), across(t)).sqrt()))
            .sum();
        assert!(
            sum.iter().all(|v| v.abs() < area * 1e-4),
            "{} is open: {sum:?}",
            piece.id
        );
        // Every side of a triangle is shared with a neighbour that runs it the other way.
        let key = |p: Vec3| p.map(|v| (v * 1000.0).round() as i64);
        let mut sides: HashMap<([i64; 3], [i64; 3]), i32> = HashMap::new();
        for t in &shell {
            for i in 0..3 {
                let (a, b) = (key(t[i]), key(t[(i + 1) % 3]));
                if a != b {
                    *sides.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
                }
            }
        }
        let open = sides.values().filter(|&&n| n != 0).count();
        assert_eq!(open, 0, "{} has {open} unmatched sides", piece.id);
    }
}

#[test]
fn glb_holds_named_parts_with_their_colours_in_metres() {
    let out = write(&solid(ALL), ModelFile::Glb);
    let number = |at: usize| u32::from_le_bytes(out[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(&out[..4], b"glTF");
    assert_eq!((number(4), number(8)), (2, out.len()));
    let text = number(12);
    assert_eq!(&out[16..20], b"JSON");
    let document: Value = serde_json::from_slice(&out[20..20 + text]).unwrap();
    let bin = number(20 + text);
    assert_eq!(&out[24 + text..28 + text], b"BIN\0");
    assert_eq!(28 + text + bin, out.len());
    assert_eq!(document["buffers"][0]["byteLength"], bin);

    let nodes = document["nodes"].as_array().unwrap();
    assert_eq!(nodes.last().unwrap()["name"], "All \"shapes\"");
    assert!(nodes.iter().any(|n| n["name"] == "cup"));
    // Shared looks are one material.
    assert!(
        document["materials"].as_array().unwrap().len()
            < document["meshes"].as_array().unwrap().len()
    );
    // The box is 60 cm wide.
    let max = document["accessors"][0]["max"][0].as_f64().unwrap();
    assert!((max - 0.30).abs() < 1e-4, "{max}");
    for view in document["bufferViews"].as_array().unwrap() {
        let end = view["byteOffset"].as_u64().unwrap() + view["byteLength"].as_u64().unwrap();
        assert!(end as usize <= bin);
    }
}
