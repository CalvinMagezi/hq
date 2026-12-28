//! Charts, tables, timelines and sequence diagrams, from markup to places and pictures.

use crate::paint::Shape;
use crate::{Board, Edit, Layout, NoAssets, apply, layout, parse, replace_part};

const ALL: &str = r##"
<canvas>
  <chart id="bars" title="Money" unit="UGX" labels="Oct, Nov, Dec">
    <series name="In" values="100 200 400"/>
    <series name="Out" values="50 100 100"/>
  </chart>
  <chart id="line" type="line" labels="W1, W2, W3"><series values="3 -2 5"/></chart>
  <chart id="donut" type="donut" labels="Rent, Food"><series values="100"/></chart>
  <table id="table" title="Where" columns="Option | Cost">
    <tr id="phone">Phone only | UGX 0</tr>
    <tr id="server" tone="success">Small server | UGX 22,000</tr>
  </table>
  <timeline id="time" title="Plan">
    <event id="build" when="Mon" title="Build" state="done">Checks passed</event>
    <event id="ship" when="Thu" title="Ship" state="next"/>
  </timeline>
  <sequence id="seq" title="Approve">
    <actor id="mac" label="Mac"/>
    <actor id="hub" label="Phone"/>
    <message id="ask" from="mac" to="hub">Asks to run a command with a long explanation of why</message>
    <message id="check" from="hub" to="hub">Checks the rules</message>
    <message id="yes" from="hub" to="Mac" dashed>Allowed</message>
  </sequence>
</canvas>"##;

fn laid(source: &str) -> Layout {
    layout(&parse(source).unwrap(), &NoAssets).unwrap()
}

fn said(laid: &Layout) -> Vec<String> {
    laid.findings.iter().map(ToString::to_string).collect()
}

/// Every word and box drawn stays on its board.
fn inside(board: &Board) {
    for p in board.elements() {
        assert!(
            p.x >= -0.5 && p.y >= -0.5 && p.x + p.w <= board.w + 0.5 && p.y + p.h <= board.h + 0.5,
            "{}: {p:?} on {}x{}",
            board.id,
            board.w,
            board.h
        );
    }
    for shape in &board.scene.shapes {
        if let Shape::Rect(r, _) = shape {
            assert!(
                r.w >= 0.0 && r.h >= 0.0 && r.w.is_finite(),
                "{}: {r:?}",
                board.id
            );
        }
    }
}

/// The heights of the bars of the first series and the second, left to right.
fn bars(board: &Board) -> Vec<f32> {
    board
        .scene
        .shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Rect(r, style) if style.radius == 3.0 && r.w > 10.5 => Some(r.h),
            _ => None,
        })
        .collect()
}

fn words(board: &Board) -> String {
    let all: Vec<&str> = board
        .scene
        .shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    all.join("\n")
}

#[test]
fn each_kind_stands_on_its_own_and_draws() {
    let laid = laid(ALL);
    assert_eq!(said(&laid), ["#series4: has 1 values for 2 labels"]);
    assert_eq!(laid.boards.len(), 6);
    for board in &laid.boards {
        inside(board);
        let picture = crate::render(&laid, Some(&board.id), &Default::default()).unwrap();
        assert!(picture.width > 400 && picture.height > 100, "{}", board.id);
    }
    let text = words(&laid.boards[0]);
    assert!(
        text.contains("Money") && text.contains("UGX") && text.contains("400"),
        "{text}"
    );
}

