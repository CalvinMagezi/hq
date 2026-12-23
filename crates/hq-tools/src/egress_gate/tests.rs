use super::*;
use hq_core::config::Recipient;
use hq_db::ledger::{Query, egress_since};

fn open_db() -> (tempfile::TempDir, Arc<Database>) {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(&dir.path().join("vault.db")).unwrap();
    (dir, Arc::new(db))
}

fn rules() -> EgressConfig {
    EgressConfig {
        rules: vec!["Finances = anthropic".into()],
    }
}

fn gate(to: &str, db: Option<Arc<Database>>) -> Gate {
    Gate::new(
        rules(),
        Audience::one(Recipient::new(to)),
        PathBuf::from("/vault"),
        db,
    )
}

#[test]
fn a_ruled_note_is_cut_out_of_search_results_for_everyone_else() {
    let results = json!({"results": [
        {"path": "Notebooks/Finances/cash.md", "snippet": "balance 4,000,000"},
        {"path": "Notebooks/Projects/plan.md", "snippet": "ship it"},
    ], "related": ["Notebooks/Finances/cash.md"]})
    .to_string();

    let mut held = results.clone();
    gate("openrouter", None).after_read("vault_search", "vault", &mut held);
    assert!(!held.contains("4,000,000"), "{held}");
    assert!(held.contains("ship it"));
    assert!(held.contains("does not allow openrouter"));

    let mut allowed = results.clone();
    let gate = gate("anthropic", None);
    gate.after_read("vault_search", "vault", &mut allowed);
    assert_eq!(allowed, results);
    assert!(gate.holds_ruled_notes());
}

#[test]
fn a_read_that_names_a_ruled_folder_does_not_run_however_it_is_spelled() {
    let gate = gate("openrouter", None);
    for args in [
        json!({"path": "Notebooks/Finances/cash.md"}),
        json!({"paths": ["a.md", "./finances/cash.md"]}),
        json!({"directory": "Notebooks/Finances"}),
        json!({"file_path": "/vault/Notebooks/FINANCES/cash.md"}),
    ] {
        assert!(gate.refuse_read("vault_read", &args).is_some(), "{args}");
    }
    assert!(
        gate.refuse_read("vault_read", &json!({"path": "a.md"}))
            .is_none()
    );
    assert!(
        gate.refuse_read("read", &json!({"path": "/etc/finances"}))
            .is_none()
    );
}

#[test]
fn grep_output_loses_the_ruled_lines() {
    let mut out = "Notebooks/Finances/cash.md:3: balance\nNotebooks/a.md:1: balance".to_string();
    gate("openrouter", None).after_read("grep", "coding", &mut out);
    assert!(!out.contains("cash.md:3"), "{out}");
    assert!(out.contains("Notebooks/a.md:1"));
}

#[test]
fn what_left_and_what_was_held_are_in_the_ledger_and_not_in_a_trace() {
    let (_dir, db) = open_db();
    let gate = gate("openrouter", Some(db.clone()));
    let mut text = json!({"paths": ["Notebooks/a.md", "Finances/cash.md"]}).to_string();
    gate.after_read("vault_list", "vault", &mut text);
    for _ in 0..2 {
        assert!(gate.allows_pinned("Notebooks/pinned.md"));
        assert!(!gate.allows_pinned("Finances/pinned.md"));
    }
    db.with_conn(|c| {
        let rows = egress_since(c, "2000")?;
        let got: BTreeSet<(String, bool, i64)> = rows
            .into_iter()
            .map(|r| (r.path, r.withheld, r.times))
            .collect();
        let want = [
            ("Finances/cash.md", true, 1),
            ("Finances/pinned.md", true, 1),
            ("Notebooks/a.md", false, 1),
            ("Notebooks/pinned.md", false, 1),
        ];
        assert_eq!(got, want.map(|(p, w, n)| (p.to_string(), w, n)).into());
        assert_eq!(ledger::query(c, &Query::default(), Utc::now())?.matched, 0);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_model_on_this_machine_reads_everything_and_nothing_counts_as_leaving() {
    let (_dir, db) = open_db();
    let gate = gate(hq_core::config::EGRESS_LOCAL, Some(db.clone()));
    let mut text = json!({"path": "Finances/cash.md", "content": "x"}).to_string();
    gate.after_read("vault_read", "vault", &mut text);
    assert!(text.contains("content"));
    db.with_conn(|c| {
        assert!(egress_since(c, "2000")?.is_empty());
        Ok(())
    })
    .unwrap();
}
