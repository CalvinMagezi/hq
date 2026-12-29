use super::*;
use hq_db::harness_sessions_registry::{
    self as registry, NewSession, Placement, settle::DoneReport,
};

fn session(harness: &str, artifacts: &[&str]) -> (Database, HarnessSessionRow) {
    let db = Database::open_memory().unwrap();
    let row = db
        .with_conn(|c| {
            registry::insert(
                c,
                &NewSession {
                    id: "hs-named",
                    harness,
                    label: "",
                    cwd: "/repo",
                    mission_id: None,
                    placement: Placement {
                        host: "local",
                        agent_name: "hs-named",
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: None,
                },
            )?;
            if !artifacts.is_empty() {
                settle::store_done_report(
                    c,
                    "hs-named",
                    &DoneReport {
                        summary: "done".into(),
                        artifacts: artifacts.iter().map(|a| a.to_string()).collect(),
                        unsure: Vec::new(),
                        ..Default::default()
                    },
                )?;
            }
            Ok(registry::get(c, "hs-named")?.unwrap())
        })
        .unwrap();
    (db, row)
}

fn fact(path: &str, state: FileState, bytes: u64) -> FileFact {
    FileFact {
        path: path.into(),
        state,
        bytes: (state == FileState::Found).then_some(bytes),
        sha256: None,
    }
}

#[test]
fn a_named_artifact_is_read_as_a_path_and_prose_or_links_are_not() {
    assert_eq!(
        paths_in("`Notebooks/Projects/X/Meeting notes (28 Dec).md`"),
        ["Notebooks/Projects/X/Meeting notes (28 Dec).md"]
    );
    assert_eq!(paths_in("vault:Exports/Report.pdf"), ["Exports/Report.pdf"]);
    assert_eq!(
        paths_in("/work/scratch/delta.md"),
        ["/work/scratch/delta.md"]
    );
    assert_eq!(paths_in("the report is in out/delta.md."), ["out/delta.md"]);
    assert!(paths_in("https://github.com/example/repo/pull/7").is_empty());
    assert!(paths_in("branch hq/fix").is_empty());
    assert_eq!(paths_in("out/a.md and out/b.md"), ["out/a.md", "out/b.md"]);
}

#[test]
fn hq_says_what_is_there_what_is_missing_and_what_it_could_not_check() {
    let vault = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(vault.path().join("Notebooks")).unwrap();
    std::fs::write(vault.path().join("Notebooks/Plan.md"), "x".repeat(2048)).unwrap();
    let (db, row) = session(
        "claude-code",
        &["delta.md", "gone.md", "Notebooks/Plan.md", "/etc/hosts.log"],
    );

    let said = look_with(&db, &row, vault.path(), |names| {
        assert_eq!(names.len(), 4);
        Some(vec![
            fact("delta.md", FileState::Found, 100),
            fact("gone.md", FileState::Missing, 0),
            fact("Notebooks/Plan.md", FileState::Missing, 0),
            fact("/etc/hosts.log", FileState::Outside, 0),
        ])
    })
    .unwrap();
    assert!(
        said.contains("`delta.md` is in its folder (100 B)"),
        "{said}"
    );
    assert!(
        said.contains("`gone.md` is not in its folder or the vault"),
        "{said}"
    );
    assert!(
        said.contains("`Notebooks/Plan.md` is in the vault (2.0 KB)"),
        "{said}"
    );
    assert!(
        said.contains("`/etc/hosts.log` was not checked: it is outside its folder"),
        "{said}"
    );
}

#[test]
fn a_computer_that_does_not_answer_is_not_a_missing_file() {
    let vault = tempfile::tempdir().unwrap();
    let (db, row) = session("claude-code", &["delta.md"]);
    let said = look_with(&db, &row, vault.path(), |_| None).unwrap();
    assert!(said.contains("could not look"), "{said}");
    assert!(!said.contains("is not in"), "{said}");
}

#[test]
fn nothing_is_said_when_no_file_is_named_or_there_is_no_folder_to_look_in() {
    let vault = tempfile::tempdir().unwrap();
    let (db, row) = session("claude-code", &[]);
    assert!(look_with(&db, &row, vault.path(), |_| panic!("asked")).is_none());
    let (db, row) = session("hq-edge", &["delta.md"]);
    assert!(look_with(&db, &row, vault.path(), |_| panic!("asked")).is_none());
}

#[test]
fn the_vault_look_never_leaves_the_vault() {
    let outer = tempfile::tempdir().unwrap();
    let vault = outer.path().join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    std::fs::write(outer.path().join("secret.md"), "s").unwrap();
    assert_eq!(in_vault(&vault, "../secret.md"), None);
    let absolute = outer.path().join("secret.md");
    assert_eq!(in_vault(&vault, absolute.to_str().unwrap()), None);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&absolute, vault.join("link.md")).unwrap();
        assert_eq!(in_vault(&vault, "link.md"), None);
    }
}
