//! A format failure repaired from the check's own diff, and what the finished session reports.

use super::*;

const UNFORMATTED: &str = "fn  a() {}\n";
const CHECK: &str = "##[group]Run cargo fmt --check\nDiff in /home/runner/work/app/app/src/a.rs:1:\n-fn  a() {}\n+fn a() {}\n \n##[error]Process completed with exit code 1.\n";

fn script(dir: &std::path::Path, report: &str) -> Arc<Script> {
    Arc::new(Script {
        checkout: Some(dir.to_path_buf()),
        writes: vec![("src/a.rs".into(), UNFORMATTED.into())],
        ci: Mutex::new(VecDeque::from([Ci::Failed, Ci::Passed])),
        format_report: report.into(),
        ..Script::default()
    })
}

async fn run(script: Arc<Script>) -> (Arc<Database>, String, String) {
    let db = db();
    let display = task(&db);
    let id = start(&db, script, prompt_args(json!({ "task_id": display })))
        .await
        .unwrap();
    finished(&id).await;
    let comment = db
        .with_conn(|c| t::list_comments(c, &t::get_task(c, &display)?.unwrap().id))
        .unwrap()
        .into_iter()
        .map(|c| c.body)
        .find(|b| b.starts_with("Ready for review"))
        .unwrap();
    (db, id, comment)
}

fn count(db: &Database, id: &str, kind: &str) -> usize {
    events(db, id).iter().filter(|(k, _)| k == kind).count()
}

#[tokio::test]
async fn a_format_failure_is_repaired_from_its_diff_without_the_model() {
    let dir = tempfile::tempdir().unwrap();
    let script = script(dir.path(), CHECK);
    let (db, id, comment) = run(script.clone()).await;

    assert_eq!(
        std::fs::read_to_string(dir.path().join("src/a.rs")).unwrap(),
        "fn a() {}\n"
    );
    assert_eq!(script.code_runs.lock().unwrap().len(), 1, "only the edit");
    assert_eq!(script.publishes.load(Ordering::SeqCst), 2);
    let row = edge(&db, &id);
    assert_eq!(
        (row.phase.as_str(), row.fix_attempts),
        ("ready_for_review", 0)
    );
    // Each push is a commit the scorecard can count.
    assert_eq!(count(&db, &id, "commit"), 2);
    assert_eq!(count(&db, &id, "format_fix"), 1);
    assert!(
        comment.contains("Repairs (1): format check failed, 1 file fixed from its diff"),
        "{comment}"
    );
    assert!(
        comment.contains(
            "Checks before the push: syntax parsed 1 of 1 file changed; scope: no scope declared"
        ),
        "{comment}"
    );
    let view = view(&db, &id).unwrap();
    assert_eq!(view["repairs"].as_array().unwrap().len(), 1);
    assert!(view["checks"].as_str().unwrap().contains("syntax parsed"));
}

#[tokio::test]
async fn a_diff_that_changes_code_goes_to_the_coder_and_names_the_failed_check() {
    let dir = tempfile::tempdir().unwrap();
    let script = script(dir.path(), &CHECK.replace("+fn a() {}", "+fn b() {}"));
    let (db, id, comment) = run(script.clone()).await;

    assert_eq!(script.code_runs.lock().unwrap().len(), 2);
    assert_eq!(edge(&db, &id).fix_attempts, 1);
    assert_eq!(count(&db, &id, "format_fix"), 0);
    assert!(
        comment.contains("Repairs (1): CI failed (build failed at step test), coder repaired it"),
        "{comment}"
    );
}
