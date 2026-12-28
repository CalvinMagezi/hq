use crate::{Edit, NoAssets, Place, apply, apply_noted, layout, parse, tidy};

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
    let done = apply_noted(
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
    let (out, left) = (done.markup, done.left_out);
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

fn copy(id: &str) -> Edit {
    Edit::Copy {
        id: id.into(),
        place: None,
    }
}

#[test]
fn a_copied_board_is_a_variant_with_its_own_ids_and_links() {
    let src = "<board id=\"home\" name=\"Home\"><flow><step id=\"a\">A</step><step id=\"b\">B</step><link from=\"a\" to=\"b\"/></flow></board>";
    let done = apply_noted(
        src,
        &[
            copy("home"),
            Edit::Set {
                id: "home-2".into(),
                attrs: vec![("theme".into(), Some("dark".into()))],
            },
            copy("home-2"),
        ],
    )
    .unwrap();
    assert_eq!(
        done.copied,
        [
            ("home".to_string(), "home-2".to_string()),
            ("home-2".to_string(), "home-3".to_string())
        ]
    );
    let out = &done.markup;
    assert!(out.contains("name=\"Home 2\""), "{out}");
    assert!(out.contains("from=\"a-2\" to=\"b-2\""), "{out}");
    let laid = layout(&parse(out).unwrap(), &NoAssets).unwrap();
    assert_eq!(laid.boards.len(), 3);
    assert!(laid.findings.is_empty(), "{:?}", laid.findings);
}

#[test]
fn elements_move_both_ways_and_into_an_empty_one() {
    let src = "<board><text id=\"one\">1</text><col id=\"box\"/><text id=\"two\">2</text></board>";
    let order = |edits: &[Edit]| {
        let out = apply(src, edits).unwrap();
        let canvas = parse(&out).unwrap();
        let mut all = Vec::new();
        canvas.root.walk(&mut all);
        let ids: Vec<_> = all
            .iter()
            .filter(|e| e.named)
            .map(|e| e.id.clone())
            .collect();
        ids.join(" ").replace("board1 ", "")
    };
    let to = |id: &str, place: Place| Edit::Move {
        id: id.into(),
        place,
    };
    assert_eq!(
        order(&[to("two", Place::Before("one".into()))]),
        "two one box"
    );
    assert_eq!(
        order(&[to("one", Place::After("two".into()))]),
        "box two one"
    );
    assert_eq!(
        order(&[to("one", Place::Into("box".into()))]),
        "box one two"
    );
    assert_eq!(
        order(&[to("two", Place::Into("box".into()))]),
        "one box two"
    );
    let e = apply(src, &[to("box", Place::Into("box".into()))]).unwrap_err();
    assert!(e.to_string().contains("inside itself"), "{e}");
    let beside = apply(
        src,
        &[Edit::Copy {
            id: "one".into(),
            place: Some(Place::Into("box".into())),
        }],
    )
    .unwrap();
    assert!(beside.contains("id=\"one-2\""), "{beside}");
}

#[test]
fn one_element_can_be_read_back() {
    let src = "<board><col><text>Hi</text></col></board>";
    assert_eq!(
        crate::markup_of(src, Some("col1")).unwrap(),
        "<col id=\"col1\"><text id=\"text1\">Hi</text></col>"
    );
    assert!(crate::markup_of(src, Some("nope")).is_err());
}

struct Northwind;

impl crate::Assets for Northwind {
    fn read(&self, src: &str) -> Option<Vec<u8>> {
        (src == "brand:northwind/light").then(|| {
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(64, 16)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            png.into_inner()
        })
    }

    fn brand(&self, name: &str) -> Option<crate::Brand> {
        (name == "northwind").then(|| crate::Brand {
            accent: "#7a1f5c".into(),
            bg: Some("#fffaf0".into()),
            radius: Some(2.0),
            ..Default::default()
        })
    }
}

#[test]
fn a_brand_dresses_every_board_and_an_unknown_one_is_said() {
    let src = "<canvas brand=\"northwind\"><board><image src=\"brand:logo\"/><card><button>Pay</button></card></board></canvas>";
    let laid = layout(&parse(src).unwrap(), &Northwind).unwrap();
    assert!(laid.findings.is_empty(), "{:?}", laid.findings);
    let picture = crate::render(
        &laid,
        None,
        &crate::RenderOptions {
            format: crate::Format::Svg,
            scale: None,
            max_side: None,
            min_side: None,
        },
    )
    .unwrap();
    let svg = String::from_utf8(picture.bytes).unwrap().to_lowercase();
    assert!(svg.contains("#7a1f5c") && svg.contains("#fffaf0"), "{svg}");
    assert!(svg.contains("data:image/png"), "the logo is drawn");

    let laid = layout(
        &parse("<board brand=\"nobody\"><text>x</text></board>").unwrap(),
        &Northwind,
    )
    .unwrap();
    assert!(laid.findings[0].message.contains("no brand `nobody`"));
}
