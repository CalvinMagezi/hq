use super::*;
use crate::{NoAssets, RenderOptions, layout, outline, parse, render};

fn solid(markup: &str) -> Solid {
    let canvas = parse(markup).unwrap();
    build(&canvas.root.children[0]).unwrap()
}

fn bounds_of(solid: &Solid, id: &str) -> Vec<Bounds> {
    solid
        .pieces
        .iter()
        .filter(|p| p.id == id)
        .map(|p| Bounds::of(&p.triangles))
        .collect()
}

const TABLE: &str = r#"<model name="Table">
  <part id="top" w="800" h="30" d="500">
    <part id="leg" w="40" h="700" d="40" side="bottom" align="left front" inset="20" mirror="xz"/>
  </part>
</model>"#;

#[test]
fn a_table_gets_four_legs_under_its_corners() {
    let table = solid(TABLE);
    let legs = bounds_of(&table, "leg");
    assert_eq!(legs.len(), 4);
    let top = bounds_of(&table, "top")[0];
    for leg in &legs {
        assert!(
            (leg.max[1] - top.min[1]).abs() < 0.01,
            "{leg:?} under {top:?}"
        );
        assert!((leg.centre()[0].abs() - 360.0).abs() < 0.01, "{leg:?}");
        assert!((leg.centre()[2].abs() - 210.0).abs() < 0.01, "{leg:?}");
    }
    assert!(floating(&table).is_empty());
    assert_eq!(table.bounds.size().map(f32::round), [800.0, 730.0, 500.0]);
}

#[test]
fn repeat_spaces_evenly_and_ring_goes_round() {
    let shelves = solid(
        r#"<model><part w="10" h="100" d="10">
             <part id="s" w="50" h="10" d="10" side="center" repeat="3" axis="y"/>
           </part></model>"#,
    );
    let mut heights: Vec<f32> = bounds_of(&shelves, "s").iter().map(|b| b.min[1]).collect();
    heights.sort_by(f32::total_cmp);
    // 70 of space in four equal gaps.
    assert_eq!(heights, [17.5, 45.0, 72.5]);

    let wheel = solid(
        r#"<model><part shape="cylinder" dia="200" h="20">
             <part id="p" w="20" h="50" d="20" align="right" inset="10" ring="4"/>
           </part></model>"#,
    );
    let pegs: Vec<[f32; 3]> = bounds_of(&wheel, "p")
        .iter()
        .map(|b| b.centre().map(f32::round))
        .collect();
    assert_eq!(pegs.len(), 4);
    assert!(pegs.contains(&[80.0, 45.0, 0.0]) && pegs.contains(&[-80.0, 45.0, 0.0]));
    assert!(pegs.contains(&[0.0, 45.0, 80.0]) && pegs.contains(&[0.0, 45.0, -80.0]));
}

