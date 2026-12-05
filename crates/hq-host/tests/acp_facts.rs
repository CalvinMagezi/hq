//! What an ACP agent reports about a turn reaches the host's info, for the supervisor to record.
#![cfg(unix)]

use hq_host::{Host, SpawnSpec, Transport};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(25);

fn spec(name: &str, scenario: &str) -> SpawnSpec {
    let bin = env!("CARGO_BIN_EXE_hq-host-fake-acp-agent");
    let mut spec = SpawnSpec::new(
        name,
        vec![bin.into(), scenario.into()],
        std::env::temp_dir(),
    );
    spec.transport = Transport::Acp;
    spec
}

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !ok() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(POLL);
    }
}

#[test]
fn a_finished_turn_reports_its_edits_tokens_and_context() {
    let host = Host::new();
    host.spawn(spec("fact1", "permission")).unwrap();
    assert_eq!(
        host.info("fact1").unwrap().acp.unwrap().touched,
        Vec::<String>::new()
    );
    host.prompt("fact1", "write").unwrap();
    until("the dialog", || {
        host.info("fact1").unwrap().pending_seq.is_some()
    });
    let seq = host.info("fact1").unwrap().pending_seq.unwrap();
    host.answer("fact1", seq, Some(1)).unwrap();
    until("the turn", || host.info("fact1").unwrap().done);
    let facts = host.info("fact1").unwrap().acp.unwrap();
    assert_eq!(facts.touched, vec!["/work/a.txt"]);
    assert_eq!(facts.stop_reason.as_deref(), Some("turn done"));
    assert_eq!(facts.turn_tokens, Some(7));
    assert_eq!(facts.result.as_deref(), Some("DONE"));
    host.kill("fact1").unwrap();
}

#[test]
fn a_turn_that_failed_on_the_plan_reports_a_billing_failure() {
    let host = Host::new();
    host.spawn(spec("fact4", "error")).unwrap();
    host.prompt("fact4", "anything").unwrap();
    until("the failure", || {
        host.info("fact4")
            .unwrap()
            .acp
            .is_some_and(|f| f.failure.is_some())
    });
    let facts = host.info("fact4").unwrap().acp.unwrap();
    assert_eq!(facts.failure.as_deref(), Some("billing"));
    assert!(facts.stop_reason.unwrap().starts_with("failed:"));
    host.kill("fact4").unwrap();
}

#[test]
fn a_declined_edit_is_not_reported_and_a_terminal_agent_has_no_facts() {
    let host = Host::new();
    host.spawn(spec("fact2", "permission")).unwrap();
    host.prompt("fact2", "write").unwrap();
    until("the dialog", || {
        host.info("fact2").unwrap().pending_seq.is_some()
    });
    let seq = host.info("fact2").unwrap().pending_seq.unwrap();
    host.answer("fact2", seq, None).unwrap();
    until("the turn", || host.info("fact2").unwrap().done);
    let facts = host.info("fact2").unwrap().acp.unwrap();
    assert!(facts.touched.is_empty());
    assert_eq!(facts.stop_reason.as_deref(), Some("cancelled"));
    host.kill("fact2").unwrap();

    let pty = SpawnSpec::new(
        "fact3",
        vec!["sh".into(), "-c".into(), "sleep 5".into()],
        std::env::temp_dir(),
    );
    host.spawn(pty).unwrap();
    assert!(host.info("fact3").unwrap().acp.is_none());
    host.kill("fact3").unwrap();
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args([
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn repo_spec(name: &str, dir: &std::path::Path) -> SpawnSpec {
    let mut s = spec(name, "permission");
    s.cwd = dir.to_path_buf();
    s
}

#[test]
fn a_finished_turn_reports_what_git_shows_changed_in_its_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(tmp.path()).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("kept.txt"), "before\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "start"]);

    let host = Host::new();
    host.spawn(repo_spec("fact5", &dir)).unwrap();
    assert!(host.info("fact5").unwrap().acp.unwrap().changes.is_none());
    host.prompt("fact5", "write").unwrap();
    until("the dialog", || {
        host.info("fact5").unwrap().pending_seq.is_some()
    });
    // The fake agent only says it edited a file; the change itself is made here, as a shell
    // command inside a real agent's turn would, so git sees what the agent never reported.
    std::fs::write(dir.join("made.txt"), "one\ntwo\n").unwrap();
    let seq = host.info("fact5").unwrap().pending_seq.unwrap();
    host.answer("fact5", seq, Some(1)).unwrap();
    until("the turn", || host.info("fact5").unwrap().done);
    let changes = host.info("fact5").unwrap().acp.unwrap().changes.unwrap();
    let files: Vec<(&str, char, Option<u64>)> = changes
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.status, f.added))
        .collect();
    assert_eq!(files, vec![("made.txt", 'A', Some(2))]);
    assert_eq!(changes.unreported, vec!["made.txt"]);

    // The next prompt clears the record until that turn ends.
    host.prompt("fact5", "write").unwrap();
    until("the second dialog", || {
        host.info("fact5").unwrap().pending_seq.is_some()
    });
    assert!(host.info("fact5").unwrap().acp.unwrap().changes.is_none());
    host.kill("fact5").unwrap();
}

#[test]
fn a_folder_that_is_not_a_repository_has_no_change_record() {
    let tmp = tempfile::tempdir().unwrap();
    let host = Host::new();
    host.spawn(repo_spec("fact6", tmp.path())).unwrap();
    host.prompt("fact6", "write").unwrap();
    until("the dialog", || {
        host.info("fact6").unwrap().pending_seq.is_some()
    });
    let seq = host.info("fact6").unwrap().pending_seq.unwrap();
    host.answer("fact6", seq, Some(1)).unwrap();
    until("the turn", || host.info("fact6").unwrap().done);
    assert!(host.info("fact6").unwrap().acp.unwrap().changes.is_none());
    host.kill("fact6").unwrap();
}
