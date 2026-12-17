use super::*;
use chrono::TimeZone;

const NOTE: &str = "---\nsuite_kind: doc\n---\n# Plan\n\nOpening.\n\n## Budget\n\n_drafting_\n\n## Risks\n\n_drafting_\n\n## Next steps\n\n_drafting_\n";

fn setup() -> (tempfile::TempDir, OfficePartTool) {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("Notebooks")).unwrap();
    std::fs::write(d.path().join("Notebooks/n.md"), NOTE).unwrap();
    let t = OfficePartTool {
        vault: d.path().to_path_buf(),
        seam: None,
    };
    (d, t)
}

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 17, 9, 0, 0).unwrap()
}

fn hq(t: &OfficePartTool, mut a: Value, now: DateTime<Utc>) -> Result<Value> {
    a["note"] = json!("Notebooks/n.md");
    t.call(&a, now)
}

fn helper(t: &OfficePartTool, who: &str, mut a: Value, now: DateTime<Utc>) -> Result<Value> {
    a["note"] = json!("Notebooks/n.md");
    a[CALLER_SESSION_ARG] = json!(who);
    t.call(&a, now)
}

fn text(d: &tempfile::TempDir) -> String {
    std::fs::read_to_string(d.path().join("Notebooks/n.md")).unwrap()
}

#[test]
fn a_helper_cannot_touch_a_note_hq_did_not_open() {
    let (_d, t) = setup();
    let e = helper(&t, "hs-1", json!({"action": "claim"}), t0()).unwrap_err();
    assert!(e.to_string().contains("not open for helpers"), "{e}");
}

#[test]
fn hq_only_actions_are_refused_to_a_helper_and_helper_actions_to_hq() {
    let (_d, t) = setup();
    hq(&t, json!({"action": "plan", "style": "plain"}), t0()).unwrap();
    for a in ["plan", "assign", "status", "release", "close"] {
        let e = helper(
            &t,
            "hs-1",
            json!({"action": a, "part": "intro", "session": "x"}),
            t0(),
        )
        .unwrap_err();
        assert!(e.to_string().contains("is for HQ"), "{a}: {e}");
    }
    let e = hq(&t, json!({"action": "claim"}), t0()).unwrap_err();
    assert!(e.to_string().contains("is for a helper"), "{e}");
}

#[test]
fn plan_hands_back_a_short_brief_and_counts_what_is_left_to_write() {
    let (_d, t) = setup();
    let out = hq(
        &t,
        json!({"action": "plan", "style": "Warm, for a school board. Green."}),
        t0(),
    )
    .unwrap();
    assert_eq!(out["to_write"], 3);
    let brief = out["helper_brief"].as_str().unwrap();
    assert!(
        brief.contains("Notebooks/n.md") && brief.split_whitespace().count() < 90,
        "{brief}"
    );
    let long = "x".repeat(MAX_STYLE_CHARS + 1);
    assert!(hq(&t, json!({"action": "plan", "style": long}), t0()).is_err());
}

#[test]
fn three_helpers_claim_three_different_parts_and_a_fourth_finds_nothing() {
    let (d, t) = setup();
    hq(&t, json!({"action": "plan", "style": "plain"}), t0()).unwrap();
    let mut got = Vec::new();
    for who in ["hs-1", "hs-2", "hs-3"] {
        let c = helper(&t, who, json!({"action": "claim"}), t0()).unwrap();
        assert_eq!(c["style"], "plain");
        assert!(c["markdown"].as_str().unwrap().starts_with("## "));
        got.push(c["part"].as_str().unwrap().to_string());
    }
    got.sort();
    assert_eq!(
        got,
        vec!["section:Budget", "section:Next steps", "section:Risks"]
    );
    let e = helper(&t, "hs-4", json!({"action": "claim"}), t0()).unwrap_err();
    assert!(e.to_string().contains("no part is left"), "{e}");
    assert_eq!(text(&d), NOTE, "claiming writes nothing");
}

#[test]
fn a_helper_holds_one_part_at_a_time_and_cannot_take_a_held_part() {
    let (_d, t) = setup();
    hq(&t, json!({"action": "plan"}), t0()).unwrap();
    helper(
        &t,
        "hs-1",
        json!({"action": "claim", "part": "section:Budget"}),
        t0(),
    )
    .unwrap();
    let e = helper(&t, "hs-1", json!({"action": "claim"}), t0()).unwrap_err();
    assert!(
        e.to_string().contains("you already hold `section:Budget`"),
        "{e}"
    );
    let e = helper(
        &t,
        "hs-2",
        json!({"action": "claim", "part": "section:Budget"}),
        t0(),
    )
    .unwrap_err();
    assert!(
        e.to_string().contains("being written by another helper"),
        "{e}"
    );
}

