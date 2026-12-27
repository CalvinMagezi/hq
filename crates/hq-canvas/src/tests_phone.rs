//! A picture is read on a phone: diagrams take a shape that can be, and the check says when a
//! board cannot.

use super::*;

fn laid(source: &str) -> Layout {
    layout(&parse(source).unwrap(), &NoAssets).unwrap()
}

fn map(attrs: &str) -> String {
    let branches: String = ["Shown", "Not shown", "Proposed", "Outcome"]
        .iter()
        .map(|b| {
            format!(
                r#"<node text="{b}"><node text="Recovered from formatting and gate failures"/>
                   <node text="Offline recovery was not tested"/></node>"#
            )
        })
        .collect();
    format!(r#"<mindmap id="m" {attrs}><node text="Live eval\nPR 7">{branches}</node></mindmap>"#)
}

fn nodes_stay_apart_and_on(board: &Board) {
    let nodes: Vec<&Placed> = board
        .elements()
        .iter()
        .filter(|e| matches!(e.kind, "node" | "step"))
        .collect();
    for (i, a) in nodes.iter().enumerate() {
        assert!(a.x >= 0.0 && a.x + a.w <= board.w + 0.5, "{a:?}");
        assert!(a.y >= 0.0 && a.y + a.h <= board.h + 0.5, "{a:?}");
        for b in &nodes[i + 1..] {
            let apart =
                a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
            assert!(apart, "{a:?} overlaps {b:?}");
        }
    }
}

#[test]
fn a_written_out_line_break_in_an_attribute_breaks_the_line() {
    let canvas = parse(&map("")).unwrap();
    let root = &canvas.root.children[0].children[0];
    assert_eq!(root.attr("text"), Some("Live eval\nPR 7"));
}

#[test]
fn a_wide_mind_map_on_a_screen_board_becomes_cards_a_phone_can_read() {
    let laid = laid(&format!(
        r#"<board size="desktop">{}</board>"#,
        map(r#"direction="right""#)
    ));
    assert_eq!(laid.findings, [], "{:#?}", laid.findings);
    let board = &laid.boards[0];
    assert!(board.w <= 640.0, "{}", board.w);
    // The board takes the map's height, not the desktop's.
    let bottom = board
        .elements()
        .iter()
        .map(|e| e.y + e.h)
        .fold(0.0, f32::max);
    assert!(board.h - bottom < 80.0, "{} {bottom}", board.h);
    nodes_stay_apart_and_on(board);
}

#[test]
fn asking_for_the_map_keeps_the_branches_and_the_check_says_it_is_too_wide() {
    let laid = laid(&map(r#"layout="map""#));
    assert!(laid.boards[0].w > 640.0);
    let said: Vec<String> = laid.findings.iter().map(Finding::to_string).collect();
    assert!(
        said.iter().any(|m| m.contains("cannot be read")),
        "{said:#?}"
    );
}

#[test]
fn a_flow_written_across_that_would_be_too_wide_runs_downward() {
    let steps: String = (0..7)
        .map(|i| format!(r#"<step id="s{i}">Build the release number {i}</step>"#))
        .collect();
    let links: String = (1..7)
        .map(|i| format!(r#"<link from="s{}" to="s{i}"/>"#, i - 1))
        .collect();
    let laid = laid(&format!(r#"<flow direction="right">{steps}{links}</flow>"#));
    let board = &laid.boards[0];
    assert!(
        board.h > board.w && board.w <= 640.0,
        "{}x{}",
        board.w,
        board.h
    );
    assert_eq!(laid.findings, [], "{:#?}", laid.findings);
}

#[test]
fn a_slide_keeps_its_shape_and_the_diagram_is_fitted_into_it() {
    let laid = laid(&format!(
        r#"<board size="slide"><text style="title">The run</text>{}</board>"#,
        map("")
    ));
    let board = &laid.boards[0];
    assert_eq!((board.w, board.h), (960.0, 540.0));
    nodes_stay_apart_and_on(board);
}

#[test]
fn content_bunched_in_a_corner_of_a_fixed_board_is_said() {
    let laid = laid(r#"<board id="b" size="square"><text>Alone</text></board>"#);
    let said: Vec<String> = laid.findings.iter().map(Finding::to_string).collect();
    assert_eq!(said.len(), 2, "{said:#?}");
    assert!(said[0].starts_with("#b: leaves the right"), "{said:#?}");
    assert!(said[1].starts_with("#b: leaves the bottom"), "{said:#?}");
}

#[test]
fn list_rows_line_up_with_their_heading_and_centred_boards_centre_their_badges() {
    let laid = laid(
        r#"<board id="s" size="phone"><col pad="16"><text id="h">Low</text>
             <item id="i" title="Sugar" icon="package"/></col></board>
           <board id="p" size="phone" align="center"><badge id="g" label="Saturday"/></board>"#,
    );
    let at = |b: usize, id: &str| {
        laid.boards[b]
            .elements()
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .clone()
    };
    assert_eq!(at(0, "i").x, at(0, "h").x);
    let badge = at(1, "g");
    assert!((badge.x + badge.w / 2.0 - 195.0).abs() < 1.0, "{badge:?}");
}

#[test]
fn a_picture_is_drawn_sharp_enough_to_zoom_when_asked() {
    let laid = laid(&map(""));
    let opts = RenderOptions {
        min_side: Some(3000),
        ..Default::default()
    };
    let picture = render(&laid, None, &opts).unwrap();
    assert!(picture.width.max(picture.height) >= 2999);
}
