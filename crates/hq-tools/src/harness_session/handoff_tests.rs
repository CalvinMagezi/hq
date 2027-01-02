//! Handoffs run side by side, and no retry, second process or cut-off start ever puts two
//! helpers on one task.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hq_db::Database;
use hq_db::start_claims;

use super::*;
use crate::agent_host::scripted::ScriptedHost;
use crate::harness_session::tests::{CREATED, OK};

/// A computer that remembers what it runs: `agents` holds one name per running agent. `hook` is
/// shell run after an agent starts and before the host answers.
struct Computer {
    dir: tempfile::TempDir,
}

impl Computer {
    fn new() -> Self {
        Self::with_hook("")
    }

    fn with_hook(hook: &str) -> Self {
        let computer = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        computer.script(hook, OK);
        computer
    }

    /// `close` is what `workspace close` answers with when it works; empty refuses.
    fn script(&self, hook: &str, close: &str) {
        let close = match close {
            "" => "exit 1".to_string(),
            ok => format!(": > \"$d/agents\"; printf '%s' '{ok}'"),
        };
        let script = format!(
            r#"#!/bin/sh
d=$(dirname "$0")
echo "$@" >> "$d/calls.log"
case "$*" in
  *"workspace create"*) printf '%s' '{CREATED}' ;;
  "agent start "*) echo "$3" >> "$d/agents"
{hook}
    printf '%s' '{OK}' ;;
  "agent get "*) printf '{{"id":"x","result":{{"type":"agent_info","agent":{{"agent":"claude","agent_status":"idle","cwd":"/t","name":"%s","pane_id":"w9:p1","workspace_id":"w9","tab_id":"w9:t1","state_change_seq":1}}}}}}' "$3" ;;
  "agent list"*) [ -f "$d/down" ] && sleep 5
    printf '{{"id":"x","result":{{"agents":['
    sep=
    for name in $(cat "$d/agents" 2>/dev/null); do
      printf '%s{{"agent":"claude","agent_status":"idle","cwd":"/t","name":"%s","pane_id":"w9:p1","workspace_id":"w9"}}' "$sep" "$name"
      sep=,
    done
    printf ']}}}}' ;;
  "agent prompt"*) printf '%s' '{OK}' ;;
  "workspace close"*) {close} ;;
  *) echo unexpected >&2; exit 2 ;;
esac
"#
        );
        let path = self.dir.path().join("scripted-host");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn host(&self) -> Arc<ScriptedHost> {
        Arc::new(
            ScriptedHost::new(self.dir.path().join("scripted-host"))
                .without_binary_preflight()
                .with_command_timeout(Duration::from_secs(3)),
        )
    }

    fn running(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("agents"))
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect()
    }

    /// Stops answering when asked what it runs.
    fn go_down(&self, down: bool) {
        let flag = self.dir.path().join("down");
        if down {
            std::fs::write(flag, "").unwrap();
        } else {
            let _ = std::fs::remove_file(flag);
        }
    }

    fn starts(&self) -> usize {
        std::fs::read_to_string(self.dir.path().join("calls.log"))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("agent start "))
            .count()
    }
}

fn req(external_id: &str, cwd: &str) -> HandoffRequest {
    HandoffRequest {
        title: format!("Work {external_id}"),
        description: "Limit login attempts".into(),
        acceptance: "Login returns 429 after 5 failed attempts and cargo test passes".into(),
        harness: "claude-code".into(),
        cwd: cwd.into(),
        external_id: external_id.into(),
        drive_new: true,
        ..Default::default()
    }
}

/// A database on disk, as HQ's is: an in-memory one reports a busy table instead of waiting.
fn database(dir: &Path) -> Arc<Database> {
    Arc::new(Database::open(&dir.join("vault.db")).unwrap())
}

fn count(db: &Database, sql: &str) -> i64 {
    db.with_conn(|c| Ok(c.query_row(sql, [], |r| r.get(0))?))
        .unwrap()
}

const SESSIONS: &str = "SELECT COUNT(*) FROM harness_sessions";
const CLAIMS: &str = "SELECT COUNT(*) FROM start_claims";