#[test]
fn a_helper_writes_its_part_then_finishes_and_the_rest_of_the_note_is_untouched() {
    let (d, t) = setup();
    hq(&t, json!({"action": "plan"}), t0()).unwrap();
    helper(
        &t,
        "hs-1",
        json!({"action": "claim", "part": "section:Risks"}),
        t0(),
    )
    .unwrap();
    helper(
        &t,
        "hs-1",
        json!({"action": "write", "markdown": "Prices may rise."}),
        t0(),
    )
    .unwrap();
    // A second write goes through too: the helper's own last write is the new base.
    helper(
        &t,
        "hs-1",
        json!({"action": "write", "markdown": "Prices may rise by 10%."}),
        t0(),
    )
    .unwrap();
    let done = helper(&t, "hs-1", json!({"action": "done"}), t0()).unwrap();
    assert_eq!(done["parts_left_to_claim"], 2);
    let s = text(&d);
    assert!(s.contains("## Risks\n\nPrices may rise by 10%."), "{s}");
    assert!(s.contains("## Budget\n\n_drafting_"));
    let e = helper(
        &t,
        "hs-1",
        json!({"action": "write", "markdown": "late"}),
        t0(),
    )
    .unwrap_err();
    assert!(e.to_string().contains("hold no part"), "{e}");
}

#[test]
fn if_hq_edits_the_part_meanwhile_the_helpers_write_is_refused_and_nothing_is_lost() {
    let (d, t) = setup();
    hq(&t, json!({"action": "plan"}), t0()).unwrap();
    helper(
        &t,
        "hs-1",
        json!({"action": "claim", "part": "section:Budget"}),
        t0(),
    )
    .unwrap();
    // HQ writes the same part with office_edit's replace_part.
    let doc = hq_suite_md::Document::parse(&text(&d));
    let part = hq_suite_adapter::parts::parts_of(&doc);
    let b = part.iter().find(|p| p.key == "section:Budget").unwrap();
    let h = hq_suite_adapter::parts::hash_of(&doc, b);
    edit::run(
        d.path(),
        &json!({"action": "replace_part", "note": "Notebooks/n.md", "part": "section:Budget", "hash": h, "markdown": "HQ wrote this."}),
        Gate::Agent,
    )
    .unwrap();
    let e = helper(
        &t,
        "hs-1",
        json!({"action": "write", "markdown": "Helper wrote this."}),
        t0(),
    )
    .unwrap_err();
    assert!(e.to_string().contains("changed since you read it"), "{e}");
    assert!(text(&d).contains("HQ wrote this.") && !text(&d).contains("Helper wrote"));
    // Reading again takes the new base, and then the helper can write.
    let r = helper(&t, "hs-1", json!({"action": "read"}), t0()).unwrap();
    assert!(r["markdown"].as_str().unwrap().contains("HQ wrote this."));
    helper(
        &t,
        "hs-1",
        json!({"action": "write", "markdown": "HQ wrote this.\n\nAnd the helper added a line."}),
        t0(),
    )
    .unwrap();
}

#[test]
fn a_lease_runs_out_so_a_dead_helper_never_blocks_the_note() {
    let (_d, t) = setup();
    hq(&t, json!({"action": "plan"}), t0()).unwrap();
    helper(
        &t,
        "hs-1",
        json!({"action": "claim", "part": "section:Budget"}),
        t0(),
    )
    .unwrap();
    let later = t0() + Duration::minutes(LEASE_MINUTES + 1);
    let c = helper(
        &t,
        "hs-2",
        json!({"action": "claim", "part": "section:Budget"}),
        later,
    )
    .unwrap();
    assert_eq!(c["part"], "section:Budget");
    let e = helper(
        &t,
        "hs-1",
        json!({"action": "write", "markdown": "late"}),
        later,
    )
    .unwrap_err();
    assert!(e.to_string().contains("hold no part"), "{e}");
}

#[test]
fn every_call_renews_the_lease() {
    let (_d, t) = setup();
    hq(&t, json!({"action": "plan"}), t0()).unwrap();
    helper(
        &t,
        "hs-1",
        json!({"action": "claim", "part": "section:Budget"}),
        t0(),
    )
    .unwrap();
    let t1 = t0() + Duration::minutes(25);
    helper(&t, "hs-1", json!({"action": "read"}), t1).unwrap();
    let t2 = t1 + Duration::minutes(25);
    helper(&t, "hs-1", json!({"action": "write", "markdown": "ok"}), t2).unwrap();
}