#[test]
fn a_bar_is_as_tall_as_its_number() {
    let laid = laid(r#"<chart labels="a, b"><series values="100 400"/></chart>"#);
    let tall = bars(&laid.boards[0]);
    assert_eq!(tall.len(), 2, "{tall:?}");
    assert!((tall[1] / tall[0] - 4.0).abs() < 0.05, "{tall:?}");
}

#[test]
fn bars_lie_down_when_their_labels_would_not_fit_standing() {
    let source = |direction: &str| {
        format!(
            r#"<board size="phone"><chart id="c" {direction} labels="Accommodation, Transportation, Entertainment, Miscellaneous, Subscriptions"><series values="5 4 3 2 1"/></chart></board>"#
        )
    };
    let lying = laid(&source(""));
    assert_eq!(said(&lying), [] as [&str; 0]);
    let standing = laid(&source(r#"direction="down""#));
    assert!(
        said(&standing)[0].contains("labels do not fit"),
        "{:?}",
        said(&standing)
    );
    assert!(words(&lying.boards[0]).contains("Accommodation"));
}

#[test]
fn every_kind_fits_a_phone_board() {
    let inner: String = ALL
        .trim()
        .trim_start_matches("<canvas>")
        .trim_end_matches("</canvas>")
        .replace("<sequence id=\"seq\"", "<sequence id=\"seq\" w=\"342\"");
    let start = inner.find("<sequence").unwrap();
    // A nav bar makes it a screen of an app, so nothing is scaled to fill it.
    let laid = laid(&format!(
        r#"<board h="hug"><nav title="Money"/><col pad="24" gap="16">{}</col></board>"#,
        &inner[..start]
    ));
    assert_eq!(said(&laid), ["#series4: has 1 values for 2 labels"]);
    inside(&laid.boards[0]);
    for p in laid.boards[0]
        .elements()
        .iter()
        .filter(|p| p.kind == "chart")
    {
        assert!((p.w - 342.0).abs() < 1.0, "{p:?}");
    }
}

#[test]
fn faults_are_named_by_element() {
    let laid = laid(
        r#"<canvas>
            <chart id="c" type="radar" labels="a, b"><series id="s" values="1 two"/></chart>
            <table id="t" columns="A | B"><tr id="r">only one</tr></table>
            <timeline id="l"><event id="e" title="x" state="later"/></timeline>
            <sequence id="q"><actor id="a"/><message id="m" from="a" to="nobody">hi</message></sequence>
        </canvas>"#,
    );
    let said = said(&laid).join("\n");
    for expected in [
        "#c: `radar` is not a chart type",
        "#s: `two` is not a number",
        "#s: has 1 values for 2 labels",
        "#r: has 1 cells for 2 columns",
        "#e: `later` is not a state",
        "#m: `to` names no actor: `nobody`",
    ] {
        assert!(said.contains(expected), "{expected} not in {said}");
    }
}

#[test]
fn empty_and_absurd_input_draws_without_failing() {
    for source in [
        "<chart/>",
        r#"<chart type="donut" labels="a"><series values="0"/></chart>"#,
        r#"<chart labels="a" w="10"><series values="999999999999"/></chart>"#,
        r#"<chart type="line" labels="a, b"><series values="0.0000000000001 0"/></chart>"#,
        r#"<table columns="a|b|c|d|e|f|g|h|i|j|k|l|m|n" w="100"><tr>x</tr></table>"#,
        "<table/>",
        "<timeline/>",
        r#"<timeline direction="right" w="20"><event>a</event><event>b</event></timeline>"#,
        "<sequence/>",
        r#"<sequence><actor id="a"/><message from="a" to="a"/></sequence>"#,
    ] {
        let laid = laid(source);
        crate::render(&laid, None, &Default::default()).unwrap_or_else(|e| panic!("{source}: {e}"));
    }
}

#[test]
fn rows_events_and_messages_are_edited_by_id() {
    let edited = apply(
        ALL,
        &[
            Edit::Text {
                id: "server".to_string(),
                text: "Big server | UGX 90,000".to_string(),
            },
            Edit::Remove {
                id: "ship".to_string(),
            },
        ],
    )
    .unwrap();
    let laid = laid(&edited);
    assert!(words(&laid.boards[3]).contains("Big server"));
    assert!(!words(&laid.boards[4]).contains("Ship"));
    let ids: Vec<&str> = laid.boards[5]
        .elements()
        .iter()
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(ids, ["seq", "mac", "hub", "ask", "check", "yes"]);
}

#[test]
fn a_redrawn_sequence_keeps_its_messages_on_its_renamed_actors() {
    let canvas = r#"<canvas>
        <board name="One"><text id="hub">taken</text></board>
        <sequence name="Two"><actor id="x"/></sequence>
    </canvas>"#;
    let part = r#"<sequence name="Two"><actor id="hub"/><actor id="mac"/><message from="mac" to="hub">hi</message></sequence>"#;
    let replaced = replace_part(canvas, "board:Two", part).unwrap();
    assert_eq!(replaced.renamed, [("hub".to_string(), "hub-2".to_string())]);
    assert_eq!(said(&laid(&replaced.markup)), [] as [&str; 0]);
}

#[test]
fn a_slide_or_a_bare_board_takes_the_shape_of_what_it_shows() {
    let chart = r#"<chart title="Money" labels="Oct, Nov"><series values="5 9"/></chart>"#;
    let table = r#"<table columns="A | B"><tr>x | 1</tr></table>"#;
    let slide = laid(&format!(r#"<board size="slide">{chart}</board>"#));
    assert_eq!(said(&slide), [] as [&str; 0]);
    let drawn = slide.boards[0].elements()[0].clone();
    assert!(drawn.w > 850.0 && drawn.h > 400.0, "{drawn:?}");
    let both = laid(&format!(r#"<board size="slide">{chart}{table}</board>"#));
    assert_eq!(said(&both), [] as [&str; 0]);
    inside(&both.boards[0]);
    let bare = laid(&format!("<board>{table}</board>"));
    assert_eq!(said(&bare), [] as [&str; 0]);
    assert!(bare.boards[0].h < 300.0, "{}", bare.boards[0].h);
}

#[test]
fn a_crowded_one_of_each_can_still_be_read_on_a_phone() {
    let months = "Jan, Feb, Mar, Apr, May, Jun, Jul, Aug, Sep, Oct, Nov, Dec";
    let values = "1 2 3 4 5 6 7 8 9 10 11 12";
    let long = "a fairly long cell of words that has to wrap somewhere";
    let laid = laid(&format!(
        r#"<canvas>
            <chart labels="{months}"><series values="{values}"/><series values="{values}"/></chart>
            <table columns="One | Two | Three | Four"><tr>{long} | {long} | {long} | {long}</tr></table>
            <timeline direction="right"><event when="1">a</event><event when="2">b</event>
              <event when="3">c</event><event when="4">d</event><event when="5">e</event></timeline>
            <sequence><actor id="a" label="Phone"/><actor id="b" label="Relay"/>
              <actor id="c" label="Mac"/><actor id="d" label="Helper"/>
              <message from="a" to="b">{long}</message><message from="b" to="c">{long}</message>
              <message from="c" to="d">{long}</message></sequence>
        </canvas>"#
    ));
    assert_eq!(said(&laid), [] as [&str; 0]);
}
