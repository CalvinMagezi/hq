//! Two scripted computers with their own home folders and real git copies of one project.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

use super::super::placement::{self, Verdict};
use super::super::placement_apply::{Ask, Decision, decide};
use super::super::{Purpose, weight::Work};
use super::*;
use crate::agent_host::scripted::ScriptedHost;

const NOW: i64 = 1_800_000_000;
const ON_PRO: &str = "/Users/alice/Developer/app";
const ON_AIR: &str = "/Users/testuser/Developer/app";

/// Answers `exec` and `realpath` the way a computer would, with its disk under `root`.
const COMPUTER: &str = r#"#!/usr/bin/env python3
import json, os, subprocess, sys
ROOT, HOME = "__ROOT__", "__HOME__"
if sys.argv[1] == "realpath":
    print(json.dumps({"home": HOME, "resolved": []}))
    sys.exit(0)
ask = json.loads(sys.argv[2])
folder = ROOT + ask["cwd"]
if not os.path.isdir(folder):
    print(json.dumps({"error": {"code": "cwd_missing", "message": "no such folder"}}))
    sys.exit(1)
done = subprocess.run(ask["argv"], cwd=folder, capture_output=True, text=True)
print(json.dumps({"program": ask["argv"][0], "exit_code": done.returncode, "stdout": done.stdout}))
"#;

struct Two {
    disks: tempfile::TempDir,
    hosts: Vec<Host>,
    cfg: HqConfig,
    db: Arc<Database>,
}

fn git(folder: &Path, args: &[&str]) {
    let done = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(done.status.success(), "{args:?}: {done:?}");
}

impl Two {
    fn new() -> Self {
        Self::named(["desk", "mini"])
    }

    /// The first is the usual computer. Names differ from other tests': starts being placed are
    /// counted by computer name across the whole process.
    fn named(names: [&str; 2]) -> Self {
        let disks = tempfile::tempdir().unwrap();
        let mut hosts: Vec<Host> = Vec::new();
        for (name, home) in names.into_iter().zip(["/Users/alice", "/Users/testuser"]) {
            let root = disks.path().join(name);
            std::fs::create_dir_all(&root).unwrap();
            let script = disks.path().join(format!("{name}.py"));
            let body = COMPUTER
                .replace("__ROOT__", &root.to_string_lossy())
                .replace("__HOME__", home);
            std::fs::write(&script, body).unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            hosts.push(Arc::new(
                ScriptedHost::new(script)
                    .named(name)
                    .without_binary_preflight(),
            ));
        }
        let mut cfg = HqConfig::default();
        cfg.agent_host.default_host = names[0].into();
        Self {
            disks,
            hosts,
            cfg,
            db: Arc::new(Database::open_memory().unwrap()),
        }
    }

    fn folder(&self, computer: &str, path: &str) -> PathBuf {
        self.disks
            .path()
            .join(computer)
            .join(path.trim_start_matches('/'))
    }

    /// A project on `pro` with one commit, and a clone of it on `air`.
    fn with_project_on_both() -> Self {
        let two = Self::new();
        let pro = two.folder("desk", ON_PRO);
        std::fs::create_dir_all(&pro).unwrap();
        git(&pro, &["init", "-q"]);
        git(&pro, &["commit", "-q", "--allow-empty", "-m", "one"]);
        let air = two.folder("mini", ON_AIR);
        std::fs::create_dir_all(&air).unwrap();
        git(&air, &["clone", "-q", &pro.to_string_lossy(), "."]);
        two
    }

