use super::*;
use serde_json::json;

fn call(cwd: &str, argv: &[&str]) -> Value {
    json!({ "host": "laptop", "cwd": cwd, "argv": argv })
}

fn kind(argv: &[&str]) -> Option<Kind> {
    classify(&call("/Users/alice/project", argv))
}

#[test]
fn the_shapes_that_run_without_a_card() {
    for (argv, want) in [
        (&["which", "gh"][..], Kind::Static),
        (&["which", "widgetctl", "git"], Kind::Static),
        (&["widgetctl", "--version"], Kind::Static),
        (&["gh", "-V"], Kind::Static),
        (&["widgetctl", "--help"], Kind::Static),
        (&["gh", "pr", "--help"], Kind::Static),
        (&["gh", "pr", "view", "-h"], Kind::Static),
        (&["python3", "--version"], Kind::Static),
        (&["ls"], Kind::Reads),
        (&["ls", "-la", "src"], Kind::Reads),
        (&["cat", "README.md", "docs/a.md"], Kind::Reads),
        (&["head", "-n", "20", "README.md"], Kind::Reads),
        (&["head", "-5", "README.md"], Kind::Reads),
        (&["git", "status"], Kind::Reads),
        (&["git", "status", "-sb"], Kind::Reads),
        (&["git", "log", "--oneline", "-n", "5"], Kind::Reads),
        (&["git", "log", "-5", "main..HEAD"], Kind::Reads),
        (&["git", "log", "--stat", "--", "src/main.rs"], Kind::Reads),
        (&["git", "diff"], Kind::Reads),
        (&["git", "diff", "--stat", "--cached"], Kind::Reads),
        (&["git", "diff", "HEAD~1", "--", "src"], Kind::Reads),
        (&["gh", "auth", "status"], Kind::Reads),
        (
            &["gh", "pr", "view", "12", "--json", "state,title"],
            Kind::Reads,
        ),
        (&["gh", "pr", "view", "12", "--comments"], Kind::Reads),
        (
            &["gh", "pr", "list", "--state", "open", "--limit=10"],
            Kind::Reads,
        ),
        (&["gh", "pr", "status"], Kind::Reads),
        (&["gh", "pr", "checks", "12"], Kind::Reads),
        (&["gh", "pr", "diff", "12"], Kind::Reads),
        (&["gh", "issue", "list", "-R", "owner/repo"], Kind::Reads),
        (&["gh", "run", "view", "123", "--log-failed"], Kind::Reads),
        (&["gh", "repo", "view", "owner/repo"], Kind::Reads),
    ] {
        assert_eq!(kind(argv), Some(want), "{argv:?}");
    }
}

#[test]
fn anything_else_keeps_its_card() {
    for argv in [
        &["rm", "-rf", "x"][..],
        &["gh", "pr", "merge", "12"],
        &["gh", "pr", "view", "12", "--web"],
        &["gh", "pr", "view", "12", "--jq", ".title"],
        &["gh", "pr", "create"],
        &["gh", "api", "repos/o/r"],
        &["gh", "repo", "delete", "o/r"],
        &["gh", "pr", "close", "12"],
        &["gh", "auth", "token"],
        &["gh", "extension", "list"],
        &["git", "push"],
        &["git", "commit", "-m", "x"],
        &["git", "checkout", "main"],
        &["git", "status", "--ignore-submodules=none"],
        &["git", "log", "--output=out.txt"],
        &["git", "log", "-n", "0"],
        &["git", "log", "-n", "9999"],
        &["git", "diff", "--no-index", "a", "b"],
        &["git", "diff", "--ext-diff"],
        &["git", "diff", "/etc/passwd"],
        &["git", "diff", "../other"],
        &["git", "log", "@{1}"],
        &["git", "diff", "a", "b", "c"],
        &["git", "log", "--", "../x"],
        &["git", "-c", "core.pager=sh", "status"],
        &["cat"],
        &["cat", "-"],
        &["cat", "-n", "a"],
        &["cat", "/etc/passwd"],
        &["cat", "../secret"],
        &["cat", "~/notes"],
        &["cat", "a b"],
        &["cat", ".env"],
        &["cat", ".ssh/id_rsa"],
        &["cat", "config/private_key.txt"],
        &["cat", "server.pem"],
        &["cat", "a;b"],
        &["cat", "a|b"],
        &["cat", "a>b"],
        &["cat", "$HOME"],
        &["cat", "`x`"],
        &["cat", "*.md"],
        &["cat", "a", "b", "c", "d", "e", "f", "g", "h", "i"],
        &["head", "-n", "0", "a"],
        &["head", "-n", "x", "a"],
        &["head", "-n", "5"],
        &["ls", "-R", "/"],
        &["ls", "--color", "x"],
        &["ls", ".."],
        &["ls", "../.."],
        &["which"],
        &["which", "-a", "gh"],
        &["which", "a/b"],
        &["sh", "-c", "which gh"],
        &["sh", "--version"],
        &["env", "--help"],
        &["sudo", "--version"],
        &["npx", "--help"],
        &["xargs", "--help"],
        &["python3", "tool", "--help"],
        &["node", "script", "--help"],
        &["cargo", "run", "--help"],
        &["gh", "extension", "exec", "--help"],
        &["./widgetctl", "--version"],
        &["/usr/bin/widgetctl", "--version"],
        &["widgetctl", "--version", "--help"],
        &["widgetctl", "a", "b", "c", "--help"],
        &["widgetctl", "Sub", "--help"],
        &[".hidden", "--version"],
        &["--version"],
        &["widgetctl", "--versio\u{6e}\n"],
    ] {
        assert_eq!(kind(argv), None, "{argv:?}");
    }
}

