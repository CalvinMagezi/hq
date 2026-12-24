//! Whole canvases, from markup to pixels.

use super::*;

const SCREEN: &str = r##"
<canvas accent="#0f766e">
  <board id="signin" name="Sign in" size="phone">
    <nav title="Welcome"/>
    <col pad="24" gap="16" grow="true">
      <text style="title">Sign in</text>
      <text color="muted">We send a code by SMS to check it is you.</text>
      <input label="Phone number" placeholder="07..." icon="phone"/>
      <checkbox checked label="Keep me signed in"/>
      <button w="fill">Continue</button>
    </col>
    <tabbar><tab icon="home" label="Home" active/><tab icon="user" label="Me"/></tabbar>
  </board>
  <mindmap id="ideas" name="Launch">
    <node text="Launch">
      <node text="Channels"><node text="WhatsApp"/><node text="Radio"/></node>
      <node text="Price"><node text="Weekly plan"/></node>
      <node text="Partners"/>
      <node text="Support"><node text="Phone line"/></node>
    </node>
  </mindmap>
  <flow id="onboard" name="Onboarding">
    <step id="start" shape="round">Open app</step>
    <step id="has" shape="decision">Has account?</step>
    <step id="in">Sign in</step>
    <step id="new">Create account</step>
    <step id="home" shape="round">Home</step>
    <link from="start" to="has"/>
    <link from="has" to="in" label="Yes"/>
    <link from="has" to="new" label="No"/>
    <link from="in" to="home"/>
    <link from="new" to="home"/>
    <link from="home" to="start" label="Sign out"/>
  </flow>
</canvas>"##;

fn laid(source: &str) -> Layout {
    layout(&parse(source).unwrap(), &NoAssets).unwrap()
}

fn element<'a>(board: &'a Board, id: &str) -> &'a Placed {
    board
        .elements()
        .iter()
        .find(|e| e.id == id)
        .unwrap_or_else(|| panic!("no {id}"))
}

