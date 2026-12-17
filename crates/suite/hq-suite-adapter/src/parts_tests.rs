use super::*;
use crate::edit::{Gate, run};

fn doc_note() -> &'static str {
    "---\nsuite_kind: doc\n---\n# Plan\n\nOpening words.\n\n## Budget\n\n_drafting_\n\n## Risks\n\nOne risk.\n\n### Detail\n\nMore.\n\n## Next steps\n\n_drafting_\n"
}

fn deck_note() -> &'static str {
    "---\nsuite_kind: slides\n---\n# Deck\n\n## Why now\n\n- one\n- two\n\n## Ask\n\n_drafting_\n"
}

fn sheet_note() -> &'static str {
    "---\nsuite_kind: sheet\n---\n# Stock\n\n```sheet name=Stock types=\"text,int\"\n| item | qty |\n|---|---|\n| Sugar | 4 |\n```\n\n```sheet name=Prices types=\"text,int\"\n| item | ugx |\n|---|---|\n| Sugar | 4200 |\n```\n"
}

fn vault(note: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("Notebooks")).unwrap();
    std::fs::write(d.path().join("Notebooks/n.md"), note).unwrap();
    d
}

fn call(d: &tempfile::TempDir, mut args: Value) -> Result<Value> {
    args["note"] = json!("Notebooks/n.md");
    run(d.path(), &args, Gate::Agent)
}

fn text(d: &tempfile::TempDir) -> String {
    std::fs::read_to_string(d.path().join("Notebooks/n.md")).unwrap()
}