    fn head(&self, computer: &str, path: &str) -> String {
        let out = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(self.folder(computer, path))
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A look at `computer` a minute ago.
    fn look(&self, computer: &str, free_gib: u64, sandbox: bool) {
        let facts = json!({"schema": 1, "platform": "macos", "taken_at": NOW - 60, "cpus": 8,
            "sandbox": sandbox,
            "disks": [{"mount": "/", "total_bytes": 500u64 << 30, "free_bytes": free_gib << 30}]});
        hq_db::machines::note_facts(
            &self.db,
            computer,
            computer,
            "desktop",
            &facts.to_string(),
            NOW - 60,
            "[]",
            NOW - 60,
        )
        .unwrap();
    }

    fn start(&self, cwd: Option<&str>, args: Value) -> Decision {
        let work = Work::standard();
        let ask = Ask {
            purpose: Purpose::Code,
            work: &work,
            harness: None,
            cwd,
            repo: None,
        };
        decide(&self.db, &self.cfg, &self.hosts, &ask, &args, NOW).unwrap()
    }
}

fn host_of(d: &Decision) -> &str {
    match &d.verdict {
        Verdict::Placed(p) => &p.host,
        Verdict::Wait(w) => panic!("expected a placement, waited: {w:?}"),
    }
}

fn waited(d: &Decision) -> String {
    match &d.verdict {
        Verdict::Wait(w) => placement::wait_message(w),
        Verdict::Placed(p) => panic!("expected a wait, placed on {}", p.host),
    }
}

fn worktree() -> Value {
    json!({"worktree": {"branch": "hq/fix"}})
}

#[test]
fn a_worktree_start_moves_to_the_other_copy_under_its_own_home() {
    let two = Two::with_project_on_both();
    two.look("desk", 1, true);
    two.look("mini", 200, true);
    let d = two.start(Some(ON_PRO), worktree());
    assert_eq!(host_of(&d), "mini");
    let moved = &d.moves["mini"];
    assert_eq!(moved.cwd, ON_AIR);
    assert_eq!(
        moved.worktree,
        Some(json!({"branch": "hq/fix", "from": two.head("desk", ON_PRO)}))
    );
}

#[test]
fn a_start_in_the_folder_itself_stays_where_the_folder_is() {
    let two = Two::with_project_on_both();
    two.look("desk", 1, true);
    two.look("mini", 200, true);
    let said = waited(&two.start(Some(ON_PRO), json!({})));
    assert!(said.contains("needs a worktree"), "{said}");
}

#[test]
fn a_copy_without_the_commit_the_work_starts_from_is_passed_over() {
    let two = Two::with_project_on_both();
    git(
        &two.folder("desk", ON_PRO),
        &["commit", "-q", "--allow-empty", "-m", "not pushed"],
    );
    two.look("desk", 1, true);
    two.look("mini", 200, true);
    let said = waited(&two.start(Some(ON_PRO), worktree()));
    assert!(said.contains("behind or differs"), "{said}");
}

#[test]
fn a_folder_only_the_other_computer_has_takes_the_start_there() {
    let two = Two::new();
    std::fs::create_dir_all(two.folder("mini", ON_AIR)).unwrap();
    two.look("desk", 200, true);
    two.look("mini", 200, true);
    let d = two.start(Some(ON_AIR), json!({}));
    assert_eq!(host_of(&d), "mini");
    assert!(d.moves.is_empty(), "the folder is used as named");
}

#[test]
fn a_computer_with_no_sandbox_program_takes_no_sealed_helper() {
    let two = Two::new();
    two.look("desk", 10, true);
    two.look("mini", 400, false);
    let d = two.start(None, json!({}));
    assert_eq!(host_of(&d), "desk");
}

#[test]
fn starts_made_together_spread_before_any_is_recorded() {
    let two = Two::named(["one", "two"]);
    two.look("one", 80, true);
    two.look("two", 80, true);
    let held: Vec<Decision> = (0..6).map(|_| two.start(None, json!({}))).collect();
    let on_two = held.iter().filter(|d| host_of(d) == "two").count();
    assert!((1..6).contains(&on_two), "{on_two} of 6 on the second");
    drop(held);
    assert_eq!(host_of(&two.start(None, json!({}))), "one");
}
