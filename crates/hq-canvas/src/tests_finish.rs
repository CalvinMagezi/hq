//! How charts, tables and sequences are finished: what stays on one line, what fills its room.

use super::*;
use crate::paint::Shape;

fn laid(source: &str) -> Layout {
    layout(&parse(source).unwrap(), &NoAssets).unwrap()
}

/// Where each run of words that reads `want` was written.
fn written(board: &Board, want: &str) -> Vec<(f32, f32)> {
    board
        .scene
        .shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Text { x, y, text, .. } if text == want => Some((*x, *y)),
            _ => None,
        })
        .collect()
}

const MONTHS: &str = r#"<chart type="bar" title="Money" unit="UGX" labels="Jul, Aug, Sep, Oct, Nov, Dec">
  <series name="In" values="1200000 1450000 980000 1600000 1720000 2100000"/>
  <series name="Out" values="900000 1100000 1050000 1200000 1300000 1650000" tone="warning"/>
</chart>"#;

#[test]
fn a_unit_follows_its_title_and_every_bar_keeps_its_number() {
    let laid = laid(MONTHS);
    let board = &laid.boards[0];
    assert_eq!(written(board, "UGX")[0].1, written(board, "Money")[0].1);
    for value in ["1.2M", "900k", "980k", "2.1M"] {
        assert!(!written(board, value).is_empty(), "{value}");
    }
}

#[test]
fn a_table_never_breaks_a_figure() {
    let laid = laid(
        r#"<table columns="Where the relay should run | Monthly cost | What happens with the phone off">
             <tr>A small rented server somewhere else | UGX 22,000 | Messages wait and are sent later</tr>
           </table>"#,
    );
    assert_eq!(written(&laid.boards[0], "UGX 22,000").len(), 1);
}

#[test]
fn a_crowded_line_names_every_few_points_instead_of_complaining() {
    let days: Vec<String> = (1..=30).map(|d| format!("Day {d}")).collect();
    let laid = laid(&format!(
        r#"<chart type="line" labels="{}"><series values="{}"/></chart>"#,
        days.join(", "),
        vec!["4"; 30].join(" ")
    ));
    assert_eq!(laid.findings, [], "{:#?}", laid.findings);
    let board = &laid.boards[0];
    assert!(!written(board, "Day 1").is_empty());
    assert!(written(board, "Day 2").is_empty());
}

#[test]
fn a_chart_fills_a_taller_card_and_figures_in_a_row_stand_level() {
    let laid = laid(
        r#"<board size="desktop">
             <row>
               <stat id="a" label="Money in" value="1" delta="+2%"/>
               <stat id="b" label="Owed" value="3"/>
             </row>
             <row grow="1" align="stretch">
               <card grow="1"><chart id="c" labels="A, B"><series values="1 2"/></chart></card>
               <card w="200"><text>Side</text></card>
             </row>
           </board>"#,
    );
    let board = &laid.boards[0];
    let of = |id: &str| {
        board
            .elements()
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .clone()
    };
    assert_eq!(of("a").h, of("b").h);
    assert!(of("c").h > 500.0, "{}", of("c").h);
    // The words keep their size; only the plot is taller.
    let sizes = board.scene.shapes.iter().filter_map(|s| match s {
        Shape::Text { text, size, .. } if text == "A" => Some(*size),
        _ => None,
    });
    assert_eq!(sizes.collect::<Vec<_>>(), [13.0]);
}

#[test]
fn each_message_in_a_sequence_carries_its_number() {
    let laid = laid(
        r#"<sequence><actor id="a"/><actor id="b"/>
             <message from="a" to="b">Ask</message><message from="b" to="a" dashed>Answer</message>
           </sequence>"#,
    );
    let board = &laid.boards[0];
    assert_eq!(written(board, "1").len(), 1);
    assert_eq!(written(board, "2").len(), 1);
}

/// The size words that read `want` come out at, once every group they are in has scaled them.
fn shown_size(board: &Board, want: &str) -> f32 {
    let mut scale = vec![1.0f32];
    for shape in &board.scene.shapes {
        let k = scale.last().copied().unwrap_or(1.0);
        match shape {
            Shape::Shift(_, _, by) => scale.push(k * by),
            Shape::EndShift => {
                scale.pop();
            }
            Shape::Text { text, size, .. } if text == want => return size * k,
            _ => {}
        }
    }
    panic!("`{want}` was not written");
}

#[test]
fn a_sparse_slide_is_set_larger_and_a_full_one_is_left_as_written() {
    let sparse = laid(r#"<board size="slide"><col pad="48"><text>Short</text></col></board>"#);
    let board = &sparse.boards[0];
    assert_eq!((board.w, board.h), (960.0, 540.0));
    assert_eq!(shown_size(board, "Short"), 21.0);
    let rows = "<text>One more line of the report</text>".repeat(20);
    let full = laid(&format!(
        r#"<board size="slide"><col pad="16" gap="4">{rows}</col></board>"#
    ));
    assert_eq!(
        shown_size(&full.boards[0], "One more line of the report"),
        14.0
    );
}

#[test]
fn bars_inside_a_wrapping_column_still_reach_the_edges_of_the_screen() {
    let laid = laid(
        r#"<board size="phone"><col>
             <nav id="top" title="Farm"/><text>Today</text>
             <tabbar id="tabs"><tab label="Home"/><tab label="Cows"/></tabbar>
           </col></board>"#,
    );
    let board = &laid.boards[0];
    let tabs = board.elements().iter().find(|e| e.id == "tabs").unwrap();
    assert_eq!((tabs.x, tabs.w), (0.0, 390.0));
    assert_eq!(tabs.y + tabs.h, board.h);
}

#[test]
fn a_wrapping_row_on_a_board_with_no_size_wraps_at_a_width_a_phone_reads() {
    let notes = "<note>Read the milk book from a photo</note>".repeat(6);
    let laid = laid(&format!(
        r#"<board size="auto"><col pad="24"><row wrap gap="16">{notes}</row></col></board>"#
    ));
    assert_eq!(laid.findings, [], "{:#?}", laid.findings);
    assert_eq!(laid.boards[0].w, 640.0);
}

#[test]
fn a_long_link_turns_between_ranks_and_not_through_a_neighbours_words() {
    let laid = laid(
        r#"<flow>
             <step id="a" label="Hub"/><step id="m" label="Model provider"/>
             <step id="b" label="Mac helper"/><step id="c" label="Vault"/>
             <link from="a" to="m"/><link from="a" to="b" label="runs"/><link from="a" to="c"/>
             <link from="b" to="c"/>
           </flow>"#,
    );
    let board = &laid.boards[0];
    let (x, baseline) = written(board, "runs")[0];
    let middle = baseline - 4.7;
    for shape in &board.scene.shapes {
        let Shape::Path(d, _) = shape else { continue };
        if d.ends_with('Z') {
            continue; // an arrowhead
        }
        let numbers: Vec<f32> = d.split(' ').filter_map(|n| n.parse().ok()).collect();
        let points: Vec<&[f32]> = numbers.chunks_exact(2).collect();
        for run in points.windows(2) {
            let (from, to) = (run[0], run[1]);
            let level = (from[1] - to[1]).abs() < 0.1;
            let across = from[0].min(to[0]) < x && x < from[0].max(to[0]);
            assert!(
                !(level && across && (from[1] - middle).abs() < 10.0),
                "a line runs through the words: {d}"
            );
        }
    }
}