#[test]
fn a_screen_a_mind_map_and_a_flow_lay_out_without_faults() {
    let laid = laid(SCREEN);
    assert_eq!(laid.findings, [], "{:#?}", laid.findings);
    assert_eq!(laid.boards.len(), 3);
    let screen = &laid.boards[0];
    assert_eq!((screen.w, screen.h), (390.0, 844.0));
    // The tab bar sits at the bottom, the button fills the padded width.
    let bar = element(screen, "tabbar1");
    assert!((bar.y + bar.h - 844.0).abs() < 1.0, "{bar:?}");
    let button = element(screen, "button1");
    assert_eq!((button.x, button.w, button.h), (24.0, 342.0, 44.0));
    // Boards do not sit on each other.
    for pair in laid.boards.windows(2) {
        assert!(pair[0].x + pair[0].w < pair[1].x);
    }
    // Every node of the mind map and flow is placed and none overlap.
    for board in &laid.boards[1..] {
        let nodes: Vec<&Placed> = board
            .elements()
            .iter()
            .filter(|e| matches!(e.kind, "node" | "step"))
            .collect();
        assert!(nodes.len() >= 5);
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
}

#[test]
fn every_part_draws_in_both_themes_and_every_format() {
    let parts = r##"<board id="all" size="tablet" pad="20">
      <row><button>Go</button><button variant="secondary" icon="plus">Add</button>
        <button variant="ghost">Skip</button><button variant="danger" size="lg">Delete</button></row>
      <row wrap="true"><chip selected label="Milk"/><chip label="Coffee"/><badge tone="success">Paid</badge>
        <avatar name="Jane Doe"/><icon name="bell"/></row>
      <input label="Password" type="password" value="secret"/>
      <input multiline="true" placeholder="Notes"/>
      <radio checked label="Cash"/><toggle on label="Reminders"/>
      <progress value="60"/>
      <grid cols="2"><stat label="Sales" value="UGX 250,000" delta="+12%"/><stat label="Costs" value="UGX 90,000" delta="-3%"/></grid>
      <card><item avatar="Asha K" title="Asha" subtitle="2 litres" trailing="4,000" chevron/><divider/>
        <item icon="truck" title="Delivery" subtitle="Tomorrow"/></card>
      <row><note>Ask the co-op</note><note tone="blue"><text weight="bold">Idea</text></note></row>
      <stack h="80"><circle size="60" bg="accent"><text color="on-accent">A</text></circle><box x="100" y="10" w="80" h="40" bg="surface" radius="8" shadow="md"/></stack>
      <image src="missing.png" alt="Farm photo"/>
    </board>"##;
    for theme in ["light", "dark"] {
        let source = format!("<canvas theme=\"{theme}\">{parts}</canvas>");
        let laid = laid(&source);
        let messages: Vec<String> = laid.findings.iter().map(Finding::to_string).collect();
        assert_eq!(messages.len(), 1, "{messages:#?}");
        assert!(messages[0].contains("missing.png"));
        for format in [Format::Png, Format::Jpg, Format::Svg] {
            let pic = render(
                &laid,
                None,
                &RenderOptions {
                    format,
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(pic.bytes.len() > 1000);
            match format {
                Format::Png => assert_eq!(&pic.bytes[..4], b"\x89PNG"),
                Format::Jpg => assert_eq!(&pic.bytes[..2], &[0xff, 0xd8]),
                Format::Svg => {
                    let svg = String::from_utf8(pic.bytes).unwrap();
                    assert!(
                        svg.starts_with("<svg") && !svg.contains("<text"),
                        "words are shapes"
                    );
                }
            }
        }
    }
}

/// The ink actually lands: a picture of dark words on white has dark pixels where the words are.
#[test]
fn words_are_drawn_with_the_built_in_font() {
    let laid =
        laid(r#"<board size="200x60" pad="10"><text size="30" weight="bold">HELLO</text></board>"#);
    let pic = render(&laid, None, &RenderOptions::default()).unwrap();
    assert_eq!((pic.width, pic.height), (400, 120));
    let img = image::load_from_memory(&pic.bytes).unwrap().to_rgb8();
    let dark = img.pixels().filter(|p| p[0] < 60 && p[1] < 60).count();
    assert!(dark > 800, "{dark} dark pixels");
}

#[test]
fn faults_are_said_in_words_with_the_id() {
    let laid = laid(
        r##"<board id="home" size="phone">
          <text id="faint" color="#cccccc">Hard to read</text>
          <button id="tiny" h="24">Tap</button>
          <row id="wide"><box w="500" h="40" bg="surface"/></row>
          <text id="clipped" lines="1">A very long line of words that cannot fit across a phone screen at all</text>
          <col h="900"><text id="below" y="880">x</text></col>
        </board>"##,
    );
    let all: Vec<String> = laid.findings.iter().map(Finding::to_string).collect();
    for want in [
        "#faint: text #cccccc on #ffffff has a contrast",
        "#tiny: is ",
        "board `home`",
        "#clipped: its text does not fit",
    ] {
        assert!(
            all.iter().any(|m| m.contains(want)),
            "no `{want}` in {all:#?}"
        );
    }
}

#[test]
fn a_picture_from_the_vault_is_drawn_and_nothing_else_is_read() {
    struct One(Vec<u8>);
    impl Assets for One {
        fn read(&self, src: &str) -> Option<Vec<u8>> {
            (src == "Media/red.png").then(|| self.0.clone())
        }
    }
    let mut red = Vec::new();
    image::RgbImage::from_pixel(10, 10, image::Rgb([255, 0, 0]))
        .write_to(&mut std::io::Cursor::new(&mut red), image::ImageFormat::Png)
        .unwrap();
    let source =
        r#"<board size="100x100" pad="0"><image src="Media/red.png" w="100" h="100"/></board>"#;
    let laid = layout(&parse(source).unwrap(), &One(red)).unwrap();
    assert_eq!(laid.findings, []);
    let pic = render(&laid, None, &RenderOptions::default()).unwrap();
    let img = image::load_from_memory(&pic.bytes).unwrap().to_rgb8();
    assert_eq!(img.get_pixel(100, 100).0, [255, 0, 0]);
}

#[test]
fn a_whole_canvas_and_one_board_by_name_render_and_the_outline_lists_ids() {
    let laid = laid(SCREEN);
    let all = render(&laid, None, &RenderOptions::default()).unwrap();
    let one = render(&laid, Some("Sign in"), &RenderOptions::default()).unwrap();
    assert!(all.width > one.width);
    assert_eq!((one.width, one.height), (780, 1688));
    let small = render(
        &laid,
        Some("signin"),
        &RenderOptions {
            max_side: Some(844),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!((small.width, small.height), (390, 844));
    assert!(render(&laid, Some("nope"), &RenderOptions::default()).is_err());
    let outline = outline(&laid);
    assert!(
        outline.contains("board signin \"Sign in\" 390x844"),
        "{outline}"
    );
    assert!(outline.contains("button button1 342x44"), "{outline}");
    assert!(outline.contains("step has"), "{outline}");
}
