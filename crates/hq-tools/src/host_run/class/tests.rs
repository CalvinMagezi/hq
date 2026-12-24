use super::*;
use serde_json::json;

const CWD: &str = "/Users/alice/project";

fn call(argv: &[&str]) -> Value {
    json!({ "host": "laptop", "cwd": CWD, "argv": argv })
}

fn label(argv: &[&str]) -> Option<String> {
    workspace_kind(&call(argv)).map(|k| k.label)
}

#[test]
fn the_three_classes() {
    assert_eq!(class_of(&call(&["git", "status"])), Class::Read);
    assert_eq!(
        class_of(&call(&["git", "commit", "-m", "Fix it"])),
        Class::Workspace
    );
    assert_eq!(class_of(&call(&["git", "push"])), Class::Sensitive);
    assert_eq!(class_of(&call(&["rm", "-rf", "target"])), Class::Sensitive);
}

#[test]
fn git_work_inside_the_repository_is_workspace() {
    assert_eq!(label(&["git", "add", "-A"]).as_deref(), Some("git add"));
    assert_eq!(
        label(&["git", "add", "src/lib.rs", "docs"]).as_deref(),
        Some("git add")
    );
    assert_eq!(
        label(&["git", "commit", "-m", "Fix the thing, it broke"]).as_deref(),
        Some("git commit")
    );
    assert_eq!(
        label(&["git", "commit", "-am", "x"]).as_deref(),
        Some("git commit")
    );
    assert_eq!(
        label(&["git", "switch", "-c", "feature/x"]).as_deref(),
        Some("git switch")
    );
    assert_eq!(
        label(&["git", "checkout", "-b", "feature/x"]).as_deref(),
        Some("git checkout -b")
    );
    assert_eq!(
        label(&["git", "fetch", "--prune"]).as_deref(),
        Some("git fetch")
    );
    assert_eq!(
        label(&["git", "pull", "--ff-only"]).as_deref(),
        Some("git pull")
    );
    assert_eq!(
        label(&["git", "stash", "pop"]).as_deref(),
        Some("git stash")
    );
    assert_eq!(
        label(&["git", "branch", "topic"]).as_deref(),
        Some("git branch")
    );
    assert!(
        !workspace_kind(&call(&["git", "add", "-A"]))
            .unwrap()
            .runs_project_code
    );
}

#[test]
fn what_discards_publishes_or_runs_something_else_is_not_workspace() {
    for argv in [
        &["git", "push"][..],
        &["git", "push", "origin", "main"],
        &["git", "pull"],
        &["git", "pull", "--rebase"],
        &["git", "reset", "--hard"],
        &["git", "clean", "-fd"],
        &["git", "checkout", "."],
        &["git", "checkout", "--", "src"],
        &["git", "restore", "src"],
        &["git", "branch", "-D", "topic"],
        &["git", "stash", "drop"],
        &["git", "stash", "clear"],
        &["git", "commit", "--amend", "-m", "x"],
        &["git", "commit", "-m", "-x"],
        &["git", "commit"],
        &["git", "-c", "core.editor=evil", "commit", "-m", "x"],
        &["git", "add", "../outside"],
        &["git", "add", "/etc/passwd"],
        &["git", "add", ".env"],
        &["git", "fetch", "--upload-pack=evil"],
        &["git", "fetch", "https://evil.example/x"],
        &["git", "fetch", "origin:evil"],
        &["git", "pull", "--ff-only", "https://evil.example/x"],
        &["git", "switch", "-"],
        &["cargo", "install", "foo"],
        &["cargo", "build", "--config", "build.rustc-wrapper=evil"],
        &["cargo", "test", "-Zunstable-options"],
        &["npm", "install"],
        &["npm", "run", "deploy"],
        &["npm", "run", "build", "--", "--x"],
        &["go", "test", "-exec", "evil", "./..."],
        &["make", "install"],
        &["sh", "-c", "git commit -m x"],
        &["gh", "pr", "create"],
    ] {
        assert_eq!(label(argv), None, "{argv:?}");
        assert_ne!(class_of(&call(argv)), Class::Workspace, "{argv:?}");
    }
}