#[test]
fn every_shape_builds_with_its_real_size() {
    for (attrs, want) in [
        (r#"w="10" h="20" d="30""#, [10.0, 20.0, 30.0]),
        (r#"shape="cylinder" dia="40" h="10""#, [40.0, 10.0, 40.0]),
        (r#"shape="cone" dia="40" h="10""#, [40.0, 10.0, 40.0]),
        (
            r#"shape="tube" dia="40" h="10" wall="2""#,
            [40.0, 10.0, 40.0],
        ),
        (r#"shape="sphere" dia="40""#, [40.0, 40.0, 40.0]),
        (r#"shape="torus" dia="40" tube="10""#, [40.0, 10.0, 40.0]),
        (
            r#"shape="lathe" points="0,0 20,0 20,10""#,
            [40.0, 10.0, 40.0],
        ),
        (
            r#"shape="extrude" points="0,0 30,0 30,10 10,10 10,40 0,40" d="5""#,
            [30.0, 40.0, 5.0],
        ),
        (
            r#"shape="extrude" points="0,0 30,0 30,10 0,10 0,0" d="5""#,
            [30.0, 10.0, 5.0],
        ),
        (r#"w="10" h="20" d="30" turn="0 0 90""#, [20.0, 10.0, 30.0]),
    ] {
        let s = solid(&format!("<model><part {attrs}/></model>"));
        assert_eq!(s.bounds.size().map(f32::round), want, "{attrs}");
        assert!(s.bounds.min[1].abs() < 0.01, "{attrs} stands on the floor");
    }
}

#[test]
fn mistakes_name_the_line_and_the_fix() {
    for (markup, says) in [
        (r#"<model><part w="1" h="1"/></model>"#, "needs `d`"),
        (r#"<model><part shape="egg"/></model>"#, "no shape `egg`"),
        (r#"<model/>"#, "no <part>"),
        (
            r#"<model><part w="1" h="1" d="1" mirror="x"/></model>"#,
            "takes no `mirror`",
        ),
        (
            r#"<model><part shape="lathe" points="0,0 0,10"/></model>"#,
            "encloses nothing",
        ),
        (
            r#"<model><part w="1" h="1" d="1"><part w="1" h="1" d="1" side="up"/></part></model>"#,
            "`side` is",
        ),
        (
            r#"<board><part w="1" h="1" d="1"/></board>"#,
            "inside <model>",
        ),
        (
            r#"<model><part w="1" h="1" d="1" pad="4"/></model>"#,
            "no `pad`",
        ),
        (
            r#"<model><part shape="extrude" points="0,0 10,10 10,0 0,10" d="1"/></model>"#,
            "without crossing",
        ),
        (
            r#"<model><part w="1" h="1" d="1"><part shape="sphere" dia="1" repeat="64" ring="64"/></part></model>"#,
            "too detailed",
        ),
    ] {
        let e = parse(markup).unwrap_err().to_string();
        assert!(e.contains(says), "{markup}: {e}");
    }
}

#[test]
fn a_model_board_draws_four_views_and_lists_its_parts() {
    let laid = layout(&parse(TABLE).unwrap(), &NoAssets).unwrap();
    assert!(laid.findings.is_empty(), "{:?}", laid.findings);
    let listed = outline(&laid);
    assert!(
        listed.contains("part leg") && listed.contains("part top"),
        "{listed}"
    );
    let picture = render(&laid, None, &RenderOptions::default()).unwrap();
    assert!(
        picture.width >= 1400 && picture.height >= 1200,
        "{}x{}",
        picture.width,
        picture.height
    );
    let pixels = image::load_from_memory(&picture.bytes).unwrap().to_rgba8();
    // The part colour, lit, shows up: the model was really drawn.
    let tinted = pixels
        .pixels()
        .filter(|p| p[2] > p[0].saturating_add(20) && p[2] < 200)
        .count();
    assert!(tinted > 10_000, "{tinted}");
}

#[test]
fn the_mesh_for_the_apps_fits_a_unit_ball() {
    let laid = layout(&parse(TABLE).unwrap(), &NoAssets).unwrap();
    let mesh = laid.boards[0].mesh().unwrap();
    assert!(laid.boards[0].has_model());
    // Five boxes of twelve triangles.
    assert_eq!(mesh.len(), 5 * 12 * 3 * 28);
    let longest = mesh
        .as_chunks::<28>()
        .0
        .iter()
        .map(|c| {
            let at = |i: usize| f32::from_le_bytes(c[i * 4..i * 4 + 4].try_into().unwrap());
            (at(0).powi(2) + at(1).powi(2) + at(2).powi(2)).sqrt()
        })
        .fold(0.0, f32::max);
    assert!((longest - 1.0).abs() < 1e-4, "{longest}");
}

#[test]
fn a_part_left_in_the_air_is_reported() {
    let laid = layout(
        &parse(r#"<model><part id="a" w="10" h="10" d="10"><part id="b" w="10" h="10" d="10" gap="5"/></part></model>"#).unwrap(),
        &NoAssets,
    )
    .unwrap();
    let said: Vec<String> = laid.findings.iter().map(ToString::to_string).collect();
    assert!(
        said.iter()
            .any(|f| f.starts_with("#b:") && f.contains("fall off")),
        "{said:?}"
    );
}

#[test]
fn a_wrong_attribute_is_never_offered_back_as_the_fix() {
    let message = |markup| parse(markup).unwrap_err().to_string();
    let near = message(r#"<model name="M"><part size="1"/></model>"#);
    assert!(!near.contains("Did you mean `size`"), "{near}");
    let far = message(r#"<model name="M"><part zzzzzzzz="1"/></model>"#);
    assert!(far.contains("and id."), "{far}");
}

#[test]
fn a_curve_is_lit_round_with_no_seam() {
    let can = solid(r#"<model><part shape="cylinder" dia="40" h="10"/></model>"#);
    let piece = &can.pieces[0];
    let mut sides = 0;
    for (triangle, normals) in piece.triangles.iter().zip(piece.normals()) {
        for (p, n) in triangle.iter().zip(normals) {
            // The wall's corners look straight out from the axis; the lids' look up or down.
            if n[1].abs() < 0.5 {
                let out = [p[0] / 20.0, p[2] / 20.0];
                let way = (n[0] * out[0] + n[2] * out[1]).abs();
                assert!(way > 0.9999, "{p:?} looks {n:?}");
                sides += 1;
            }
        }
    }
    assert_eq!(sides, 40 * 6);
}

#[test]
fn a_box_keeps_hard_edges_also_when_mirrored() {
    let pair = solid(
        r#"<model><part w="10" h="10" d="10">
             <part id="p" w="4" h="4" d="4" side="right" mirror="x"/>
           </part></model>"#,
    );
    assert_eq!(pair.pieces.len(), 3);
    for piece in &pair.pieces {
        let centre = Bounds::of(&piece.triangles).centre();
        for (triangle, normals) in piece.triangles.iter().zip(piece.normals()) {
            let face = shapes::normalise(shapes::across(triangle));
            let outward = [0, 1, 2].map(|a| triangle[0][a] - centre[a]);
            assert!(
                shapes::dot(face, outward) > 0.0,
                "{}: {triangle:?}",
                piece.id
            );
            for n in normals {
                assert!(shapes::dot(*n, face) > 0.9999, "{n:?} on {face:?}");
            }
        }
    }
}

#[test]
fn rounding_keeps_the_size_and_never_exceeds_half_of_it() {
    for (attrs, want) in [
        (r#"w="40" h="20" d="30" round="4""#, [40.0, 20.0, 30.0]),
        (r#"w="40" h="20" d="30" round="500""#, [40.0, 20.0, 30.0]),
        (
            r#"shape="cylinder" dia="40" h="10" round="3""#,
            [40.0, 10.0, 40.0],
        ),
        (
            r#"shape="cylinder" dia="40" h="10" round="500""#,
            [40.0, 10.0, 40.0],
        ),
    ] {
        let s = solid(&format!("<model><part {attrs}/></model>"));
        assert_eq!(s.bounds.size().map(f32::round), want, "{attrs}");
        assert!(s.pieces[0].triangles.len() > 12, "{attrs}");
    }
    // A shape that cannot be rounded is drawn as it is, its taper included.
    let taper = solid(r#"<model><part shape="cylinder" dia="4" top="2" h="4" round="1"/></model>"#);
    assert_eq!(taper.pieces[0].triangles.len(), 160);
}

#[test]
fn every_face_of_a_rounded_box_looks_outward() {
    let soap = solid(r#"<model><part w="40" h="20" d="30" round="6"/></model>"#);
    let centre = soap.bounds.centre();
    for t in &soap.pieces[0].triangles {
        let out = [0, 1, 2].map(|a| t.iter().map(|p| p[a]).sum::<f32>() / 3.0 - centre[a]);
        assert!(shapes::dot(shapes::across(t), out) > 0.0, "{t:?}");
    }
}

#[test]
fn a_rounded_part_is_closed_up_to_full_rounding() {
    for attrs in [
        r#"w="40" h="20" d="30" round="6""#,
        r#"w="40" h="20" d="30" round="9.999999""#,
        r#"w="40" h="20" d="30" round="10""#,
        r#"shape="cylinder" dia="40" h="10" round="5""#,
        r#"shape="cylinder" dia="10" h="40" round="5""#,
    ] {
        let s = solid(&format!("<model><part {attrs}/></model>"));
        let key = |p: [f32; 3]| p.map(|v| (v + 0.0).to_bits());
        // Each edge is walked once each way when nothing is missing.
        let mut edges = std::collections::HashMap::new();
        for t in &s.pieces[0].triangles {
            for i in 0..3 {
                let (a, b) = (key(t[i]), key(t[(i + 1) % 3]));
                assert_ne!(a, b, "{attrs}: {t:?} is empty");
                *edges.entry((a.min(b), a.max(b))).or_insert(0i32) += if a < b { 1 } else { -1 };
            }
        }
        assert!(edges.values().all(|walked| *walked == 0), "{attrs}");
    }
}

/// Every edge is walked once each way when a surface has no gap.
fn closed(triangles: &[[[f32; 3]; 3]]) -> bool {
    let key = |p: [f32; 3]| p.map(|v| (v + 0.0).to_bits());
    let mut edges = std::collections::HashMap::new();
    for t in triangles {
        for i in 0..3 {
            let (a, b) = (key(t[i]), key(t[(i + 1) % 3]));
            *edges.entry((a.min(b), a.max(b))).or_insert(0i32) += if a < b { 1 } else { -1 };
        }
    }
    edges.values().all(|walked| *walked == 0)
}

#[test]
fn a_pipe_follows_its_points_round_the_bends() {
    let handle = solid(
        r#"<model><part shape="pipe" dia="10" bend="15" points="0,60 40,60 40,0 0,0"/></model>"#,
    );
    let size = handle.bounds.size();
    assert!(
        (size[0] - 45.0).abs() < 0.5 && (size[1] - 70.0).abs() < 0.5,
        "{size:?}"
    );
    assert!((size[2] - 10.0).abs() < 0.01, "{size:?}");
    assert!(closed(&handle.pieces[0].triangles));
    // The corner is bent, not mitred: nothing reaches where the two outer sides would meet.
    let corner = |p: &[f32; 3]| (p[0] - 22.5).hypot(p[1] - 70.0);
    let near = handle.pieces[0].triangles.iter().flatten().map(corner);
    assert!(near.fold(f32::MAX, f32::min) > 5.0);

    for loop_or_line in [
        "0,0 50,0 50,50 0,50 0,0",
        "0,0,0 0,80,0 30,80,40",
        "0,0 0,50 8,50 8,0",
    ] {
        let s = solid(&format!(
            r#"<model><part shape="pipe" dia="4" points="{loop_or_line}"/></model>"#
        ));
        let finite = s.pieces[0]
            .triangles
            .iter()
            .flatten()
            .flatten()
            .all(|v| v.is_finite());
        assert!(
            finite && !s.pieces[0].triangles.is_empty(),
            "{loop_or_line}"
        );
    }
    for bad in ["0,0", "0,0 0,0", "0,0 10,0 0,0"] {
        let markup = format!(r#"<model><part shape="pipe" dia="4" points="{bad}"/></model>"#);
        assert!(parse(&markup).is_err(), "{bad}");
    }
}

#[test]
fn holes_go_right_through() {
    let plate = solid(r#"<model><part w="100" h="60" d="8" holes="-30,0,10 30,10,16"/></model>"#);
    assert_eq!(plate.bounds.size().map(f32::round), [100.0, 60.0, 8.0]);
    let front = plate.pieces[0]
        .triangles
        .iter()
        .filter(|t| t.iter().all(|p| (p[2] - 4.0).abs() < 1e-3));
    let area: f32 = front.map(|t| shapes::across(t)[2] / 2.0).sum();
    // The face less two 24-sided holes.
    let hole = |r: f32| 12.0 * r * r * (std::f32::consts::TAU / 24.0).sin();
    let want = 100.0 * 60.0 - hole(5.0) - hole(8.0);
    assert!((area - want).abs() < 1.0, "{area} {want}");
    for (holes, says) in [
        ("49,0,10", "not inside"),
        ("80,0,2", "not inside"),
        ("0,0,10 6,0,4", "runs into"),
        ("0,0", "x,y,dia"),
        ("0,0,0", "not inside"),
    ] {
        let markup = format!(r#"<model><part w="100" h="60" d="8" holes="{holes}"/></model>"#);
        let e = parse(&markup).unwrap_err().to_string();
        assert!(e.contains(says), "{holes}: {e}");
    }
    let e = parse(r#"<model><part shape="sphere" dia="4" holes="0,0,1"/></model>"#).unwrap_err();
    assert!(e.to_string().contains("`holes` go through"), "{e}");
    // A rounded box with holes is holed, with square edges.
    solid(r#"<model><part w="40" h="40" d="4" round="1" holes="0,0,10"/></model>"#);
}

#[test]
fn each_finish_reaches_the_apps() {
    let three = solid(
        r#"<model><part w="4" h="4" d="4"><part w="1" h="1" d="1" finish="gloss"/>
             <part w="1" h="1" d="1" side="right" finish="metal"/></part></model>"#,
    );
    let mesh = mesh_bytes(&three);
    let last = |i: usize| mesh[i * 36 * 28 + 27];
    assert_eq!([last(0), last(1), last(2)], [255, 170, 85]);
    assert!(parse(r#"<model><part w="1" h="1" d="1" finish="wood"/></model>"#).is_err());
}

#[test]
fn a_face_seen_almost_edge_on_is_not_painted_as_a_line() {
    let taper = solid(
        r##"<model><part shape="cylinder" dia="100" top="90" h="100" color="#d9d9de"/></model>"##,
    );
    let drawn = raster::png(&taper, raster::View::TOP, 440, 440, 4.0).unwrap();
    let drawn = image::load_from_memory(&drawn).unwrap().to_rgba8();
    // Half way across the slanted ring, on its right.
    let ring = drawn.get_pixel(220 + 190, 220).0;
    assert!(ring[0] > 90 && ring[3] == 255, "{ring:?}");
}

#[test]
fn a_pipe_that_cannot_be_made_says_so() {
    for (markup, says) in [
        (
            r#"<part shape="pipe" dia="4" points="0,0 0.001,0"/>"#,
            "go somewhere",
        ),
        (
            r#"<part shape="pipe" dia="4" points="0,0 1,0 1,1"/>"#,
            "more tightly",
        ),
    ] {
        let e = parse(&format!("<model>{markup}</model>")).unwrap_err();
        assert!(e.to_string().contains(says), "{e}");
    }
    // A short end leg has its whole length to bend in, and no bend still does not fold.
    solid(r#"<model><part shape="pipe" dia="10" bend="0" points="0,0 0,60 8,60"/></model>"#);
}

#[test]
fn a_loop_out_of_one_plane_is_welded() {
    let loop_ = solid(
        r#"<model><part shape="pipe" dia="4"
             points="0,0,0 50,0,0 50,50,0 0,50,50 0,0,0"/></model>"#,
    );
    assert!(closed(&loop_.pieces[0].triangles));
}

#[test]
fn a_hole_is_cut_however_large_the_board() {
    for hole in ["0,0,1", "0,49999.6,0.6"] {
        let plate = solid(&format!(
            r#"<model><part w="100000" h="100000" d="10" holes="{hole}"/></model>"#
        ));
        let size = plate.bounds.size();
        let front = plate.pieces[0].triangles.iter();
        let front = front.filter(|t| t.iter().all(|p| (p[2] - 5.0).abs() < 1e-3));
        // A point inside the hole is covered by no face. The board stands on the floor.
        let y: f32 = hole.split(',').nth(1).unwrap().parse::<f32>().unwrap() + 50_000.0;
        // Wide thin triangles need more exact sums than the model's own numbers allow.
        let holds = |t: &[[f32; 3]; 3]| {
            let side = |i: usize| {
                let (a, b) = (t[i].map(f64::from), t[(i + 1) % 3].map(f64::from));
                (b[0] - a[0]) * (f64::from(y) - a[1]) - (b[1] - a[1]) * (0.0 - a[0])
            };
            (0..3).all(|i| side(i) > 0.0)
        };
        let over: Vec<_> = front.filter(|t| holds(t)).collect();
        assert!(over.is_empty(), "{hole} {size:?} {over:?}");
    }
}

#[test]
fn a_speck_of_a_model_still_draws() {
    let speck = solid(r##"<model><part shape="sphere" dia="1e-24" color="#101010"/></model>"##);
    assert!(raster::png(&speck, raster::View::ANGLED, 40, 40, 2e25).is_some());
}

#[test]
fn a_step_beside_a_steep_face_keeps_its_line() {
    let ledge = solid(
        r##"<model><part shape="extrude" d="604.8" turn="0 90" color="#dddddd"
             points="-70,20 -30,0 -20,0 780,-20 800,-20 800,20"/></model>"##,
    );
    let drawn = raster::png(&ledge, raster::View::FRONT, 700, 100, 1.0).unwrap();
    let drawn = image::load_from_memory(&drawn).unwrap().to_rgba8();
    let darkest = (47..54).map(|y| drawn.get_pixel(350, y).0[0]).min();
    assert!(darkest < Some(130), "{darkest:?}");
}

#[test]
fn a_pipe_takes_straight_runs_gentle_turns_and_ends_that_nearly_meet() {
    // A point on a straight run does not take room from the bend beside it.
    solid(r#"<model><part shape="pipe" dia="2" points="0,0 2,0 4,0 4,4"/></model>"#);
    // A turn of a degree or two still folds a very thick pipe.
    let e = parse(r#"<model><part shape="pipe" dia="200" points="0,0 1,0 2,0.03"/></model>"#);
    assert!(e.unwrap_err().to_string().contains("more tightly"));
    // Ends that only nearly meet stay two ends.
    let open = solid(
        r#"<model><part shape="pipe" dia="2"
             points="0,0 20,0 20,20 -20,20 -20,0 -0.0005,0"/></model>"#,
    );
    let at_the_gap = open.pieces[0].triangles.iter().filter(|t| {
        t.iter()
            .all(|p| (p[0] - t[0][0]).abs() < 1e-6 && p[0].abs() < 0.01)
    });
    assert_eq!(at_the_gap.count(), 40);
}

#[test]
fn a_hair_wide_notch_is_not_filled_twice() {
    let notched = [
        (39999.0, -2.0),
        (40001.0, -2.0),
        (40001.0, 1.0),
        (40000.004, 1.0),
        (40000.0, 0.0),
        (40000.0, 1.0),
        (39999.0, 1.0),
    ];
    let hole = vec![(39999.4, -1.0), (39999.6, -1.0), (39999.5, -0.8)];
    let faces = shapes::extrude(&notched, &[hole], 1.0).unwrap();
    let beside = faces
        .iter()
        .filter(|t| t.iter().all(|p| p[2] > 0.0 && p[1] >= 0.0));
    let area: f64 = beside
        .map(|t| {
            let [a, b, c] = t.map(|p| p.map(f64::from));
            ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.0
        })
        .sum();
    let notch = f64::from(40000.004_f32 - 40000.0) / 2.0;
    assert!((area - (2.0 - notch)).abs() < 1e-6, "{area}");
}

fn low(s: &Solid, id: &str) -> f32 {
    let these = s.pieces.iter().filter(|p| p.id == id);
    let points = these.flat_map(|p| p.triangles.iter().flatten());
    points.fold(f32::MAX, |low, p| low.min(p[1]))
}

#[test]
fn a_part_stands_on_the_floor_with_what_is_on_it() {
    let table = r#"<model><part id="top" w="800" h="30" d="600">
        <part id="leg" w="40" h="700" d="40" side="bottom" align="left front" mirror="xz"/>
        <part id="seat" w="300" h="40" d="300" side="left" gap="100" align="STAND">
          <part id="stem" w="40" h="410" d="40" side="bottom"/>
        </part>
      </part></model>"#;
    let stood = solid(&table.replace("STAND", "floor"));
    assert!((low(&stood, "stem") - low(&stood, "leg")).abs() < 0.01);
    assert!((low(&stood, "seat") - low(&stood, "stem") - 410.0).abs() < 0.01);
    assert!(floating(&stood).is_empty());
    // Left in the air, the whole stool is pointed out once.
    let hung = solid(&table.replace("STAND", "center"));
    assert_eq!(floating(&hung), [("seat", 1)]);
}

#[test]
fn a_ring_turns_about_any_axis() {
    let wheel = solid(
        r#"<model><part id="hub" shape="sphere" dia="40">
             <part id="spoke" w="4" h="100" d="4" side="top" ring="4" axis="z"/>
           </part></model>"#,
    );
    let size = wheel.bounds.size();
    assert!(
        (size[0] - 240.0).abs() < 0.1 && (size[1] - 240.0).abs() < 0.1,
        "{size:?}"
    );
    assert!((size[2] - 40.0).abs() < 0.1, "{size:?}");
}

#[test]
fn square_holes_make_windows_and_a_flat_board_is_holed_from_above() {
    let wall =
        solid(r#"<model><part w="400" h="300" d="20" holes="-100,0,80,120 100,0,60"/></model>"#);
    assert_eq!(wall.bounds.size().map(f32::round), [400.0, 300.0, 20.0]);
    // Which of the faces looking along `axis` have their middle within the hole.
    let across = |s: &Solid, axis: usize, at: [f32; 3]| {
        s.pieces[0]
            .triangles
            .iter()
            .filter(|t| {
                let n = shapes::across(t);
                n[axis].abs() > 0.0 && {
                    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                    let side = |i: usize| {
                        let (a, b) = (t[i], t[(i + 1) % 3]);
                        (b[u] - a[u]) * (at[v] - a[v]) - (b[v] - a[v]) * (at[u] - a[u])
                    };
                    (0..3).all(|i| side(i) > 0.0) || (0..3).all(|i| side(i) < 0.0)
                }
            })
            .count()
    };
    assert_eq!(across(&wall, 2, [-101.0, 151.0, 0.0]), 0);
    assert!(across(&wall, 2, [1.0, 151.0, 0.0]) > 0);

    let shelf = solid(r#"<model><part w="400" h="10" d="300" holes="100,80,40,40"/></model>"#);
    assert_eq!(shelf.bounds.size().map(f32::round), [400.0, 10.0, 300.0]);
    // The second number is towards the front.
    assert_eq!(across(&shelf, 1, [101.0, 0.0, 81.0]), 0);
    assert!(across(&shelf, 1, [101.0, 0.0, -79.0]) > 0);

    let post = solid(r#"<model><part w="10" h="200" d="100" holes="20,50,20"/></model>"#);
    assert_eq!(post.bounds.size().map(f32::round), [10.0, 200.0, 100.0]);
    assert_eq!(across(&post, 0, [0.0, 151.0, 20.0]), 0);
}

#[test]
fn legs_written_to_the_floor_stay_under_the_top() {
    let s = solid(
        r#"<model><part id="top" w="800" h="30" d="600">
             <part id="leg" w="40" h="700" d="40" side="bottom" align="floor left front"/>
           </part></model>"#,
    );
    assert!((s.bounds.size()[1] - 730.0).abs() < 0.01);
}

#[test]
fn a_part_of_a_model_is_changed_by_id() {
    let written = r#"<model><part id="top" w="80" h="4" d="60"><part id="leg" w="4" h="40" d="4" side="bottom"/></part></model>"#;
    let changed = crate::edit::apply(
        written,
        &[
            crate::edit::Edit::Set {
                id: "leg".into(),
                attrs: vec![("h".into(), Some("70".into()))],
            },
            crate::edit::Edit::Copy {
                id: "leg".into(),
                place: None,
            },
            crate::edit::Edit::Set {
                id: "leg-2".into(),
                attrs: vec![("align".into(), Some("left".into()))],
            },
        ],
    )
    .unwrap();
    let s = solid(&changed);
    assert_eq!(s.pieces.len(), 3);
    assert!((s.bounds.size()[1] - 74.0).abs() < 0.01);
}

#[test]
fn what_is_stood_on_the_floor_goes_down_or_up_to_it() {
    let room = solid(
        r#"<model><part id="sofa" w="900" h="400" d="500">
             <part id="lamp" w="50" h="1500" d="50" side="left" gap="50" align="floor"/>
             <part id="stool" w="200" h="100" d="200" side="right" gap="50" align="floor"/>
           </part></model>"#,
    );
    assert!((low(&room, "lamp") - low(&room, "sofa")).abs() < 0.01);
    assert!((low(&room, "stool") - low(&room, "sofa")).abs() < 0.01);
    assert!(floating(&room).is_empty());
}

#[test]
fn a_stool_written_to_the_floor_all_over_stays_in_one() {
    let s = solid(
        r#"<model><part id="top" w="800" h="30" d="600">
             <part id="leg" w="40" h="700" d="40" side="bottom" align="left front" mirror="xz"/>
             <part id="seat" w="300" h="40" d="300" side="left" gap="100" align="floor">
               <part id="stem" w="40" h="410" d="40" side="bottom" align="floor"/>
             </part>
           </part></model>"#,
    );
    assert!((low(&s, "seat") - low(&s, "stem") - 410.0).abs() < 0.01);
    assert!((low(&s, "stem") - low(&s, "leg")).abs() < 0.01);
}

#[test]
fn a_chunky_box_is_holed_from_the_front() {
    let stove = solid(r#"<model><part w="400" h="300" d="400" holes="0,0,160,30"/></model>"#);
    let through = stove.pieces[0].triangles.iter().filter(|t| {
        t.iter()
            .all(|p| (p[0].abs() - 80.0).abs() < 0.1 && p[2].abs() > 199.0)
    });
    assert!(through.count() > 0);
}

#[test]
fn a_ring_of_a_row_stays_round_the_upright() {
    let s = solid(
        r#"<model><part w="100" h="10" d="100">
             <part w="10" h="10" d="10" side="top" repeat="3" axis="x" ring="4"/>
           </part></model>"#,
    );
    assert!(
        (s.bounds.size()[1] - 20.0).abs() < 0.01,
        "{:?}",
        s.bounds.size()
    );
}

#[test]
fn a_hole_far_outside_a_huge_outline_is_refused() {
    let written = r#"<model><part shape="extrude" points="-50000,-50000 50000,-49999 0,50000" d="10" holes="16965.501953125,16070.8388671875,1,1"/></model>"#;
    assert!(parse(written).is_err());
}

#[test]
fn a_part_goes_on_any_part_named_before_it() {
    let s = solid(
        r#"<model><part id="top" w="800" h="30" d="600">
             <part id="leg" w="40" h="700" d="40" side="bottom" align="left front" mirror="xz"/>
             <part id="seat" w="300" h="40" d="300" side="left" gap="100" align="floor">
               <part id="stem" w="40" h="400" d="40" side="bottom"/>
             </part>
           </part>
           <part id="cushion" w="280" h="50" d="280" on="seat"/></model>"#,
    );
    let high = |id: &str| low(&s, id);
    // It sits on the seat where the seat ended up, not where it was before standing on the floor.
    assert!((high("cushion") - high("seat") - 40.0).abs() < 0.01);
    assert!(floating(&s).is_empty());
}

#[test]
fn on_has_to_name_a_part_already_written() {
    for written in [
        r#"<model><part id="a" w="4" h="4" d="4"><part id="b" w="4" h="4" d="4" on="later"/><part id="later" w="4" h="4" d="4"/></part></model>"#,
        r#"<model><part id="a" w="4" h="4" d="4"><part id="b" w="4" h="4" d="4" on="b"/></part></model>"#,
        r#"<model><part id="a" w="4" h="4" d="4" on="a"/></model>"#,
    ] {
        assert!(parse(written).is_err(), "{written}");
    }
}

#[test]
fn a_copy_stays_on_the_copy_of_what_it_was_on() {
    let written = r#"<model><part id="base" w="80" h="4" d="60"><part id="post" w="4" h="40" d="4"><part id="cap" w="8" h="2" d="8" on="post"/></part></part></model>"#;
    let copied = crate::edit::apply(
        written,
        &[crate::edit::Edit::Copy {
            id: "post".into(),
            place: None,
        }],
    )
    .unwrap();
    assert!(copied.contains(r#"on="post-2""#), "{copied}");
}

#[test]
fn a_door_is_cut_out_of_the_foot_of_a_wall() {
    let wall = solid(
        r#"<model><part w="4000" h="2800" d="200" holes="-1000,-350,900,2100 800,200,900,900"/></model>"#,
    );
    let points: Vec<_> = wall.pieces[0].triangles.iter().flatten().collect();
    // Nothing is left across the doorway at floor level.
    let across = wall.pieces[0].triangles.iter().filter(|t| {
        t.iter().all(|p| p[1].abs() < 0.1)
            && t.iter().any(|p| p[0] < -1000.0)
            && t.iter().any(|p| p[0] > -1000.0)
    });
    assert_eq!(across.count(), 0);
    assert!(
        points
            .iter()
            .any(|p| (p[0] + 1450.0).abs() < 0.1 && p[1].abs() < 0.1)
    );
    assert!(
        points
            .iter()
            .any(|p| (p[0] + 550.0).abs() < 0.1 && (p[1] - 2100.0).abs() < 0.1)
    );
    // Two doors, a notched outline and a tray with a lip cut all draw.
    solid(
        r#"<model><part w="4000" h="2800" d="200" holes="-1000,-350,900,2100 1000,-350,900,2100"/></model>"#,
    );
    solid(
        r#"<model><part shape="extrude" points="0,0 400,0 400,300 0,300" d="10" holes="200,300,100,100"/></model>"#,
    );
    solid(r#"<model><part w="400" h="10" d="300" holes="0,150,100,80"/></model>"#);
    for refused in [
        "0,0,900,2800",
        "-2000,-350,900,2100",
        "0,-1400,500",
        "0,-350,900,2100 200,-350,900,2100",
    ] {
        let written =
            format!(r#"<model><part w="4000" h="2800" d="200" holes="{refused}"/></model>"#);
        assert!(parse(&written).is_err(), "{refused}");
    }
}

#[test]
fn what_is_on_a_part_elsewhere_stays_with_it() {
    let s = solid(
        r#"<model><part id="table" w="800" h="30" d="600">
             <part id="a" w="40" h="40" d="40"/>
           </part>
           <part id="stool" w="300" h="300" d="300" side="left" align="floor">
             <part id="b" w="20" h="20" d="20" on="a"/>
           </part></model>"#,
    );
    assert!((low(&s, "b") - low(&s, "a") - 40.0).abs() < 0.01);
}

#[test]
fn a_part_of_a_model_can_be_renamed_with_what_is_on_it() {
    let canvas = r#"<canvas><board id="a"/><board id="m" name="M"><model><part id="x" w="4" h="4" d="4"/></model></board></canvas>"#;
    let out = crate::replace_part(
        canvas,
        "board:M",
        r#"<board name="M"><model><part id="a" w="4" h="4" d="4"><part id="b" w="4" h="4" d="4" on="a"/></part></model></board>"#,
    )
    .unwrap();
    assert!(out.markup.contains(r#"on="a-2""#), "{}", out.markup);
}

#[test]
fn a_door_needs_a_level_side_and_a_real_width() {
    let doorway = r#"<model><part shape="extrude" points="0,0 200,0 400,0 400,300 0,300" d="10" holes="200,50,100,100"/></model>"#;
    solid(doorway);
    for refused in [
        r#"<model><part shape="extrude" points="0,0 100000,-10 100000,2000 0,2000" d="10" holes="50000,-50,1000,200"/></model>"#,
        r#"<model><part w="100000" h="100000" d="10" holes="49990,-40000,0.001,50000"/></model>"#,
    ] {
        assert!(parse(refused).is_err(), "{refused}");
    }
    // A hole near the edge of a face written far from the middle stays a hole.
    let sill = solid(
        r#"<model><part shape="extrude" points="99950,0 100000,0 100000,100 99950,100" d="10" holes="99975,49,10,80"/></model>"#,
    );
    let edge = sill.pieces[0]
        .triangles
        .iter()
        .filter(|t| t.iter().all(|p| (p[1] - sill.bounds.min[1]).abs() < 0.01));
    assert!(edge.count() >= 2);
}

#[test]
fn a_chain_of_on_goes_where_its_first_link_goes() {
    let s = solid(
        r#"<model><part id="table" w="800" h="30" d="600">
             <part id="a" w="40" h="40" d="40"/>
           </part>
           <part id="stool" w="300" h="300" d="300" side="left" align="floor">
             <part id="b" w="20" h="20" d="20" on="a"><part id="e" w="6" h="6" d="6" on="stool"/></part>
             <part id="c" w="10" h="10" d="10" on="b"/>
           </part></model>"#,
    );
    assert!((low(&s, "c") - low(&s, "b") - 20.0).abs() < 0.01);
    assert!((low(&s, "e") - low(&s, "stool") - 300.0).abs() < 0.01);
}

#[test]
fn a_narrow_door_in_a_very_long_wall_still_cuts() {
    solid(r#"<model><part w="100000" h="2800" d="200" holes="-1000,-350,1.5,2100"/></model>"#);
    let step = r#"<model><part shape="extrude" points="0,0 50000,0 50000.5,0.5 100000,0.5 100000,100 0,100" d="10" holes="20000,50,100,40"/></model>"#;
    assert_eq!(solid(step).bounds.size()[1], 100.0);
}

#[test]
fn what_stands_beside_a_stood_part_finds_the_floor_itself() {
    let s = solid(
        r#"<model><part id="sofa" w="900" h="400" d="500">
             <part id="table" w="800" h="30" d="600" side="right" gap="50" align="floor"/>
             <part id="lamp" w="40" h="300" d="40" on="table" side="right" gap="50" align="floor"/>
           </part></model>"#,
    );
    assert!((low(&s, "table") - low(&s, "sofa")).abs() < 0.01);
    assert!((low(&s, "lamp") - low(&s, "sofa")).abs() < 0.01);
}

#[test]
fn a_refused_hole_is_told_the_size_of_the_face() {
    let e = parse(r#"<model><part w="380" h="180" d="20" holes="190,90,120,30"/></model>"#)
        .unwrap_err();
    assert!(
        e.to_string().contains("runs -190 to 190 and -90 to 90"),
        "{e}"
    );
}
