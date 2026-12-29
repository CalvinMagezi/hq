use std::path::Path;

use super::*;

const SHOP: &str = r##"<canvas accent="#0f766e">
<board name="Home">
  <nav title="Shop"/>
  <col pad="16" gap="12" grow="1">
    <text id="hello" style="title">Good morning</text>
    <button id="sell">New sale</button>
  </col>
</board>
<board name="Stock"><text>Sugar</text></board>
</canvas>"##;

fn tools(vault: &Path) -> (Box<dyn HqTool>, Box<dyn HqTool>) {
    let mut all = create_canvas_tools(vault.to_path_buf(), None).into_iter();
    (all.next().unwrap(), all.next().unwrap())
}

#[tokio::test]
async fn draw_look_edit_and_export_a_canvas() {
    let v = tempfile::tempdir().unwrap();
    let (canvas, look) = tools(v.path());
    let out = canvas
        .execute(json!({"action": "draw", "title": "Shop app", "markup": SHOP}))
        .await
        .unwrap();
    let rel = out["path"].as_str().unwrap().to_string();
    assert_eq!(rel, "Notebooks/Design/Shop app.md");
    assert_eq!(out["boards"].as_array().unwrap().len(), 2);
    assert_eq!(out["findings"], json!([]), "{out}");
    let note = std::fs::read_to_string(v.path().join(&rel)).unwrap();
    assert!(note.contains("suite_kind: canvas") && is_canvas(&note));

    let seen = look.execute(json!({"path": rel})).await.unwrap();
    assert!(seen["elements"].as_str().unwrap().contains("button sell"));
    let pictures = seen[hq_tool_api::pictures::KEY].as_array().unwrap();
    assert_eq!(pictures.len(), 2);
    assert!(Path::new(pictures[0].as_str().unwrap()).is_file());

    let edited = canvas
        .execute(json!({"action": "edit", "path": rel, "changes": [
            {"op": "text", "id": "hello", "text": "Good evening"},
            {"op": "set", "id": "sell", "attrs": {"variant": "outline"}},
        ]}))
        .await
        .unwrap();
    assert_eq!(edited["findings"], json!([]), "{edited}");
    let note = std::fs::read_to_string(v.path().join(&rel)).unwrap();
    assert!(note.contains("Good evening") && note.contains(r#"variant="outline""#));

    let made = canvas
        .execute(json!({"action": "export", "path": rel, "format": "png"}))
        .await
        .unwrap();
    let files = made["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["kind"], "image");
    assert_eq!(files[0]["note"], rel.as_str());
    let first = v.path().join(files[0]["path"].as_str().unwrap());
    let drawn = image::open(first).unwrap();
    // Drawn sharp enough to zoom into: the long side is at least 3000.
    assert_eq!((drawn.width(), drawn.height()), (1386, 3000));

    for format in ["jpg", "svg"] {
        let made = canvas
            .execute(json!({"action": "export", "path": rel, "format": format, "board": "sheet"}))
            .await
            .unwrap();
        let file = &made["files"][0];
        assert!(file["path"].as_str().unwrap().ends_with(format), "{made}");
        assert!(file["size"].as_u64().unwrap() > 500);
    }

    let pages = pages(v.path(), &rel, 12).unwrap();
    assert_eq!((pages.boards, pages.images.len()), (2, 2));
}

#[tokio::test]
async fn a_mistake_in_the_markup_writes_nothing() {
    let v = tempfile::tempdir().unwrap();
    let (canvas, _) = tools(v.path());
    let e = canvas
        .execute(json!({"action": "draw", "path": "Notebooks/x.md", "markup": "<board><buton/></board>"}))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("<button>"), "{e}");
    assert!(!v.path().join("Notebooks/x.md").exists());

    canvas
        .execute(json!({"action": "draw", "path": "Notebooks/x.md", "markup": "<board><text id=\"a\">one</text></board>"}))
        .await
        .unwrap();
    let before = std::fs::read_to_string(v.path().join("Notebooks/x.md")).unwrap();
    let e = canvas
        .execute(
            json!({"action": "edit", "path": "Notebooks/x.md", "changes": [
                {"op": "text", "id": "a", "text": "two"},
                {"op": "remove", "id": "nope"},
            ]}),
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("change 2"), "{e}");
    assert_eq!(
        std::fs::read_to_string(v.path().join("Notebooks/x.md")).unwrap(),
        before
    );
}

#[tokio::test]
async fn a_second_canvas_with_the_same_title_does_not_replace_the_first() {
    let v = tempfile::tempdir().unwrap();
    let (canvas, _) = tools(v.path());
    let draw = json!({"action": "draw", "markup": "<mindmap name=\"Plan\"><node text=\"Plan\"/></mindmap>"});
    let a = canvas.execute(draw.clone()).await.unwrap();
    let b = canvas.execute(draw).await.unwrap();
    assert_eq!(a["path"], "Notebooks/Design/Plan.md");
    assert_eq!(b["path"], "Notebooks/Design/Plan-2.md");
}

#[tokio::test]
async fn help_names_the_parts_and_the_icons() {
    let v = tempfile::tempdir().unwrap();
    let (canvas, _) = tools(v.path());
    let out = canvas.execute(json!({"action": "help"})).await.unwrap();
    assert!(out["reference"].as_str().unwrap().contains("<tabbar>"));
    assert!(out["icons"].as_str().unwrap().contains("home"));
}

/// Every example in the reference must draw, so the model is never taught something that fails.
#[tokio::test]
async fn a_draft_in_html_habits_draws_and_says_what_it_left_out() {
    let v = tempfile::tempdir().unwrap();
    let (canvas, _) = tools(v.path());
    let out = canvas
        .execute(json!({"action": "draw", "title": "habits",
            "markup": "<div padding=\"16px\"><h1>Stock</h1><ul><li margin=\"4\">Sugar</li></ul></div>"}))
        .await
        .unwrap();
    assert_eq!(out["findings"], json!([]), "{out}");
    let left = out["left_out"].as_array().unwrap();
    assert_eq!(left.len(), 1, "{out}");
    assert!(left[0].as_str().unwrap().contains("`margin`"), "{out}");

    let path = out["path"].as_str().unwrap();
    let out = canvas
        .execute(json!({"action": "edit", "path": path,
            "changes": [{"op": "append", "id": "col1", "markup": "<p>Restock</p>"}]}))
        .await
        .unwrap();
    assert!(out.get("left_out").is_none(), "{out}");
    let note = std::fs::read_to_string(v.path().join(path)).unwrap();
    assert!(!note.contains("<p") && note.contains("Restock"), "{note}");
}

#[tokio::test]
async fn a_board_is_read_back_copied_and_changed() {
    let v = tempfile::tempdir().unwrap();
    let (canvas, _) = tools(v.path());
    let out = canvas
        .execute(json!({"action": "draw", "title": "variants",
            "markup": "<board name=\"Home\"><button id=\"go\">Pay</button></board>"}))
        .await
        .unwrap();
    let path = out["path"].as_str().unwrap().to_string();
    let read = canvas
        .execute(json!({"action": "read", "path": path, "id": "go"}))
        .await
        .unwrap();
    assert_eq!(read["markup"], "<button id=\"go\">Pay</button>");
    assert_eq!(read["hash"], out["hash"]);

    let out = canvas
        .execute(json!({"action": "edit", "path": path, "changes": [
            {"op": "copy", "id": "board1"},
            {"op": "set", "id": "go-2", "attrs": {"variant": "outline"}},
        ]}))
        .await
        .unwrap();
    assert_eq!(out["copied"], json!({"board1": "board1-2"}), "{out}");
    assert_eq!(out["boards"].as_array().unwrap().len(), 2, "{out}");
}

#[tokio::test]
async fn a_brand_kit_in_the_vault_is_listed_and_worn() {
    let v = tempfile::tempdir().unwrap();
    let dir = v.path().join("Notebooks/Projects/Northwind/Branding");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("brand.yaml"),
        "brand: northwind\nprimary_color: \"#7a1f5c\"\nfont: Inter\ncanvas:\n  radius: 2\n",
    )
    .unwrap();
    let (canvas, _) = tools(v.path());
    let help = canvas.execute(json!({"action": "help"})).await.unwrap();
    assert_eq!(help["brands"], "northwind");
    let out = canvas
        .execute(json!({"action": "draw", "title": "brand",
            "markup": "<board brand=\"northwind\"><button>Pay</button></board>"}))
        .await
        .unwrap();
    assert_eq!(out["findings"], json!([]), "{out}");
}

#[tokio::test]
async fn every_example_in_the_reference_draws_cleanly() {
    let v = tempfile::tempdir().unwrap();
    let (canvas, _) = tools(v.path());
    let examples: Vec<&str> = hq_canvas::REFERENCE
        .split("\n```")
        .skip(1)
        .step_by(2)
        .map(|b| b.trim_start_matches('\n'))
        .collect();
    assert_eq!(examples.len(), 5);
    for (i, markup) in examples.iter().enumerate() {
        let out = canvas
            .execute(json!({"action": "draw", "title": format!("e{i}"), "markup": markup}))
            .await
            .unwrap_or_else(|e| panic!("example {i}: {e}"));
        assert_eq!(out["findings"], json!([]), "example {i}: {out}");
    }
}

#[tokio::test]
async fn a_drawing_is_shown_in_the_reply_and_a_fix_shows_the_fixed_one() {
    let v = tempfile::tempdir().unwrap();
    let (canvas, _) = tools(v.path());
    let out = canvas
        .execute(json!({"action": "draw", "title": "Order", "markup":
            r#"<flow><step id="a">Order comes in</step><step id="b">Pack it</step></flow>"#}))
        .await
        .unwrap();
    let first = &out["files"][0];
    assert_eq!(out["files"].as_array().unwrap().len(), 1, "{out}");
    assert_eq!(first["shows"], true);
    assert_eq!(first["note"], out["path"]);
    let file = v.path().join(first["path"].as_str().unwrap());
    let drawn = image::open(&file).unwrap();
    // Sharp enough to zoom into, and never past the cap.
    let long = drawn.width().max(drawn.height());
    assert!((1200..=2000).contains(&long), "{long}");

    let edited = canvas
        .execute(json!({"action": "edit", "path": out["path"],
            "changes": [{"op": "text", "id": "b", "text": "Send it"}]}))
        .await
        .unwrap();
    let second = &edited["files"][0];
    assert_ne!(
        second["path"], first["path"],
        "an earlier reply keeps its picture"
    );
    assert!(file.is_file());

    let quiet = canvas
        .execute(json!({"action": "edit", "path": out["path"], "show": false,
            "changes": [{"op": "text", "id": "b", "text": "Deliver it"}]}))
        .await
        .unwrap();
    assert!(quiet.get("files").is_none(), "{quiet}");
}

#[tokio::test]
async fn a_large_design_is_shown_only_when_asked() {
    let v = tempfile::tempdir().unwrap();
    let (canvas, _) = tools(v.path());
    let boards: String = (1..=5)
        .map(|n| format!(r#"<board name="Screen {n}"><text>Stock</text></board>"#))
        .collect();
    let draw =
        json!({"action": "draw", "title": "App", "markup": format!("<canvas>{boards}</canvas>")});
    let out = canvas.execute(draw).await.unwrap();
    assert!(out.get("files").is_none(), "{out}");
    let asked = canvas
        .execute(json!({"action": "edit", "path": out["path"], "show": true,
            "changes": [{"op": "set", "id": "canvas", "attrs": {"accent": "#0f766e"}}]}))
        .await
        .unwrap();
    assert_eq!(asked["files"].as_array().unwrap().len(), 1, "{asked}");
}

/// The markup the model is handed with the tool must draw cleanly, and arrive whole.
#[tokio::test]
async fn the_quick_diagrams_handed_over_with_the_tool_draw() {
    let v = tempfile::tempdir().unwrap();
    let (canvas, _) = tools(v.path());
    let note = canvas.behavioral_prompt().unwrap();
    assert!(
        note.chars().count() <= 280,
        "{} is cut",
        note.chars().count()
    );
    for (from, to) in [("<flow>", "</flow>"), ("<mindmap>", "</mindmap>")] {
        let markup = &note[note.find(from).unwrap()..note.find(to).unwrap() + to.len()];
        let out = canvas
            .execute(json!({"action": "draw", "title": "quick", "markup": markup}))
            .await
            .unwrap();
        assert_eq!(out["findings"], json!([]), "{out}");
        assert!(out.get("left_out").is_none(), "{out}");
        assert_eq!(out["files"].as_array().unwrap().len(), 1, "{out}");
    }
}

#[tokio::test]
async fn a_model_exports_as_files_a_printer_and_a_viewer_open() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path();
    let tools = create_canvas_tools(vault.to_path_buf(), None);
    let canvas = &tools[0];
    let drawn = canvas
        .execute(json!({"action": "draw", "title": "Peg", "show": false,
            "markup": r#"<model name="Peg"><part shape="cylinder" dia="8" h="30"/></model>"#}))
        .await
        .unwrap();
    let rel = drawn["path"].as_str().unwrap().to_string();
    for (format, mime) in [("stl", "model/stl"), ("glb", "model/gltf-binary")] {
        let out = canvas
            .execute(json!({"action": "export", "path": rel, "format": format, "board": "sheet"}))
            .await
            .unwrap();
        let file = &out["files"][0];
        assert_eq!(file["mime"], mime, "{out}");
        assert_eq!(
            file["model_size"], "8.0 wide, 30.0 high, 8.0 deep (mm)",
            "{out}"
        );
        let path = file["path"].as_str().unwrap();
        assert!(path.ends_with(&format!("Peg.{format}")), "{path}");
        assert!(std::fs::metadata(vault.join(path)).unwrap().len() > 500);
    }
    let flat = canvas
        .execute(json!({"action": "draw", "title": "Flat", "show": false,
            "markup": "<canvas><board size=\"auto\"><text>Hi</text></board></canvas>"}))
        .await
        .unwrap();
    let refused = canvas
        .execute(json!({"action": "export", "path": flat["path"], "format": "stl"}))
        .await
        .unwrap_err();
    assert!(
        format!("{refused:#}").contains("no 3D <model>"),
        "{refused:#}"
    );
}