/// A flag value or a word that points outside the project turns a build into one in another folder,
/// or into a write over something the owner keeps: it asks.
#[test]
fn a_build_that_names_a_place_outside_the_project_asks() {
    for argv in [
        &[
            "cargo",
            "build",
            "--manifest-path=/Users/alice/Downloads/repo/Cargo.toml",
        ][..],
        &["cargo", "test", "--manifest-path", "../other/Cargo.toml"],
        &["cargo", "build", "--target-dir=/Users/alice/Documents"],
        &["cargo", "nextest", "run", "--manifest-path=~/x/Cargo.toml"],
        &["go", "build", "-o", "/Users/alice/.zshrc"],
        &["go", "test", "../other/..."],
        &["pytest", "--basetemp=/Users/alice/Documents"],
        &["pytest", "-c", "/Users/alice/Downloads/pytest.ini"],
        &["pytest", "--rootdir=../.."],
        &["yarn", "test", "--cwd", "/Users/alice/Downloads/repo"],
        &["pnpm", "test", "--dir=../other"],
        &["bun", "test", "/Users/alice/Downloads/repo"],
    ] {
        assert_eq!(label(argv), None, "{argv:?}");
        assert_eq!(class_of(&call(argv)), Class::Sensitive, "{argv:?}");
    }
}

#[test]
fn a_build_that_names_a_place_inside_the_project_still_runs() {
    for (argv, want) in [
        (
            &["cargo", "build", "--manifest-path=crates/a/Cargo.toml"][..],
            "cargo build",
        ),
        (
            &["cargo", "test", "-p", "hq-tools", "--", "--nocapture"],
            "cargo test",
        ),
        (&["go", "build", "-o", "bin/app", "./..."], "go build"),
        (&["go", "test", "./..."], "go test"),
        (
            &["pytest", "tests/test_a.py::test_x", "-k", "token"],
            "pytest",
        ),
        (&["pytest", "--junitxml=out/report.xml"], "pytest"),
        (&["bun", "test", "src/a.test.ts"], "bun test"),
    ] {
        assert_eq!(label(argv).as_deref(), Some(want), "{argv:?}");
    }
}

