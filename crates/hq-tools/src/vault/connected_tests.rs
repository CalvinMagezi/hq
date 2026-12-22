use std::fs;
use std::path::Path;

use hq_db::Database;
use hq_db::search::sync_index;
use serde_json::{Value, json};

use super::connected;

fn write(root: &Path, rel: &str, body: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

/// Old enough that the index is trusted for it, instead of the file being read again.
fn age(root: &Path, rel: &str) {
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    fs::File::options()
        .write(true)
        .open(root.join(rel))
        .unwrap()
        .set_modified(then)
        .unwrap();
}

fn vault() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let notes = [
        (
            "Notebooks/Plan.md",
            "---\naliases: [The big plan]\n---\n# Plan\nSee [[Budget]].\n",
        ),
        ("Notebooks/Budget.md", "# Budget\nNo links.\n"),
        (
            "Notebooks/a/By name.md",
            "[[Plan]] and [[Plan#Risks|risks]]\n",
        ),
        ("Notebooks/a/By alias.md", "as in [[the big plan]]\n"),
        ("Notebooks/a/By path.md", "[here](../Plan.md)\n"),
        ("Notebooks/a/In code.md", "`[[Plan]]`\n"),
        ("Notebooks/a/Unrelated.md", "[[Budget]] only\n"),
    ];
    for (rel, body) in notes {
        write(dir.path(), rel, body);
        age(dir.path(), rel);
    }
    dir
}

fn sources(out: &Value) -> Vec<(String, u64)> {
    out["backlinks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            (
                b["path"].as_str().unwrap().to_string(),
                b["line"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn the_index_answers_as_reading_every_note_does_and_sees_later_edits() {
    let dir = vault();
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| sync_index(c, &dir.path().join("Notebooks")))
        .unwrap();

    let walked = connected(dir.path(), None, "Plan").unwrap();
    let indexed = connected(dir.path(), Some(&db), "Plan").unwrap();
    assert_eq!(indexed["backlinks"], walked["backlinks"]);
    assert_eq!(
        sources(&indexed)
            .iter()
            .map(|(p, _)| p.as_str())
            .collect::<Vec<_>>(),
        [
            "Notebooks/a/By alias.md",
            "Notebooks/a/By name.md",
            "Notebooks/a/By name.md",
            "Notebooks/a/By path.md",
        ]
    );
    assert_eq!(indexed["links"], json!(["Notebooks/Budget.md"]));
    // The other way round, by alias, finds the same note.
    let by_alias = connected(dir.path(), Some(&db), "The big plan").unwrap();
    assert_eq!(by_alias["target"], "Notebooks/Plan.md");

    // Written after the index was built, and not yet seen by it.
    write(dir.path(), "Notebooks/New.md", "[[Plan]]\n");
    write(dir.path(), "Notebooks/a/Unrelated.md", "now [[Plan]] too\n");
    let after = connected(dir.path(), Some(&db), "Plan").unwrap();
    assert_eq!(after["count"], 6);

    // A second note of the same name makes the bare link ambiguous.
    write(dir.path(), "Notebooks/b/Plan.md", "# Another\n");
    let ambiguous = connected(dir.path(), Some(&db), "Notebooks/Plan.md").unwrap();
    let marked = ambiguous["backlinks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["ambiguous"] == true)
        .count();
    assert_eq!(marked, 4);
}

#[test]
fn a_note_a_task_and_a_missing_thing_are_each_answered() {
    let dir = vault();
    write(
        dir.path(),
        "Notebooks/Log.md",
        "Worked on SITE-001 today, not SITE-0012.\n",
    );
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        sync_index(c, &dir.path().join("Notebooks"))?;
        hq_db::tasks::create_initiative(c, "in-1", "personal", None, "Site", "site", "SITE")?;
        let task = hq_db::tasks::create_task(
            c,
            "a",
            "in-1",
            &hq_db::tasks::NewTask {
                title: "Build it",
                created_by: "test",
                ..Default::default()
            },
        )?;
        hq_db::tasks::add_task_link(
            c,
            &task.id,
            "vault_note",
            "Notebooks/Plan.md",
            "",
            None,
            "test",
        )?;
        Ok(())
    })
    .unwrap();

    let note = connected(dir.path(), Some(&db), "Plan").unwrap();
    assert_eq!(note["tasks"][0]["task"], "SITE-001");

    let task = connected(dir.path(), Some(&db), "SITE-001").unwrap();
    assert_eq!(task["kind"], "task");
    assert_eq!(
        task["notes"],
        json!([
            { "path": "Notebooks/Plan.md", "how": "linked" },
            { "path": "Notebooks/Log.md", "how": "names it" },
        ])
    );

    for missing in ["SITE-404", "#nothing", "No such note"] {
        let out = connected(dir.path(), Some(&db), missing).unwrap();
        assert_eq!(out["exists"], false, "{missing}");
    }
}