#[test]
fn file_reads_only_run_in_a_folder_that_could_be_a_project() {
    for cwd in [
        "/",
        "/Users",
        "relative",
        "/Users/alice/.ssh",
        "/Users/alice/.aws/x",
        "/a/../etc",
        "/x/.git",
    ] {
        assert_eq!(classify(&call(cwd, &["ls"])), None, "{cwd}");
        assert_eq!(classify(&call(cwd, &["git", "status"])), None, "{cwd}");
    }
    // A version or a help text reads no file, so any folder will do.
    assert_eq!(
        classify(&call("/tmp", &["gh", "--version"])),
        Some(Kind::Static)
    );
    assert_eq!(
        classify(&call("/Users/alice/project", &["ls"])),
        Some(Kind::Reads)
    );
}

#[test]
fn a_non_string_word_is_not_a_probe() {
    assert_eq!(classify(&json!({"cwd": "/a/b", "argv": ["gh", 12]})), None);
    assert_eq!(classify(&json!({"cwd": "/a/b", "argv": []})), None);
    assert_eq!(classify(&json!({"cwd": "/a/b"})), None);
}

#[test]
fn git_is_told_not_to_run_what_the_repository_names() {
    let argv: Vec<String> = ["git", "diff", "--stat"].map(String::from).into();
    let safe = safe_argv(&argv);
    assert_eq!(safe[0], "git");
    for want in [
        "core.fsmonitor=false",
        "core.hooksPath=/dev/null",
        "--no-optional-locks",
        "--no-ext-diff",
        "--no-textconv",
        "--stat",
    ] {
        assert!(safe.iter().any(|w| w == want), "{want}: {safe:?}");
    }
    assert!(safe.iter().position(|w| w == "diff") < safe.iter().position(|w| w == "--no-ext-diff"));
    let status: Vec<String> = ["git", "status"].map(String::from).into();
    assert!(!safe_argv(&status).iter().any(|w| w == "--no-ext-diff"));
    let other: Vec<String> = ["gh", "pr", "view"].map(String::from).into();
    assert_eq!(safe_argv(&other), other);
}

#[test]
fn secret_names() {
    for name in [
        ".ssh",
        ".AWS",
        ".env",
        ".env.local",
        "id_rsa",
        "id_ed25519.pub",
        "a.pem",
        "my-token.txt",
        "secrets.yml",
        "Password.md",
        ".git",
        ".config",
    ] {
        assert!(sensitive_name(name), "{name}");
    }
    for name in ["src", "README.md", "library", "tokenizer.rs"] {
        // "tokenizer" holds the word token: a false alarm is the cheap side of this list.
        if name == "tokenizer.rs" {
            assert!(sensitive_name(name));
        } else {
            assert!(!sensitive_name(name), "{name}");
        }
    }
}
