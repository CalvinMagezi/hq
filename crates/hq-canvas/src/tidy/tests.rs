use crate::{Edit, NoAssets, apply, apply_noted, layout, parse, tidy};

/// The markup a draft turns into, and what was left out of it.
fn read(markup: &str) -> (String, Vec<String>) {
    let t = tidy(markup).unwrap();
    parse(&t.markup).unwrap_or_else(|e| panic!("{markup}\n{}\n{e}", t.markup));
    (t.markup, t.left_out)
}

#[test]
fn canvas_markup_is_kept_byte_for_byte() {
    let src = "<board name=\"A\"  size=\"phone\">\n  <!-- note -->\n  <text style=\"title\">Hi</text>\n</board>";
    let (out, left) = read(src);
    assert_eq!(out, src);
    assert!(left.is_empty());
}

#[test]
fn every_example_in_the_reference_is_canvas_markup_already() {
    let mut block = String::new();
    let mut inside = false;
    for line in crate::REFERENCE.lines() {
        if line.starts_with("```") {
            if inside {
                let (out, left) = read(&block);
                assert!(left.is_empty(), "{left:?}");
                // Bare flags get a value, and nothing else moves.
                assert_eq!(out.replace("=\"true\"", ""), block.replace("=\"true\"", ""));
                block.clear();
            }
            inside = !inside;
        } else if inside {
            block.push_str(line);
            block.push('\n');
        }
    }
}

#[test]
fn html_habits_become_the_nearest_part() {
    let (out, left) = read(
        "<board><div padding=\"16px\" background=\"red\"><h1>Sales</h1><p>Up <b>12%</b></p><hr><img url=\"a.png\"></div></board>",
    );
    assert!(left.is_empty(), "{left:?}");
    for want in [
        "<col pad=\"16\" bg=\"danger\">",
        "<text style=\"title\">Sales</text>",
        "<text>Up 12%</text>",
        "<divider/>",
        "<image src=\"a.png\"/>",
    ] {
        assert!(out.contains(want), "{want} in {out}");
    }
}

#[test]
fn a_css_style_is_read_and_what_it_cannot_say_is_listed() {
    let (out, left) = read(
        "<board>\n<text style=\"color: red; font-size: 20px; font-family: serif\">x</text>\n<text margin=\"4\">y</text></board>",
    );
    assert!(out.contains("<text color=\"danger\" size=\"20\">"), "{out}");
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(
        left[0].starts_with("line 2: <text> has no `font-family`"),
        "{left:?}"
    );
    assert!(left[1].contains("`gap` or `pad`"), "{left:?}");
}

#[test]
fn a_table_written_with_cells_and_a_chart_written_with_bars() {
    let (out, left) = read(
        "<canvas><table><thead><tr><th>Item</th><th>Cost</th></tr></thead><tbody><tr><td>Sugar</td><td>4,500</td></tr></tbody></table><chart type=\"pie\"><title>Spend</title><slice label=\"Rent\" value=\"3\"/><slice label=\"Food\" value=\"5\"/></chart></canvas>",
    );
    assert!(left.is_empty(), "{left:?}");
    assert!(out.contains("columns=\"Item | Cost\""), "{out}");
    assert!(out.contains("<tr>Sugar | 4,500</tr>"), "{out}");
    assert!(out.contains("labels=\"Rent, Food\""), "{out}");
    assert!(out.contains("<series values=\"3 5\"/>"), "{out}");
    assert!(out.contains("type=\"donut\""), "{out}");
    assert!(out.contains("title=\"Spend\""), "{out}");
}

#[test]
fn parts_without_a_board_get_one_and_a_card_title_becomes_a_heading() {
    let (out, _) = read("<card title=\"Today\">All <b>fine</b></card>");
    assert!(out.starts_with("<board size=\"auto\""), "{out}");
    assert!(
        out.contains("<text style=\"subtitle\">Today</text>"),
        "{out}"
    );
    let (out, _) = read("<text>Heading</text><chart><series values=\"1 2\"/></chart>");
    assert!(out.starts_with("<canvas><board "), "{out}");
    let (out, _) = read("<board name=\"A\"/><button>Go</button>");
    assert!(out.contains("<board name=\"A\"/><board "), "{out}");
    let (out, _) = read("<node text=\"Launch\"><item text=\"People\"/></node>");
    assert!(out.starts_with("<mindmap>"), "{out}");
}