/// Holds each start until `n` have begun, so it passes only when they overlap.
fn meet(at: &Path, n: usize) -> String {
    let at = at.display();
    format!(
        r#"    : > "{at}/met.$$"
    i=0
    while [ "$(ls "{at}" | grep -c '^met\.')" -lt {n} ]; do
      i=$((i+1)); [ "$i" -gt 40 ] && {{ echo 'the other start never began' >&2; exit 1; }}
      sleep 0.05
    done"#
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn handoffs_of_different_tasks_start_side_by_side() {
    let (data, meeting) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let db = database(data.path());
    let computer = Computer::with_hook(&meet(meeting.path(), 2));

    let (a, b) = tokio::join!(
        handoff(&db, computer.host(), req("a", "/t/a")),
        handoff(&db, computer.host(), req("b", "/t/b")),
    );

    assert_eq!(a.unwrap()["handoff"], "started");
    assert_eq!(b.unwrap()["handoff"], "started");
    assert_eq!(count(&db, SESSIONS), 2);
    assert_eq!(count(&db, CLAIMS), 0, "nothing is left claimed");
}

#[tokio::test(flavor = "multi_thread")]
async fn handoffs_to_two_computers_start_side_by_side() {
    let (data, meeting) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let db = database(data.path());
    let here = Computer::with_hook(&meet(meeting.path(), 2));
    let there = Computer::with_hook(&meet(meeting.path(), 2));
    let second = Arc::new((*there.host()).clone().named("second"));

    let (a, b) = tokio::join!(
        handoff(&db, here.host(), req("a", "/t")),
        handoff(&db, second, req("b", "/t")),
    );

    assert_eq!(a.unwrap()["handoff"], "started");
    assert_eq!(b.unwrap()["handoff"], "started");
    assert_eq!((here.starts(), there.starts()), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn simultaneous_calls_for_one_task_start_one_helper() {
    let data = tempfile::tempdir().unwrap();
    let db = database(data.path());
    let computer = Computer::with_hook("    sleep 0.5");

    let (a, b, c) = tokio::join!(
        handoff(&db, computer.host(), req("same", "/t")),
        handoff(&db, computer.host(), req("same", "/t")),
        handoff(&db, computer.host(), req("same", "/t")),
    );

    let reports = [a.unwrap(), b.unwrap(), c.unwrap()];
    let started = reports.iter().filter(|r| r["handoff"] == "started").count();
    assert_eq!(started, 1, "{reports:?}");
    assert!(
        reports
            .iter()
            .all(|r| r["session_id"] == reports[0]["session_id"]),
        "{reports:?}"
    );
    assert_eq!(computer.starts(), 1);
    assert_eq!(count(&db, SESSIONS), 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM tasks"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_processes_sharing_a_database_start_one_helper() {
    let data = tempfile::tempdir().unwrap();
    let (one, other) = (database(data.path()), database(data.path()));
    let computer = Computer::with_hook("    sleep 0.5");

    let (a, b) = tokio::join!(
        handoff(&one, computer.host(), req("shared", "/t")),
        handoff(&other, computer.host(), req("shared", "/t")),
    );

    let mut outcomes = [a.unwrap(), b.unwrap()].map(|r| r["handoff"].to_string());
    outcomes.sort();
    assert_eq!(outcomes, [r#""existing_session""#, r#""started""#]);
    assert_eq!(computer.starts(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_writers_asked_for_at_once_do_not_share_a_folder() {
    let data = tempfile::tempdir().unwrap();
    let db = database(data.path());
    let computer = Computer::with_hook("    sleep 0.5");

    let (a, b) = tokio::join!(
        handoff(&db, computer.host(), req("a", "/t")),
        handoff(&db, computer.host(), req("b", "/t")),
    );

    let refused: Vec<String> = [a, b]
        .into_iter()
        .filter_map(|r| r.err().map(|e| e.to_string()))
        .collect();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(refused[0].contains("already writes in /t"), "{refused:?}");
    assert_eq!(computer.starts(), 1);
    assert_eq!(count(&db, CLAIMS), 0);
}

/// The agent starts, and the link drops before HQ hears so or can take it down again.
async fn cut_off_start(db: &Arc<Database>, computer: &Computer) -> String {
    computer.script("    echo 'link lost' >&2; exit 1", "");
    let err = handoff(db, computer.host(), req("cut", "/t"))
        .await
        .unwrap_err()
        .to_string();
    computer.script("", OK);
    err
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_cut_off_after_the_spawn_never_becomes_two_helpers() {
    let data = tempfile::tempdir().unwrap();
    let db = database(data.path());
    let computer = Computer::new();

    let err = cut_off_start(&db, &computer).await;
    assert!(
        err.contains("cannot tell whether a helper is running"),
        "{err}"
    );
    assert!(!err.contains("nothing has run"), "{err}");
    let orphan = computer.running();
    assert_eq!(orphan.len(), 1);
    assert_eq!(count(&db, SESSIONS), 0);

    let again = handoff(&db, computer.host(), req("cut", "/t"))
        .await
        .unwrap();

    assert_eq!(again["handoff"], "started", "{again}");
    assert_eq!(computer.running().len(), 1, "the unrecorded one was closed");
    assert_ne!(computer.running(), orphan);
    assert_eq!(count(&db, SESSIONS), 1);
    assert_eq!(count(&db, CLAIMS), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_cannot_say_what_it_runs_gets_no_second_start() {
    let data = tempfile::tempdir().unwrap();
    let db = database(data.path());
    let computer = Computer::new();
    cut_off_start(&db, &computer).await;
    computer.go_down(true);

    // Twice: a refused retry keeps the record for the next one.
    for _ in 0..2 {
        let err = handoff(&db, computer.host(), req("cut", "/t"))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("Nothing was started"), "{err}");
    }
    assert_eq!(computer.starts(), 1);

    // It comes back and the agent is gone: the start goes ahead.
    computer.go_down(false);
    std::fs::remove_file(computer.dir.path().join("agents")).unwrap();
    let report = handoff(&db, computer.host(), req("cut", "/t"))
        .await
        .unwrap();
    assert_eq!(report["handoff"], "started", "{report}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_whose_process_died_before_recording_is_looked_into() {
    let data = tempfile::tempdir().unwrap();
    let db = database(data.path());
    let computer = Computer::new();
    // The task exists, its claim ran out, and the agent it named is running with no row.
    let (task, _) = resolve_or_file_task(&db, &req("dead", "/t")).unwrap();
    std::fs::write(computer.dir.path().join("agents"), "hs-claude-code-dead\n").unwrap();
    let holder = r#"{"session":"hs-claude-code-dead","host":"local"}"#;
    db.with_conn(|c| start_claims::put(c, &format!("start:task:{}", task.id), holder, 1))
        .unwrap();

    let report = handoff(&db, computer.host(), req("dead", "/t"))
        .await
        .unwrap();

    assert_eq!(report["handoff"], "started", "{report}");
    assert_eq!(computer.running().len(), 1);
    assert_ne!(computer.running(), ["hs-claude-code-dead"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_plainly_failed_leaves_nothing_claimed() {
    let data = tempfile::tempdir().unwrap();
    let db = database(data.path());
    // The host refuses the start and takes its workspace, and the agent with it, down again.
    let computer = Computer::with_hook("    echo 'no such program' >&2; exit 1");

    let err = handoff(&db, computer.host(), req("plain", "/t"))
        .await
        .unwrap_err()
        .to_string();

    assert!(err.contains("nothing has run"), "{err}");
    assert_eq!(count(&db, CLAIMS), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_already_away_holds_nothing_up() {
    let data = tempfile::tempdir().unwrap();
    let db = database(data.path());
    let away = Computer::new();
    away.go_down(true);

    let err = handoff(&db, away.host(), req("move", "/t"))
        .await
        .unwrap_err()
        .to_string();

    assert!(err.contains("nothing has run"), "{err}");
    assert_eq!(away.starts(), 0);
    assert_eq!(count(&db, CLAIMS), 0);
    // So another computer can take the task at once.
    let other = Computer::new();
    let second = Arc::new((*other.host()).clone().named("second"));
    let report = handoff(&db, second, req("move", "/t")).await.unwrap();
    assert_eq!(report["handoff"], "started", "{report}");
}
