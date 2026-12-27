use super::*;
use std::path::Path;

fn put(root: &Path, db: &Database, path: &str, text: &str) {
    let full = root.join(path);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(full, text).unwrap();
    db.with_conn(|c| hq_db::search::reconcile_path(c, root, path))
        .unwrap();
}

/// A made-up vault with an index built: a plan that failed, a private note and a hub.
fn vault_with_notes() -> (tempfile::TempDir, VaultClient, Database) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("_data")).unwrap();
    let vault = VaultClient::new(root.to_path_buf()).unwrap();
    let db = Database::open_memory().unwrap();
    put(
        root,
        &db,
        "Notebooks/Projects/Orchard/Irrigation-Plan.md",
        "# Irrigation plan\n\nStatus: running (2026-03-01)\n\n## Pumps\n\nThe solar pump fills the tank each morning.\n\nDecision (Robin, 2026-03-02): use the solar pump.\nOpen (Robin): which tank size for the pump?\n",
    );
    put(
        root,
        &db,
        "Notebooks/Projects/Orchard/Review.md",
        "# Review\n\nResult of [[Irrigation-Plan]]: stopped, the tank leaked (2026-04-10)\n",
    );
    put(
        root,
        &db,
        "Notebooks/Projects/Orchard/Pump-Money.md",
        "---\naudience: private\n---\n# Pump money\n\nThe solar pump cost more than planned.\n\nDecision (Robin, 2026-03-03): pay for the pump from savings.\n",
    );
    put(
        root,
        &db,
        "Notebooks/Projects/Orchard/00-Orchard-Hub.md",
        "---\ntags: [hub]\n---\n# Orchard hub\n\nStatus: planting (2026-03-05)\n",
    );
    let index = SectionIndex::of_vault(root);
    db.with_conn(|c| index.build(c, 100)).unwrap();
    (dir, vault, db)
}

fn ask(about: &str) -> Ask {
    Ask {
        about: about.to_string(),
        ..Ask::default()
    }
}

#[test]
fn a_brief_says_where_a_plan_stands_and_what_was_decided() {
    let (_dir, vault, db) = vault_with_notes();
    let brief = build(&vault, &db, &ask("solar pump tank"), Utc::now()).unwrap();
    let order: Vec<&String> = brief["parts"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p.as_object().unwrap().keys())
        .collect();
    assert_eq!(
        order,
        ["stands", "decisions", "changed", "open", "sections"]
    );
    let stands = part(&brief, "stands").to_string();
    assert!(stands.contains("stopped, the tank leaked"), "{stands}");
    assert!(
        part(&brief, "decisions")
            .to_string()
            .contains("use the solar pump")
    );
    assert!(part(&brief, "open").to_string().contains("which tank size"));
    assert_eq!(brief["match"][0]["match"], "strong");
    assert!(brief["receipt"].as_str().unwrap().starts_with("br-"));
}

#[test]
fn each_part_of_a_question_says_how_well_it_was_matched() {
    let (_dir, vault, db) = vault_with_notes();
    let brief = build(
        &vault,
        &db,
        &ask("Which pump fills the tank? Who keeps the bees?"),
        Utc::now(),
    )
    .unwrap();
    assert_eq!(brief["match"][0]["match"], "strong");
    assert_eq!(brief["match"][1]["match"], "none");
}

#[test]
fn an_outside_caller_is_told_nothing_a_private_note_says() {
    let (_dir, vault, db) = vault_with_notes();
    let outside = Ask {
        outside: true,
        ..ask("solar pump")
    };
    let brief = build(&vault, &db, &outside, Utc::now()).unwrap();
    let text = brief.to_string();
    assert!(!text.contains("Pump-Money"), "{text}");
    assert!(!text.contains("savings"), "{text}");
    assert_eq!(brief["held_back"]["private"], 1);

    let own = build(&vault, &db, &ask("solar pump"), Utc::now()).unwrap();
    assert!(own.to_string().contains("savings"));
}

#[test]
fn a_brief_stays_near_its_budget() {
    let (dir, vault, db) = vault_with_notes();
    let filler = "The solar pump and the tank need care. ".repeat(100);
    for n in 0..8 {
        put(
            dir.path(),
            &db,
            &format!("Notebooks/Projects/Orchard/Log-{n}.md"),
            &format!("# Log {n}\n\n{filler}\n"),
        );
    }
    let index = SectionIndex::of_vault(dir.path());
    db.with_conn(|c| index.build(c, 100)).unwrap();
    let small = Ask {
        budget: Some(MIN_BUDGET),
        ..ask("solar pump tank")
    };
    let brief = build(&vault, &db, &small, Utc::now()).unwrap();
    let length = brief.to_string().chars().count();
    assert!(length <= MIN_BUDGET + OVERHEAD, "{length}");
}

#[test]
fn a_receipt_tells_which_sources_moved() {
    let (dir, vault, db) = vault_with_notes();
    let brief = build(&vault, &db, &ask("solar pump tank"), Utc::now()).unwrap();
    let id = brief["receipt"].as_str().unwrap();
    let before = check(&vault, &db, id, false).unwrap();
    assert_eq!(before["changed"].as_array().unwrap().len(), 0);
    assert_eq!(before["unchanged"], before["sources"]);

    put(
        dir.path(),
        &db,
        "Notebooks/Projects/Orchard/Irrigation-Plan.md",
        "# Irrigation plan\n\nStatus: dropped (2026-05-01)\n",
    );
    let after = check(&vault, &db, id, false).unwrap();
    assert_eq!(
        after["changed"][0]["path"],
        "Notebooks/Projects/Orchard/Irrigation-Plan.md"
    );
    assert!(check(&vault, &db, "br-unknown", false).is_err());
}

#[test]
fn a_hub_is_shown_with_what_is_true_of_its_area_and_the_note_is_left_alone() {
    let (dir, vault, db) = vault_with_notes();
    let hub = "Notebooks/Projects/Orchard/00-Orchard-Hub.md";
    let before = std::fs::read_to_string(dir.path().join(hub)).unwrap();
    let top = hub_top(&vault, &db, hub, false, Utc::now())
        .unwrap()
        .unwrap();
    assert_eq!(top["status"]["text"], "planting");
    assert_eq!(top["status"]["date"], "2026-03-05");
    assert!(top["open"].to_string().contains("which tank size"));
    assert_eq!(
        std::fs::read_to_string(dir.path().join(hub)).unwrap(),
        before
    );
    let plan = "Notebooks/Projects/Orchard/Irrigation-Plan.md";
    assert!(
        hub_top(&vault, &db, plan, false, Utc::now())
            .unwrap()
            .is_none()
    );
}
