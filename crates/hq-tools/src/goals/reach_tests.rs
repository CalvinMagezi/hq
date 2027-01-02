//! A scripted computer with its own home and real git, but no network: a clone makes the copy
//! locally, with the address it was asked for as its origin.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

use super::*;
use crate::agent_host::scripted::ScriptedHost;

const HOME: &str = "/Users/you";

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
argv = ask["argv"]
if argv[:3] == ["git", "clone", "--"]:
    url, there = argv[3], ROOT + argv[4]
    if "private" in url:
        print(json.dumps({"program": "git", "exit_code": 128, "stderr": "Cloning...\nfatal: could not read Username\n"}))
        sys.exit(0)
    os.makedirs(there)
    git = ["git", "-C", there, "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]
    for step in (["init", "-q"], ["commit", "-q", "--allow-empty", "-m", "one"], ["remote", "add", "origin", url]):
        subprocess.run(git + step, check=True)
    print(json.dumps({"program": "git", "exit_code": 0}))
    sys.exit(0)
done = subprocess.run(argv, cwd=folder, capture_output=True, text=True)
print(json.dumps({"program": argv[0], "exit_code": done.returncode, "stdout": done.stdout}))
"#;

struct Computer {
    disk: tempfile::TempDir,
    host: ScriptedHost,
}

impl Computer {
    fn new() -> Self {
        let disk = tempfile::tempdir().unwrap();
        let root = disk.path().join("disk");
        std::fs::create_dir_all(root.join(&HOME[1..])).unwrap();
        let script = disk.path().join("computer.py");
        let body = COMPUTER
            .replace("__ROOT__", &root.to_string_lossy())
            .replace("__HOME__", HOME);
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let host = ScriptedHost::new(script)
            .named("spare")
            .without_binary_preflight();
        Self { disk, host }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.disk.path().join("disk").join(&path[1..])
    }

    fn git(&self, path: &str, args: &[&str]) {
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
            .current_dir(self.at(path))
            .output()
            .unwrap();
        assert!(done.status.success(), "{args:?}: {done:?}");
    }
}

#[test]
fn a_missing_project_is_cloned_at_the_same_place_under_this_home_and_only_once() {
    let c = Computer::new();
    let folder = "/Users/example/code/app";
    let there = bring(&c.host, folder, "example/app").unwrap();
    assert_eq!(there.folder, "/Users/you/code/app");
    assert!(there.cloned);
    assert!(c.at(&there.folder).join(".git").is_dir());

    let again = bring(&c.host, folder, "example/app").unwrap();
    assert_eq!(again.folder, there.folder);
    assert!(!again.cloned);
}

#[test]
fn a_folder_that_is_not_a_copy_of_the_repository_is_left_alone() {
    let c = Computer::new();
    let folder = "/Users/you/code/app";
    std::fs::create_dir_all(c.at(folder)).unwrap();
    std::fs::write(c.at(folder).join("notes.txt"), "mine").unwrap();
    let why = bring(&c.host, folder, "example/app").unwrap_err();
    assert!(why.contains("not a working copy"), "{why}");

    c.git(folder, &["init", "-q"]);
    c.git(folder, &["commit", "-q", "--allow-empty", "-m", "one"]);
    c.git(
        folder,
        &["remote", "add", "origin", "git@github.com:someone/app.git"],
    );
    assert!(bring(&c.host, folder, "example/app").is_err());
    assert!(!bring(&c.host, folder, "someone/app").unwrap().cloned);
    assert_eq!(
        std::fs::read_to_string(c.at(folder).join("notes.txt")).unwrap(),
        "mine"
    );
}

#[test]
fn nothing_is_made_outside_a_home_and_a_refused_clone_says_why() {
    let c = Computer::new();
    assert!(bring(&c.host, "/srv/app", "example/app").is_err());
    assert!(bring(&c.host, "/Users/example/../../etc/app", "example/app").is_err());
    assert!(bring(&c.host, "/Users/example/app", "--upload-pack=x/app").is_err());
    let why = bring(&c.host, "/Users/example/private", "example/private").unwrap_err();
    assert_eq!(why, "fatal: could not read Username");
}

#[test]
fn only_a_repository_named_like_the_folder_is_the_folders() {
    let repos = vec!["example/tools".to_string(), "example/App".to_string()];
    assert_eq!(
        repo_for(&repos, "/Users/example/code/app/"),
        Some("example/App")
    );
    assert_eq!(repo_for(&repos, "/Users/example/code/other"), None);
}

#[test]
fn only_a_list_that_names_some_gets_more() {
    let spec: Spec = serde_json::from_value(serde_json::json!({
        "title": "t", "why": "w", "area": "experiment", "done": [], "first_steps": [],
        "ends_in_days": 30, "review_every_days": 14, "helpers_at_once": 1,
        "owner_reserve_percent": 30.0,
        "in_scope": {"hosts": ["air"], "folders": ["/a/app"], "repos": ["example/app"]},
    }))
    .unwrap();
    let places = vec![
        ("spare".to_string(), Some("/b/app".to_string())),
        ("spare".to_string(), Some("/b/other".to_string())),
    ];
    let wider = widened(&spec, &places);
    assert_eq!(wider.in_scope.hosts, ["spare", "air"]);
    assert_eq!(wider.in_scope.folders, ["/a/app", "/b/app"]);

    let mut open = spec.clone();
    open.in_scope.hosts.clear();
    open.in_scope.folders.clear();
    let same = widened(&open, &places);
    assert!(same.in_scope.hosts.is_empty() && same.in_scope.folders.is_empty());
}