#[test]
fn hq_sees_who_holds_what_and_can_reassign_or_release() {
    let (_d, t) = setup();
    hq(&t, json!({"action": "plan", "style": "plain"}), t0()).unwrap();
    hq(
        &t,
        json!({"action": "assign", "part": "section:Risks", "session": "hs-9"}),
        t0(),
    )
    .unwrap();
    let s = hq(&t, json!({"action": "status"}), t0()).unwrap();
    let risks = s["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == "section:Risks")
        .unwrap();
    assert_eq!(
        (risks["lease"].as_str(), risks["holder"].as_str()),
        (Some("leased"), Some("hs-9"))
    );
    // The assigned session can read its part without claiming.
    let r = helper(&t, "hs-9", json!({"action": "read"}), t0()).unwrap();
    assert_eq!(r["part"], "section:Risks");
    hq(
        &t,
        json!({"action": "release", "part": "section:Risks"}),
        t0(),
    )
    .unwrap();
    let s = hq(&t, json!({"action": "status"}), t0()).unwrap();
    let risks = s["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == "section:Risks")
        .unwrap();
    assert_eq!(risks["lease"], "open");
}

#[test]
fn closing_a_plan_shuts_the_note_to_helpers_again() {
    let (_d, t) = setup();
    hq(&t, json!({"action": "plan"}), t0()).unwrap();
    hq(&t, json!({"action": "close"}), t0()).unwrap();
    assert!(helper(&t, "hs-1", json!({"action": "claim"}), t0()).is_err());
}

#[test]
fn a_helper_cannot_open_a_private_folder_through_a_plan() {
    let (d, t) = setup();
    std::fs::create_dir_all(d.path().join("_data")).unwrap();
    std::fs::write(d.path().join("_data/x.md"), NOTE).unwrap();
    let e = t
        .call(&json!({"action": "plan", "note": "_data/x.md"}), t0())
        .unwrap_err();
    assert!(e.to_string().contains("private"), "{e}");
}

struct FakeSource(Vec<u8>);

impl hq_tool_api::office::PictureSource for FakeSource {
    fn fetch(&self, session: &str, file: &str) -> Result<(String, Vec<u8>)> {
        if file.contains("..") {
            bail!("outside the helper's folder");
        }
        assert_eq!(session, "hs-1");
        Ok(("image/png".into(), self.0.clone()))
    }
}

fn png_bytes() -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    image_png(&mut buf);
    buf.into_inner()
}

fn image_png(buf: &mut std::io::Cursor<Vec<u8>>) {
    // A 2x2 PNG written by hand would be brittle; the adapter's own decoder accepts this one.
    use std::io::Write;
    buf.write_all(&[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8,
        0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ])
    .unwrap();
}

const WITH_SLOT: &str = "---\nsuite_kind: doc\n---\n# Plan\n\n## Market\n\n![Women sorting matooke at a stall](Assets/market.png)\n\n_drafting_\n\n## Team\n\n![Two people at a desk](Assets/team.png)\n\n_drafting_\n";

#[test]
fn a_helper_delivers_a_picture_for_its_own_slot_only_and_only_when_a_source_is_linked() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("Notebooks")).unwrap();
    std::fs::write(d.path().join("Notebooks/n.md"), WITH_SLOT).unwrap();
    let t = OfficePartTool {
        vault: d.path().to_path_buf(),
        seam: None,
    };
    hq(&t, json!({"action": "plan"}), t0()).unwrap();
    let c = helper(
        &t,
        "hs-1",
        json!({"action": "claim", "part": "section:Market"}),
        t0(),
    )
    .unwrap();
    let needed = c["pictures_needed"].as_array().unwrap();
    assert_eq!(needed.len(), 1);
    assert_eq!(needed[0]["slot"], "Assets/market.png");
    assert_eq!(
        needed[0]["what_it_shows"],
        "Women sorting matooke at a stall"
    );
    assert!(c["next"].as_str().unwrap().contains("picture"));

    // No link to a host yet: a clear refusal, nothing written.
    hq_tool_api::office::set_picture_source(None);
    let e = helper(
        &t,
        "hs-1",
        json!({"action": "picture", "slot": "Assets/market.png", "file": "m.png"}),
        t0(),
    )
    .unwrap_err();
    assert!(
        e.to_string().contains("no link to the helper's computer"),
        "{e}"
    );

    hq_tool_api::office::set_picture_source(Some(std::sync::Arc::new(FakeSource(png_bytes()))));
    // Another part's picture is not this helper's to fill.
    let e = helper(
        &t,
        "hs-1",
        json!({"action": "picture", "slot": "Assets/team.png", "file": "t.png"}),
        t0(),
    )
    .unwrap_err();
    assert!(
        e.to_string()
            .contains("not a picture still needed in your part"),
        "{e}"
    );
    // A path that leaves the helper's folder is the host's refusal, passed on.
    let e = helper(
        &t,
        "hs-1",
        json!({"action": "picture", "slot": "Assets/market.png", "file": "../m.png"}),
        t0(),
    )
    .unwrap_err();
    assert!(e.to_string().contains("outside"), "{e}");
    assert!(!d.path().join("Notebooks/Assets/market.png").exists());
    // The right picture lands.
    let ok = helper(
        &t,
        "hs-1",
        json!({"action": "picture", "slot": "Assets/market.png", "file": "m.png"}),
        t0(),
    )
    .unwrap();
    assert_eq!(ok["placed"], "Notebooks/Assets/market.png");
    assert!(d.path().join("Notebooks/Assets/market.png").is_file());
    hq_tool_api::office::set_picture_source(None);
}