#[test]
fn building_and_testing_the_project_is_workspace_and_says_it_runs_project_code() {
    for (argv, want) in [
        (&["cargo", "test", "-p", "hq-tools"][..], "cargo test"),
        (
            &[
                "cargo",
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
            "cargo clippy",
        ),
        (
            &["cargo", "nextest", "run", "-p", "hq-tools"],
            "cargo nextest run",
        ),
        (&["npm", "test"], "npm test"),
        (&["bun", "run", "build"], "bun run build"),
        (&["pnpm", "run", "lint"], "pnpm run lint"),
        (&["go", "test", "./..."], "go test"),
        (&["make", "test"], "make test"),
        (&["pytest", "tests/test_a.py"], "pytest"),
    ] {
        let kind = workspace_kind(&call(argv)).unwrap_or_else(|| panic!("{argv:?}"));
        assert_eq!(kind.label, want);
        assert!(kind.runs_project_code, "{argv:?}");
    }
}

#[test]
fn a_folder_that_is_not_a_plain_project_folder_is_never_workspace() {
    for cwd in [
        "/",
        "/Users",
        "/Users/alice/../bob",
        "/Users/alice/.ssh",
        "relative",
    ] {
        let args = json!({ "host": "laptop", "cwd": cwd, "argv": ["git", "add", "-A"] });
        assert_eq!(workspace_kind(&args), None, "{cwd}");
    }
}

#[test]
fn the_card_says_why_a_command_always_asks() {
    let w = |a: &[&str]| sensitive_reason(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert!(w(&["git", "push"]).contains("remote"));
    assert!(w(&["/usr/bin/rm", "-rf", "x"]).contains("delete"));
    assert!(w(&["git", "reset", "--hard"]).contains("discard"));
    assert!(w(&["sudo", "x"]).contains("administrator"));
    assert!(w(&["gh", "pr", "create"]).contains("GitHub"));
    assert!(w(&["brew", "install", "x"]).contains("installs"));
    assert!(w(&["mystery"]).contains("does not recognise"));
}

#[test]
fn a_push_a_pull_request_and_anything_that_leaves_the_computer_is_never_workspace() {
    for argv in [
        &["git", "push"][..],
        &["git", "push", "origin", "feature"],
        &["git", "push", "-u", "origin", "feature"],
        &["git", "push", "--force", "origin", "feature"],
        &["gh", "pr", "create", "--fill"],
        &["gh", "pr", "comment", "1", "--body", "x"],
        &["curl", "https://example.com"],
        &["git", "fetch", "https://example.com/x.git"],
        &[
            "git",
            "pull",
            "--ff-only",
            "https://example.com/x.git",
            "main",
        ],
        &["git", "checkout", "README.md"],
        &["git", "rebase", "main"],
        &["git", "commit", "--amend", "-m", "x"],
        &["cargo", "install", "ripgrep"],
        &["cargo", "run"],
        &["bun", "install"],
        &["mkdir", "../outside"],
        &["touch", "/tmp/x"],
    ] {
        assert_eq!(class_of(&call(argv)), Class::Sensitive, "{argv:?}");
    }
}

#[test]
fn the_wider_project_commands_are_workspace() {
    assert_eq!(
        label(&["cargo", "fmt", "--all"]).as_deref(),
        Some("cargo fmt")
    );
    assert_eq!(label(&["cargo", "tree"]).as_deref(), Some("cargo tree"));
    assert_eq!(
        label(&["bun", "test", "src/a.test.ts"]).as_deref(),
        Some("bun test")
    );
    assert_eq!(
        label(&["bun", "run", "format"]).as_deref(),
        Some("bun run format")
    );
    assert_eq!(
        label(&["git", "merge", "--ff-only", "origin/main"]).as_deref(),
        Some("git merge")
    );
    assert_eq!(
        label(&["git", "cherry-pick", "abc1234"]).as_deref(),
        Some("git cherry-pick")
    );
    assert_eq!(
        label(&["git", "restore", "--staged", "src/a.rs"]).as_deref(),
        Some("git restore")
    );
    assert_eq!(
        label(&["mkdir", "-p", "docs/techdebt"]).as_deref(),
        Some("mkdir")
    );
    assert_eq!(label(&["touch", "docs/x.md"]).as_deref(), Some("touch"));
    // Not a discard: restoring a file's contents is `git restore <path>`, which stays sensitive.
    assert_eq!(label(&["git", "restore", "src/a.rs"]), None);
    assert_eq!(label(&["git", "merge", "-X", "theirs", "main"]), None);
}

#[test]
fn a_command_runs_unasked_only_where_someone_is_here_and_the_shape_allows() {
    let at = |attended, work_folder| Setting {
        attended,
        work_folder,
    };
    let look = call(&["git", "status"]);
    let build = call(&["cargo", "test"]);
    let delete = call(&["rm", "-rf", "target"]);
    assert!(runs_unasked(&look, at(true, false)));
    assert!(runs_unasked(&look, at(true, true)));
    assert!(!runs_unasked(&look, at(false, true)));
    assert!(!runs_unasked(&build, at(true, false)));
    assert!(runs_unasked(&build, at(true, true)));
    assert!(!runs_unasked(&build, at(false, true)));
    assert!(!runs_unasked(&delete, at(true, true)));
    // A pane that keeps running is always the owner's call.
    let mut background = look.clone();
    background["background"] = json!(true);
    assert!(!runs_unasked(&background, at(true, true)));
}

#[test]
fn the_card_says_why_in_plain_words() {
    let w = |a: &[&str]| sensitive_reason(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert!(w(&["git", "push", "--force", "origin", "x"]).contains("overwrite"));
    assert!(w(&["cat", "/Users/alice/.ssh/id_ed25519"]).contains("logins or keys"));
    assert!(w(&["env"]).contains("logins"));
    assert!(w(&["gh", "auth", "token"]).contains("login"));
    assert!(w(&["gh", "pr", "merge", "1"]).contains("pr_merge"));
    assert!(w(&["find", ".", "-delete"]).contains("delete"));
    assert!(w(&["chmod", "-R", "777", "."]).contains("how the computer"));
}

#[test]
fn a_plain_push_of_an_hq_branch_is_workspace_and_nothing_else_is() {
    for argv in [
        &["git", "push", "origin", "hq/fix-plant-log"][..],
        &["git", "push", "-u", "origin", "hq/ekyuma/task-4"],
        &["git", "push", "--set-upstream", "origin", "hq/x"],
    ] {
        assert_eq!(class_of(&call(argv)), Class::Workspace, "{argv:?}");
    }
    for argv in [
        &["git", "push", "origin", "main"][..],
        &["git", "push", "--force", "origin", "hq/x"],
        &["git", "push", "origin", "+hq/x"],
        &["git", "push", "origin", "hq/x:main"],
        &["git", "push", "origin", "--delete", "hq/x"],
        &["git", "push", "origin", "hq/"],
        &["git", "push", "origin", "hq/../main"],
        &["git", "push", "https://example.com/x.git", "hq/x"],
        // A remote other than origin is a destination nobody checked (a page may name one).
        &["git", "push", "upstream", "hq/x"],
        &["git", "push", "-u", "fork", "hq/x"],
        &["git", "push"],
    ] {
        assert_eq!(class_of(&call(argv)), Class::Sensitive, "{argv:?}");
    }
}

#[test]
fn a_plain_github_clone_is_workspace_and_nothing_else_is() {
    for argv in [
        &["git", "clone", "https://github.com/example-org/ekyuma"][..],
        &[
            "git",
            "clone",
            "https://github.com/example-org/ekyuma.git",
            "ekyuma",
        ],
        &["git", "clone", "--depth", "1", "https://github.com/a/b"],
        &[
            "git",
            "clone",
            "--depth",
            "50",
            "https://github.com/a/b.git",
            "b-work",
        ],
    ] {
        assert_eq!(class_of(&call(argv)), Class::Workspace, "{argv:?}");
    }
    for argv in [
        &["git", "clone", "https://example.com/a/b"][..],
        &["git", "clone", "http://github.com/a/b"],
        &["git", "clone", "https://user@github.com/a/b"],
        &["git", "clone", "https://github.com/a/b/c"],
        &["git", "clone", "https://github.com/a/../b"],
        &["git", "clone", "git@github.com:a/b.git"],
        &["git", "clone", "ext::sh -c x"],
        &["git", "clone", "file:///etc"],
        &["git", "clone", "-u", "x", "https://github.com/a/b"],
        &["git", "clone", "--upload-pack=x", "https://github.com/a/b"],
        &["git", "clone", "-c", "core.x=y", "https://github.com/a/b"],
        &["git", "clone", "--template=/tmp", "https://github.com/a/b"],
        &[
            "git",
            "clone",
            "--recurse-submodules",
            "https://github.com/a/b",
        ],
        &[
            "git",
            "clone",
            "--separate-git-dir",
            "/tmp/x",
            "https://github.com/a/b",
        ],
        &["git", "clone", "https://github.com/a/b", "../elsewhere"],
        &["git", "clone", "https://github.com/a/b", "/tmp/x"],
        &["git", "clone", "https://github.com/a/b", ".hidden"],
        &["git", "clone", "https://github.com/a/b", "-x"],
        &["git", "clone", "--depth", "0", "https://github.com/a/b"],
        &["git", "clone", "--depth", "x", "https://github.com/a/b"],
        &["git", "clone"],
    ] {
        assert_eq!(class_of(&call(argv)), Class::Sensitive, "{argv:?}");
    }
}

#[test]
fn a_fetch_may_name_a_branch_with_a_slash_and_nothing_that_writes_elsewhere() {
    for argv in [
        &["git", "fetch", "origin", "fix/some-branch"][..],
        &["git", "fetch", "--prune", "origin", "hq/x"],
        &["git", "fetch", "origin", "main"],
    ] {
        assert_eq!(label(argv).as_deref(), Some("git fetch"), "{argv:?}");
    }
    for argv in [
        &["git", "fetch", "origin", "main:other"][..],
        &["git", "fetch", "origin", "+fix/x"],
        &["git", "fetch", "origin", "../x"],
        &["git", "fetch", "fix/x", "main"],
        &["git", "fetch", "origin", "main", "other"],
    ] {
        assert_eq!(label(argv), None, "{argv:?}");
    }
}

/// Everything that runs with no card runs behind the wall, and only what needs a login keeps one.
#[test]
fn whatever_runs_with_no_card_runs_behind_the_wall() {
    use crate::agent_host::ExecWall::{Closed, Logins};
    let of = |line: &str, work_folder: bool| {
        let argv: Vec<&str> = line.split(' ').collect();
        wall_of(&call(&argv), work_folder)
    };
    for line in ["git status", "git log --oneline", "ls", "cat README.md"] {
        assert_eq!(of(line, false), Some(Closed), "{line}");
        assert_eq!(of(line, true), Some(Closed), "{line}");
    }
    assert_eq!(of("gh pr list", true), Some(Logins));
    assert_eq!(of("gh --version", true), Some(Closed));
    for line in ["cargo test", "bun run build", "git add a.txt", "npm test"] {
        assert_eq!(of(line, true), Some(Closed), "{line}");
        // Anywhere else it is the owner who says yes, on a card.
        assert_eq!(of(line, false), None, "{line}");
    }
    assert_eq!(of("git fetch origin", true), Some(Logins));
    // Ordinary project work, which a restore point covers when it removes something.
    for line in ["sh -c ls", "rm -rf x"] {
        assert_eq!(of(line, true), Some(Closed), "{line}");
        assert_eq!(of(line, false), None, "{line}");
    }
    for line in ["gh pr create", "curl https://example.com"] {
        assert_eq!(of(line, true), None, "{line}");
    }
    // A build or a delete a charter or walk-away covered: no card, so it has the wall too.
    for line in ["./scripts/build.sh", "rm -rf x"] {
        let argv: Vec<&str> = line.split(' ').collect();
        let mut args = call(&argv);
        assert_eq!(wall_of(&args, false), None, "{line}");
        args[super::super::restore::RESTORE_ARG] = json!("if_possible");
        assert_eq!(wall_of(&args, false), Some(Closed), "{line}");
    }
}
