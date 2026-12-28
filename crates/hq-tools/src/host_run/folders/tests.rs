use serde_json::{Value, json};

use super::{cut, only};
use crate::host_run::everyday::{FULL_ARG, as_its_own_call};

const HQ: &str = "/Users/alice/Documents/HQ";

fn on(cwd: &str, argv: &[&str]) -> Value {
    json!({ "host": "laptop", "cwd": cwd, "argv": argv })
}

#[test]
fn a_folder_is_made_or_an_empty_one_removed() {
    for (cwd, argv) in [
        (HQ, &["rmdir", "old run 2026-01-02 0900"][..]),
        (
            HQ,
            &[
                "rmdir",
                "/Users/alice/Documents/HQ/a b",
                "/Users/alice/Documents/HQ/c",
            ],
        ),
        (HQ, &["mkdir", "-p", "reports/2026"]),
        ("/Users/alice", &["mkdir", "scratch"]),
        ("/", &["/bin/rmdir", "/tmp/hq-run-1"]),
        ("/private/tmp", &["mkdir", "work"]),
    ] {
        assert!(only(&on(cwd, argv)), "{argv:?} in {cwd}");
    }
}

#[test]
fn anything_more_or_somewhere_else_is_the_owners() {
    for (cwd, argv) in [
        (HQ, &["rm", "-r", "old"][..]),
        (HQ, &["rmdir", "-p", "a/b"]),
        (HQ, &["mkdir", "-m", "777", "open"]),
        (HQ, &["mkdir", "-p"]),
        (HQ, &["rmdir", "../../.ssh"]),
        (HQ, &["mkdir", ".claude"]),
        (HQ, &["rmdir", "."]),
        (HQ, &["mkdir", "~/x"]),
        (HQ, &["rmdir", "/Users/alice"]),
        (HQ, &["rmdir", "/Users/alice/Library/Mail"]),
        (HQ, &["mkdir", "/etc/x"]),
        (HQ, &["rmdir", "/tmp"]),
        ("/Users/alice", &["mkdir", "Library/LaunchAgents/x"]),
        ("/etc", &["mkdir", "x"]),
    ] {
        assert!(!only(&on(cwd, argv)), "{argv:?} in {cwd}");
    }
    let mut full = on(HQ, &["rmdir", "old"]);
    full[FULL_ARG] = true.into();
    assert!(!only(&full));
}

#[test]
fn a_line_is_cut_where_commands_end() {
    assert_eq!(
        cut("rmdir 'a; b' 'c d'; ls */.git 2>&1 | head -30 && echo \"x|y\""),
        Some(vec![
            "rmdir 'a; b' 'c d'",
            "ls */.git 2>&1",
            "head -30",
            "echo \"x|y\""
        ])
    );
    for line in [
        "echo $X; rmdir a",
        "ls # ; rmdir a",
        "echo 'open",
        "(rmdir a)",
    ] {
        assert_eq!(cut(line), None, "{line}");
    }
}

/// A line that removes empty folders and then looks around with a glob: nobody is asked, the model
/// is told to make two calls, and each of those needs no card.
#[test]
fn a_line_that_removes_a_folder_among_looks_is_sent_back() {
    let line = "rmdir '/Users/alice/Documents/HQ/run 1822' '/Users/alice/Documents/HQ/meta 1822'; \
                ls -d /Users/alice/*/.git /Users/alice/Documents/*/.git 2>/dev/null | head -30";
    let how = as_its_own_call(&on(HQ, &["sh", "-c", line])).expect("sent back");
    assert!(
        how.contains(
            r#"["rmdir","/Users/alice/Documents/HQ/run 1822","/Users/alice/Documents/HQ/meta 1822"]"#
        ),
        "{how}"
    );
    let mut full = on(HQ, &["sh", "-c", line]);
    full[FULL_ARG] = true.into();
    assert_eq!(as_its_own_call(&full), None);
    for line in [
        "rmdir old; git push",
        "rmdir old; rm -rf other",
        "rmdir /etc/x; ls",
        "rmdir old > log.txt",
        "cd sub && rmdir old; ls *",
        "if false; then rmdir old; fi",
        "ls * | head",
    ] {
        assert_eq!(
            as_its_own_call(&on(HQ, &["sh", "-c", line])),
            None,
            "{line}"
        );
    }
}
