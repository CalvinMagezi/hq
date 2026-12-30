use super::*;
use crate::search::reconcile_path;

struct Fixture {
    dir: tempfile::TempDir,
    main: crate::Database,
    index: Connection,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let main = crate::Database::open_memory().unwrap();
        let index = Connection::open_in_memory().unwrap();
        prepare(&index).unwrap();
        Self { dir, main, index }
    }

    fn save(&self, rel: &str, raw: &str) {
        let full = self.dir.path().join(rel);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, raw).unwrap();
        self.main
            .with_conn(|c| reconcile_path(c, self.dir.path(), rel))
            .unwrap();
    }

    fn sync(&self, limit: usize) -> Synced {
        self.main
            .with_conn(|c| sync(&self.index, c, self.dir.path(), limit))
            .unwrap()
    }
}

#[test]
fn a_question_is_answered_by_the_section_that_says_it() {
    let fx = Fixture::new();
    fx.save(
        "Notebooks/yard.md",
        "# Roof\n\nTiles.\n\n# Fence\n\nThe fence wire costs forty.\n",
    );
    fx.save(
        "Notebooks/other.md",
        "Nothing about it, though a fence is mentioned.\n",
    );
    fx.sync(100);
    let hits = search(&fx.index, "How much does the fence wire cost?", None, 5).unwrap();
    assert_eq!(hits[0].path, "Notebooks/yard.md");
    assert_eq!((hits[0].heading.as_str(), hits[0].start_line), ("Fence", 5));
    assert_eq!(hits.len(), 2, "any word may match");
    assert_eq!(strength(&hits), Strength::Strong);
    assert_eq!(
        strength(&search(&fx.index, "ferry timetable fence", None, 5).unwrap()),
        Strength::Weak
    );
    assert_eq!(
        strength(&search(&fx.index, "ferry timetable", None, 5).unwrap()),
        Strength::None
    );
}

#[test]
fn only_changed_notes_are_read_again_and_gone_ones_leave() {
    let fx = Fixture::new();
    fx.save("Notebooks/a.md", "alpha\n");
    fx.save("Notebooks/b.md", "beta\n");
    let first = fx.sync(1);
    assert_eq!((first.indexed, first.left), (1, 1));
    assert_eq!(fx.sync(100).indexed, 1);
    assert_eq!(fx.sync(100), Synced::default());

    fx.save("Notebooks/a.md", "gamma\n");
    std::fs::remove_file(fx.dir.path().join("Notebooks/b.md")).unwrap();
    fx.main
        .with_conn(|c| reconcile_path(c, fx.dir.path(), "Notebooks/b.md"))
        .unwrap();
    let again = fx.sync(100);
    assert_eq!((again.indexed, again.removed), (1, 1));
    assert!(search(&fx.index, "alpha beta", None, 5).unwrap().is_empty());
    assert_eq!(search(&fx.index, "gamma", None, 5).unwrap().len(), 1);
}

#[test]
fn the_index_sits_beside_the_database_under_a_name_backups_skip() {
    let path = path_beside(Path::new("/v/_data/vault.db"));
    assert_eq!(path, Path::new("/v/_data/vault.db-sections"));
}

#[test]
fn a_search_waits_for_the_first_build_and_then_follows_saves() {
    let fx = Fixture::new();
    fx.save("Notebooks/a.md", "heron\n");
    let index = SectionIndex::of_vault(fx.dir.path());
    std::fs::create_dir_all(fx.dir.path().join("_data")).unwrap();
    let ready = |main: &crate::Database| main.with_conn(|c| index.ready(c)).unwrap();
    assert!(ready(&fx.main).is_none(), "nothing built yet");
    let part = fx.main.with_conn(|c| index.build(c, 0)).unwrap();
    assert_eq!(part.left, 1);
    assert!(
        ready(&fx.main).is_none(),
        "a part-built index is not searched"
    );
    fx.main.with_conn(|c| index.build(c, 10)).unwrap();

    fx.save("Notebooks/b.md", "egret\n");
    let conn = ready(&fx.main).unwrap();
    assert_eq!(search(&conn, "egret", None, 5).unwrap().len(), 1);
    let hits = search(&conn, "heron egret", None, 5).unwrap();
    let found = fx
        .main
        .with_conn(|c| results(c, "heron egret", &hits, Vec::new(), 5))
        .unwrap();
    assert_eq!(found.len(), 2);
    assert!(found[0].relevance > found[1].relevance);
}

#[test]
fn meaning_finds_a_section_no_word_of_the_query_is_in() {
    let fx = Fixture::new();
    fx.save("Notebooks/pair.md", "# Pairing\n\nScan the code.\n");
    fx.save("Notebooks/bread.md", "# Bread\n\nFlour and yeast.\n");
    fx.sync(100);
    assert!(!covered(&fx.index, "fake").unwrap());
    for (id, text) in pending(&fx.index, "fake", 100).unwrap() {
        let v: [f32; 2] = if text.contains("Scan") {
            [3.0, 0.0]
        } else {
            [0.0, 2.0]
        };
        store(&fx.index, id, "fake", &v).unwrap();
    }
    assert!(covered(&fx.index, "fake").unwrap());
    let hits = search(
        &fx.index,
        "connect my laptop",
        Some((&[1.0, 0.1], "fake")),
        5,
    )
    .unwrap();
    assert_eq!(hits[0].path, "Notebooks/pair.md");
    assert_eq!(strength(&hits), Strength::None, "found by meaning only");

    // A rewritten note loses its vectors with its sections.
    fx.save("Notebooks/pair.md", "# Pairing\n\nType the six digits.\n");
    fx.sync(100);
    assert_eq!(pending(&fx.index, "fake", 100).unwrap().len(), 1);
}

#[test]
fn listed_questions_do_not_count_a_note_twice() {
    let fx = Fixture::new();
    fx.save(
        "Notebooks/says.md",
        "# Fence wire\n\nFence wire costs forty.\n",
    );
    fx.save(
        "Notebooks/lists.md",
        "---\nanswers:\n- What does the fence wire cost?\n---\nA long page about the yard, \
         its gate, its shed, its well and its path. A fence is mentioned, wire too, and one cost.\n",
    );
    fx.sync(100);
    let hits = search(&fx.index, "What does the fence wire cost?", None, 5).unwrap();
    assert_eq!(hits[0].path, "Notebooks/says.md");
    assert_eq!(hits.len(), 2);
}

#[test]
fn a_search_answers_while_something_else_is_writing_the_index() {
    let fx = Fixture::new();
    let index = SectionIndex::of_vault(fx.dir.path());
    std::fs::create_dir_all(fx.dir.path().join("_data")).unwrap();
    fx.save(
        "Notebooks/yard.md",
        "# Fence\n\nThe fence wire costs forty.\n",
    );
    fx.main.with_conn(|c| index.build(c, 100)).unwrap();
    // A save the index has not caught up with, while another writer holds it.
    fx.save("Notebooks/well.md", "# Well\n\nThe well is dry.\n");
    let writer = open(&path_beside(&fx.dir.path().join("_data").join("vault.db"))).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let answer = fx
        .main
        .with_conn(|c| index.answer(c, "fence wire", None, 5))
        .unwrap()
        .expect("the index is built");
    assert_eq!(answer.hits[0].path, "Notebooks/yard.md");
}
