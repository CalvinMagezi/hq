use super::*;
use crate::skill_batch::{CARD_CHARS, SKILL_FILE, TOOL};
use hq_tool_api::registry::HqTool;

fn skill(dir: &Path, name: &str, body: &str) {
    let folder = dir.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(SKILL_FILE), text(body)).unwrap();
}

fn text(body: &str) -> String {
    format!("---\ndescription: \"d\"\n---\n{body}\n")
}

fn read(dir: &Path, path: &str) -> String {
    std::fs::read_to_string(dir.join(path)).unwrap()
}

fn tool(dir: &Path) -> SkillManageTool {
    SkillManageTool::new(dir.to_path_buf(), false)
}

fn batch(changes: Value) -> Value {
    json!({"action": "batch", "changes": changes})
}

#[tokio::test]
async fn one_call_makes_every_change_and_each_can_be_brought_back() {
    let dir = tempfile::tempdir().unwrap();
    skill(dir.path(), "old-one", "Old one");
    std::fs::write(dir.path().join("old-one/SUMMARY.md"), "Short").unwrap();
    skill(dir.path(), "fix-me", "Before");

    let args = batch(json!([
        {"action": "delete", "name": "old-one"},
        {"action": "write_file", "name": "fix-me", "content": text("After")},
        {"action": "create", "name": "fresh", "content": text("Fresh")},
    ]));
    assert_eq!(tool(dir.path()).cannot_run_now(&args).await, None);
    let said = tool(dir.path()).execute(args).await.unwrap();
    assert_eq!(said["ok"], true, "{said}");

    assert!(!dir.path().join("old-one/SKILL.md").exists());
    assert!(!dir.path().join("old-one/SUMMARY.md").exists());
    assert!(read(dir.path(), "fix-me/SKILL.md").contains("After"));
    assert!(read(dir.path(), "fresh/SKILL.md").contains("Fresh"));

    let back = batch(json!([
        {"action": "revert", "name": "old-one"},
        {"action": "revert", "name": "fix-me"},
    ]));
    tool(dir.path()).execute(back).await.unwrap();
    assert!(read(dir.path(), "old-one/SKILL.md").contains("Old one"));
    assert_eq!(read(dir.path(), "old-one/SUMMARY.md"), "Short");
    assert!(read(dir.path(), "fix-me/SKILL.md").contains("Before"));
}

#[tokio::test]
async fn a_list_that_would_fail_part_way_is_never_asked_about() {
    let dir = tempfile::tempdir().unwrap();
    skill(dir.path(), "here", "Here");
    let args = batch(json!([
        {"action": "delete", "name": "here"},
        {"action": "delete", "name": "not-here"},
    ]));
    let why = tool(dir.path()).cannot_run_now(&args).await.unwrap();
    assert!(why.contains("not-here"), "{why}");
    let broken = batch(json!([
        {"action": "write_file", "name": "here",
         "content": "---\ndescription: \"x\"\nautoLoad: true\n---\nNever fires"},
    ]));
    assert!(tool(dir.path()).cannot_run_now(&broken).await.is_some());
    // The rehearsal ran on a copy.
    assert!(read(dir.path(), "here/SKILL.md").contains("Here"));
    assert!(!dir.path().join("here/archive").exists());
}

#[test]
fn nothing_rides_along_that_the_card_does_not_show() {
    let one = json!({"action": "delete", "name": "a"});
    for args in [
        json!({"action": "batch", "changes": [one], "content": "hidden"}),
        batch(json!([{"action": "delete", "name": "a", "also": "hidden"}])),
        batch(json!([{"action": "delete", "name": "a", "content": "hidden"}])),
        batch(json!([{"action": "batch", "name": "a"}])),
        batch(json!([{"action": "delete", "name": "../a"}])),
        batch(json!([one, one])),
        batch(json!([{"action": "write_file", "name": "a", "content": "x"}, one])),
        batch(json!([one, {"action": "write_file", "name": "a", "content": "x"}])),
        batch(json!([])),
    ] {
        assert!(parse(&args).is_err(), "{args}");
    }
    let two_files = batch(json!([
        {"action": "write_file", "name": "a", "content": "x"},
        {"action": "write_file", "name": "a", "file": "SUMMARY.md", "content": "y"},
    ]));
    assert_eq!(parse(&two_files).unwrap().len(), 2);
}

#[test]
fn the_card_names_every_skill_and_shows_every_new_text() {
    let long = "A rule. ".repeat(400);
    let args = batch(json!([
        {"action": "delete", "name": "first"},
        {"action": "delete", "name": "second"},
        {"action": "write_file", "name": "third", "content": long},
    ]));
    let card = crate::request_view::of(TOOL, &args);
    assert_eq!(card.does, "change 3 skills");
    assert_eq!(card.rows[0].label, "Remove (2)");
    assert_eq!(card.rows[0].value, "first\nsecond");
    assert_eq!(card.rows[1].label, "New text for third");
    assert_eq!(card.rows[1].value, long);
    assert_eq!(
        crate::approval_note::title_for(TOOL, &args).as_deref(),
        Some("HQ wants to change 3 skills")
    );
    assert_eq!(
        crate::request_view::headline(TOOL, &args).as_deref(),
        Some("change 3 skills")
    );
    assert_eq!(crate::request_view::card_limit(TOOL, &args), CARD_CHARS);
    assert_eq!(hq_core::losing::tool_verb(TOOL, &args), Some("delete"));
}
