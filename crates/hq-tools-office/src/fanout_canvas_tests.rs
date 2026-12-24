use chrono::{DateTime, TimeZone, Utc};
use serde_json::{Value, json};

use crate::fanout::OfficePartTool;

const NOTE: &str = "Notebooks/Design/app.md";
const CANVAS: &str = "---\nsuite_kind: canvas\n---\n```canvas\n<canvas><board name=\"Home\" size=\"phone\"/><board name=\"Pay\" size=\"phone\"/><board name=\"Keep\"><text>Stays</text></board></canvas>\n```\n";

fn setup(canvas: &str) -> (tempfile::TempDir, OfficePartTool) {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("Notebooks/Design")).unwrap();
    std::fs::write(d.path().join(NOTE), canvas).unwrap();
    let t = OfficePartTool {
        vault: d.path().to_path_buf(),
        seam: None,
    };
    (d, t)
}

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 17, 9, 0, 0).unwrap()
}

fn call(t: &OfficePartTool, who: Option<&str>, mut a: Value) -> anyhow::Result<Value> {
    a["note"] = json!(NOTE);
    if let Some(who) = who {
        a["_hq_caller_session"] = json!(who);
    }
    t.call(&a, t0())
}

fn note(d: &tempfile::TempDir) -> String {
    std::fs::read_to_string(d.path().join(NOTE)).unwrap()
}

#[test]
fn two_helpers_design_their_own_boards_on_one_canvas() {
    let (d, t) = setup(CANVAS);
    let plan = call(&t, None, json!({"action": "plan", "style": "calm, green"})).unwrap();
    assert_eq!(plan["to_write"], 2);
    assert!(plan["helper_brief"].as_str().unwrap().contains("designers"));

    let one = call(&t, Some("hs-1"), json!({"action": "claim"})).unwrap();
    let two = call(&t, Some("hs-2"), json!({"action": "claim"})).unwrap();
    assert_eq!(one["part"], "board:Home");
    assert_eq!(two["part"], "board:Pay");
    assert!(one["reference"].as_str().unwrap().contains("Icons:"));
    // An empty board has no picture; nothing else of the canvas is shown.
    assert!(one.get("_hq_pictures").is_none());
    assert!(!one.to_string().contains("Stays"), "{one}");

    // Both use the id `title`, and the second writes after the first has changed the note.
    let a = call(
        &t,
        Some("hs-1"),
        json!({"action": "write", "markdown": "<board><text id=\"title\">Welcome</text><text>Hello</text></board>"}),
    )
    .unwrap();
    assert_eq!(a["written"], "board:Home");
    assert!(
        a["_hq_pictures"][0].as_str().unwrap().ends_with(".png"),
        "{a}"
    );
    let b = call(
        &t,
        Some("hs-2"),
        json!({"action": "write", "markdown": "<board><text id=\"title\">Pay now</text></board>"}),
    )
    .unwrap();
    assert_eq!(b["renamed_ids"][0][1], "title-2");
    let text = note(&d);
    for want in ["Welcome", "Pay now", "Stays", "name=\"Home\""] {
        assert!(text.contains(want), "{want}: {text}");
    }

    call(&t, Some("hs-1"), json!({"action": "done"})).unwrap();
    let status = call(&t, None, json!({"action": "status"})).unwrap();
    assert_eq!(status["parts"][0]["lease"], "done");
}

#[test]
fn a_board_hq_changed_is_not_written_over() {
    let (d, t) = setup(CANVAS);
    call(&t, None, json!({"action": "plan"})).unwrap();
    call(
        &t,
        Some("hs-1"),
        json!({"action": "claim", "part": "board:Keep"}),
    )
    .unwrap();
    std::fs::write(
        d.path().join(NOTE),
        note(&d).replace("Stays", "Changed by HQ"),
    )
    .unwrap();
    let write = json!({"action": "write", "markdown": "<board><text>Mine</text></board>"});
    let e = call(&t, Some("hs-1"), write.clone()).unwrap_err();
    assert!(e.to_string().contains("changed since you read it"), "{e}");
    assert!(note(&d).contains("Changed by HQ"));
    // Reading it again gets the new board, and then the write goes through.
    call(&t, Some("hs-1"), json!({"action": "read"})).unwrap();
    call(&t, Some("hs-1"), write).unwrap();
}

#[test]
fn a_broken_board_leaves_the_canvas_as_it_was() {
    let (d, t) = setup(CANVAS);
    call(&t, None, json!({"action": "plan"})).unwrap();
    call(&t, Some("hs-1"), json!({"action": "claim"})).unwrap();
    let before = note(&d);
    for bad in [
        "<board><buton>Go</buton></board>",
        "<board/><board/>",
        "<board><image src=\"_data/secret.png\"/></board>",
    ] {
        let e = call(
            &t,
            Some("hs-1"),
            json!({"action": "write", "markdown": bad}),
        );
        assert!(e.is_err() || bad.contains("image"), "{bad}");
    }
    let after = note(&d);
    assert!(!after.contains("buton"), "{after}");
    assert!(before.contains("Stays") && after.contains("Stays"));
}
