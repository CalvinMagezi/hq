use super::*;

/// A made-up vault: one note the owner typed, one an agent wrote and one marked private.
fn vault() -> (tempfile::TempDir, hq_db::Database) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("_data")).unwrap();
    std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
    let db = hq_db::Database::open_memory().unwrap();
    for (rel, body) in [
        (
            "Notebooks/kiln.md",
            "# Kiln\n\n## Firing\n\nThe kiln is fired on Fridays with acacia wood.\n",
        ),
        (
            "Notebooks/kiln-loan.md",
            "---\naudience: private\n---\n# Kiln loan\n\nThe kiln wood money comes from Robin.\n",
        ),
    ] {
        std::fs::write(dir.path().join(rel), body).unwrap();
        db.with_conn(|c| hq_db::search::reconcile_path(c, dir.path(), rel))
            .unwrap();
    }
    let index = SectionIndex::of_vault(dir.path());
    db.with_conn(|c| index.build(c, 100)).unwrap();
    (dir, db)
}

fn lookup(dir: &Path, db: &hq_db::Database) -> VaultLookup {
    VaultLookup {
        budget: Duration::from_secs(60),
        ..VaultLookup::new(db.clone(), dir, None)
    }
}

#[tokio::test]
async fn a_matching_section_is_shown_once_and_a_private_one_never() {
    let (dir, db) = vault();
    let lookup = lookup(dir.path(), &db);
    let looked = lookup.look("kiln wood", None).await.unwrap();
    assert!(looked.block.contains("acacia"), "{}", looked.block);
    assert!(looked.block.contains("Notebooks/kiln.md lines"));
    assert!(!looked.block.contains("Robin"), "{}", looked.block);
    // Nobody is recorded as having written it, so it is not taken as the owner's words.
    assert!(looked.untrusted);
    assert!(lookup.look("kiln wood", None).await.is_none());
}

#[tokio::test]
async fn a_message_that_matches_nothing_well_adds_nothing() {
    let (dir, db) = vault();
    let lookup = lookup(dir.path(), &db);
    for message in ["thanks", "what did the bees do about the orchard fence"] {
        assert!(lookup.look(message, None).await.is_none(), "{message}");
    }
}