fn hash_of_key(listing: &Value, key: &str) -> String {
    listing["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == key)
        .unwrap_or_else(|| panic!("no part {key} in {listing}"))["hash"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn a_document_is_listed_as_an_intro_and_its_sections_with_their_state() {
    let d = vault(doc_note());
    let l = call(&d, json!({"action": "parts"})).unwrap();
    let rows: Vec<(&str, &str)> = l["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["key"].as_str().unwrap(), p["state"].as_str().unwrap()))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("intro", "filled"),
            ("section:Budget", "drafting"),
            ("section:Risks", "filled"),
            ("section:Next steps", "drafting"),
        ]
    );
}

#[test]
fn a_deck_is_listed_by_card_and_a_sheet_by_sheet_name() {
    let d = vault(deck_note());
    let l = call(&d, json!({"action": "parts"})).unwrap();
    let keys: Vec<&str> = l["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, vec!["card:Why now", "card:Ask"]);

    let d = vault(sheet_note());
    let l = call(&d, json!({"action": "parts"})).unwrap();
    let keys: Vec<&str> = l["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, vec!["sheet:Stock", "sheet:Prices"]);
}

#[test]
fn two_writers_fill_different_sections_even_after_the_blocks_between_them_moved() {
    let d = vault(doc_note());
    // Both read the listing first, like two helpers started together.
    let l = call(&d, json!({"action": "parts"})).unwrap();
    let (hb, hn) = (
        hash_of_key(&l, "section:Budget"),
        hash_of_key(&l, "section:Next steps"),
    );
    // The first writes a long section: more blocks, so every later block index moves.
    call(
        &d,
        json!({"action": "replace_part", "part": "section:Budget", "hash": hb,
               "markdown": "Rent is the biggest line.\n\n| line | ugx |\n|---|---|\n| Rent | 900000 |\n\nTotals follow."}),
    )
    .unwrap();
    // The second still holds its old listing and writes the later section: it must land.
    let done = call(
        &d,
        json!({"action": "replace_part", "part": "section:Next steps", "hash": hn,
               "markdown": "Sign the lease."}),
    )
    .unwrap();
    assert_eq!(done["changed"], true, "{done}");
    let t = text(&d);
    assert!(t.contains("Rent is the biggest line."));
    assert!(t.contains("## Next steps\n\nSign the lease."));
    assert!(!t.contains("_drafting_"));
}

#[test]
fn a_part_changed_since_it_was_read_is_refused_and_nothing_is_written() {
    let d = vault(doc_note());
    let l = call(&d, json!({"action": "parts"})).unwrap();
    let h = hash_of_key(&l, "section:Risks");
    call(
        &d,
        json!({"action": "replace_part", "part": "section:Risks", "hash": h, "markdown": "First writer."}),
    )
    .unwrap();
    let before = text(&d);
    let e = call(
        &d,
        json!({"action": "replace_part", "part": "section:Risks", "hash": h, "markdown": "Second writer."}),
    )
    .unwrap_err();
    assert!(e.to_string().contains("changed since you read it"), "{e}");
    assert_eq!(text(&d), before);
}

#[test]
fn text_that_would_start_another_part_or_leave_the_part_is_refused() {
    let d = vault(doc_note());
    let l = call(&d, json!({"action": "parts"})).unwrap();
    let h = hash_of_key(&l, "section:Budget");
    let before = text(&d);
    let e = call(
        &d,
        json!({"action": "replace_part", "part": "section:Budget", "hash": h,
               "markdown": "Fine.\n\n## Sneaky new section\n\nText."}),
    )
    .unwrap_err();
    assert!(e.to_string().contains("change the note's parts"), "{e}");
    assert_eq!(text(&d), before);
    let e = call(
        &d,
        json!({"action": "replace_part", "part": "section:Nope", "hash": "x", "markdown": "a"}),
    )
    .unwrap_err();
    assert!(
        e.to_string()
            .contains("the parts are: intro, section:Budget"),
        "{e}"
    );
}

#[test]
fn a_part_is_read_with_its_heading_and_a_card_keeps_its_title_when_written() {
    let d = vault(deck_note());
    let r = call(&d, json!({"action": "part", "part": "card:Ask"})).unwrap();
    assert_eq!(r["state"], "drafting");
    assert!(r["markdown"].as_str().unwrap().starts_with("## Ask"));
    let h = r["hash"].as_str().unwrap();
    call(
        &d,
        json!({"action": "replace_part", "part": "card:Ask", "hash": h,
               "markdown": "- Approve the pilot\n- Name an owner\n\n<!-- notes: say it plainly -->"}),
    )
    .unwrap();
    let t = text(&d);
    assert!(t.contains("## Ask\n\n- Approve the pilot"), "{t}");
    assert!(t.contains("<!-- notes: say it plainly -->"));
    assert!(
        t.contains("## Why now\n\n- one"),
        "the other card is untouched"
    );
}

#[test]
fn a_sheet_part_is_replaced_whole_and_must_keep_its_name() {
    let d = vault(sheet_note());
    let l = call(&d, json!({"action": "parts"})).unwrap();
    let h = hash_of_key(&l, "sheet:Prices");
    let bad = call(
        &d,
        json!({"action": "replace_part", "part": "sheet:Prices", "hash": h,
               "markdown": "```sheet name=Other types=\"text,int\"\n| item | ugx |\n|---|---|\n| Salt | 100 |\n```"}),
    )
    .unwrap_err();
    assert!(bad.to_string().contains("change the note's parts"), "{bad}");
    call(
        &d,
        json!({"action": "replace_part", "part": "sheet:Prices", "hash": h,
               "markdown": "```sheet name=Prices types=\"text,int\"\n| item | ugx |\n|---|---|\n| Salt | 100 |\n```"}),
    )
    .unwrap();
    let t = text(&d);
    assert!(t.contains("| Salt | 100 |") && t.contains("| Sugar | 4 |"));
}

#[test]
fn the_intro_can_be_written_and_an_empty_one_filled() {
    let d = vault("---\nsuite_kind: doc\n---\n# Plan\n\n## Budget\n\nText.\n");
    let l = call(&d, json!({"action": "parts"})).unwrap();
    assert_eq!(l["parts"][0]["state"], "empty");
    let h = hash_of_key(&l, "intro");
    call(
        &d,
        json!({"action": "replace_part", "part": "intro", "hash": h, "markdown": "What this is for."}),
    )
    .unwrap();
    let t = text(&d);
    assert!(
        t.contains("# Plan\n\nWhat this is for.\n\n## Budget"),
        "{t}"
    );
}

#[test]
fn two_sections_with_one_title_get_distinct_keys() {
    let d = vault("---\nsuite_kind: doc\n---\n## Notes\n\na\n\n## Notes\n\nb\n");
    let l = call(&d, json!({"action": "parts"})).unwrap();
    let keys: Vec<&str> = l["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, vec!["intro", "section:Notes", "section:Notes (2)"]);
}