#[test]
fn diagrams_take_the_other_words_for_their_pieces() {
    let (out, left) = read(
        "<flow title=\"Order\"><node id=\"a\" label=\"In\"/><step id=\"b\" shape=\"diamond\">Ok?</step><edge source=\"a\" target=\"b\"/></flow>",
    );
    assert!(left.is_empty(), "{left:?}");
    assert!(out.contains("<step id=\"a\" label=\"In\"/>"), "{out}");
    assert!(out.contains("<link from=\"a\" to=\"b\"/>"), "{out}");
    assert!(out.contains("shape=\"decision\""), "{out}");
    let (out, _) =
        read("<timeline><item date=\"Mon\" label=\"Build\" status=\"done\"/></timeline>");
    assert!(
        out.contains("<event when=\"Mon\" title=\"Build\" state=\"done\"/>"),
        "{out}"
    );
}

#[test]
fn a_fence_bare_values_and_a_less_than_sign_are_forgiven() {
    let (out, left) = read(
        "```xml\n<board><col gap=12 pad=8/><text>if a < b &amp; c&nbsp;d</text><br></board>\n```",
    );
    assert!(left.is_empty(), "{left:?}");
    assert!(out.contains("gap=\"12\" pad=\"8\"/>"), "{out}");
    assert!(out.contains("a &lt; b"), "{out}");
}

#[test]
fn rewriting_twice_changes_nothing() {
    let (once, _) = read(
        "<div title=\"X\"><ul><li>One</li><li>Two</li></ul><table><tr><td>a</td></tr></table></div>",
    );
    assert_eq!(read(&once).0, once);
    assert!(once.contains("• One"), "{once}");
}

#[test]
fn edits_take_the_same_habits_and_report_what_they_drop() {
    let src = "<board id=\"home\"><col id=\"list\" pad=\"8\"/></board>";
    let (out, left) = apply_noted(
        src,
        &[
            Edit::Append {
                id: "list".into(),
                markup: "<div margin=\"2\"><h2>New</h2></div>".into(),
            },
            Edit::Append {
                id: "home".into(),
                markup: "<p>after</p>".into(),
            },
        ],
    )
    .unwrap();
    assert!(
        out.contains("<col><text style=\"heading\">New</text></col>"),
        "{out}"
    );
    assert!(out.contains("<text>after</text>"), "{out}");
    assert_eq!(left.len(), 1, "{left:?}");
    let out = apply(
        src,
        &[Edit::Set {
            id: "list".into(),
            attrs: vec![("padding".into(), Some("16".into()))],
        }],
    )
    .unwrap();
    assert!(
        out.contains("pad=\"16\"") && !out.contains("pad=\"8\""),
        "{out}"
    );
}

#[test]
fn a_rewritten_draft_draws_without_findings() {
    let (out, _) =
        read("<div><header title=\"Shop\"></header><ul><li>Sugar</li></ul><a>Add more</a></div>");
    let laid = layout(&parse(&out).unwrap(), &NoAssets).unwrap();
    assert!(laid.findings.is_empty(), "{out}\n{:?}", laid.findings);
}

#[test]
fn a_diagram_with_its_joins_left_unsaid_still_joins() {
    for draft in [
        "<flow><step>One</step><step>Two</step></flow>",
        "<flow><step id=\"a\">One</step><step id=\"b\">Two</step><link from=\"One\" to=\"two\"/></flow>",
        "<sequence><message from=\"Phone\" to=\"Mac\">Hi</message><message from=\"Mac\" to=\"phone\">Yes</message></sequence>",
    ] {
        let laid = layout(&parse(draft).unwrap(), &NoAssets).unwrap();
        assert!(laid.findings.is_empty(), "{draft}: {:?}", laid.findings);
    }
}
