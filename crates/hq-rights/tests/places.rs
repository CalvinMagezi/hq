use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use hq_rights::{PLACES, Place, Reach};

fn readme() -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/data-rights/README.md"),
    )
    .unwrap()
}

#[test]
fn every_place_has_words() {
    let mut keys = BTreeSet::new();
    for i in PLACES {
        assert!(!i.title.is_empty() && i.words.len() > 20, "{}", i.key);
        assert!(keys.insert(i.key), "duplicate key {}", i.key);
        assert_eq!(i.place.key(), i.key);
        assert!(i.key.chars().all(|c| c.is_ascii_lowercase() || c == '_'));
        for text in [i.title, i.words] {
            assert!(!text.contains('\u{2014}'), "em-dash in {}", i.key);
        }
    }
    // Rows and variants line up one to one (also enforced at compile time).
    assert_eq!(PLACES.len(), Place::ALL.len());
    for (p, row) in Place::ALL.iter().zip(PLACES) {
        assert_eq!(row.place, *p);
        assert_eq!(p.info().key, row.key);
    }
}

#[test]
fn every_place_is_documented_and_every_row_names_a_place() {
    let doc = readme();
    let rows: BTreeSet<String> = doc
        .lines()
        .filter(|l| l.starts_with("| `"))
        .filter_map(|l| l.split('`').nth(1).map(str::to_owned))
        .collect();
    let keys: BTreeSet<String> = PLACES.iter().map(|i| i.key.to_owned()).collect();
    assert_eq!(rows, keys);
}

#[test]
fn the_documented_reach_matches_the_code() {
    let doc = readme();
    for i in PLACES {
        let row = doc
            .lines()
            .find(|l| l.starts_with(&format!("| `{}`", i.key)))
            .unwrap();
        let word = if i.reach == Reach::Counted {
            "counted"
        } else {
            "not seen"
        };
        assert!(row.contains(&format!("| {word} |")), "{}", i.key);
    }
}
