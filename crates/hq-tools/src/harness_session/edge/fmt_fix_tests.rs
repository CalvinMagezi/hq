use super::*;

const BEFORE: &str = "use std::{fmt, collections::HashMap};\n\n\nfn  main( ) {\n    let x=1;   \n\n    println!(\"see https://example.com {}\", x);\n}\n";
const AFTER: &str = "use std::{collections::HashMap, fmt};\n\nfn main() {\n    let x = 1;\n\n    println!(\"see https://example.com {}\", x);\n}\n";
// What `rustfmt --check` prints for BEFORE, as a CI job log carries it.
const CHECK: &str = "Diff in /home/runner/work/app/app/src/a.rs:1:\n-use std::{fmt, collections::HashMap};\n+use std::{collections::HashMap, fmt};\n \n-\n-fn  main( ) {\n-    let x=1;   \n+fn main() {\n+    let x = 1;\n \n     println!(\"see https://example.com {}\", x);\n }\n##[error]Process completed with exit code 1.\n";

fn checkout(path: &str, text: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    dir
}

fn read(dir: &tempfile::TempDir, path: &str) -> String {
    std::fs::read_to_string(dir.path().join(path)).unwrap()
}

#[test]
fn a_rustfmt_check_is_applied_exactly_to_the_file_the_session_changed() {
    let dir = checkout("src/a.rs", BEFORE);
    let done = apply(dir.path(), &["src/a.rs".into()], &parse(CHECK)).unwrap();
    assert_eq!(done, vec!["src/a.rs"]);
    assert_eq!(read(&dir, "src/a.rs"), AFTER);
}

#[test]
fn two_hunks_of_one_file_keep_their_line_numbers() {
    let before = "fn a() {\n\n\n    let x=1;\n}\nfn b() {}\nfn c() {}\nfn d() {\n    let y=2;\n}\n";
    let log = "Diff in /r/src/a.rs at line 1:\n fn a() {\n-\n-\n-    let x=1;\n+    let x = 1;\n }\nDiff in /r/src/a.rs at line 8:\n fn d() {\n-    let y=2;\n+    let y = 2;\n }\n \n";
    let dir = checkout("src/a.rs", before);
    apply(dir.path(), &["src/a.rs".into()], &parse(log)).unwrap();
    assert_eq!(
        read(&dir, "src/a.rs"),
        "fn a() {\n    let x = 1;\n}\nfn b() {}\nfn c() {}\nfn d() {\n    let y = 2;\n}\n"
    );
}

#[test]
fn a_git_diff_from_a_dart_format_step_is_applied() {
    let log = "diff --git a/lib/a.dart b/lib/a.dart\nindex 1..2 100644\n--- a/lib/a.dart\n+++ b/lib/a.dart\n@@ -1,3 +1,5 @@\n void main() {\n-  print(add(1,2));\n+  print(\n+    add(1, 2),\n+  );\n }\n##[error]Process completed with exit code 1.\n";
    let dir = checkout("lib/a.dart", "void main() {\n  print(add(1,2));\n}\n");
    apply(dir.path(), &["lib/a.dart".into()], &parse(log)).unwrap();
    assert_eq!(
        read(&dir, "lib/a.dart"),
        "void main() {\n  print(\n    add(1, 2),\n  );\n}\n"
    );
}

#[test]
fn a_printed_diff_that_changes_code_is_refused() {
    for (old, new) in [
        ("    let admin = false;", "    let admin = true;"),
        ("    check(user);", "    // check(user);"),
        ("    a(); b();", "    b(); a();"),
        ("    // note\n-    run();", "    // note run();"),
        ("    let s = \"a b\";", "    let s = \"a  b\";"),
    ] {
        let before = format!("fn f() {{\n{}\n}}\n", old.replace("\n-", "\n"));
        let log = format!("Diff in /r/src/a.rs:2:\n-{old}\n+{new}\n");
        let dir = checkout("src/a.rs", &before);
        assert!(
            apply(dir.path(), &["src/a.rs".into()], &parse(&log)).is_err(),
            "{new}"
        );
        assert_eq!(read(&dir, "src/a.rs"), before);
    }
}

#[test]
fn nothing_is_written_unless_every_hunk_fits_a_changed_file() {
    let dir = checkout("src/a.rs", BEFORE);
    std::fs::write(dir.path().join("src/b.rs"), "fn  b() {}\n").unwrap();
    let other = format!("{CHECK}Diff in /r/src/b.rs:1:\n-fn  b() {{}}\n+fn b() {{}}\n");
    assert!(apply(dir.path(), &["src/a.rs".into()], &parse(&other)).is_err());
    let stale = format!("{CHECK}Diff in /r/src/a.rs:4:\n-fn  gone() {{}}\n+fn gone() {{}}\n");
    assert!(apply(dir.path(), &["src/a.rs".into()], &parse(&stale)).is_err());
    assert_eq!(read(&dir, "src/a.rs"), BEFORE);
}

#[test]
fn python_and_an_empty_report_are_left_to_the_model() {
    let dir = checkout("a.py", "x=1\n");
    let log = "--- a.py\n+++ a.py\n@@ -1 +1 @@\n-x=1\n+x = 1\n";
    assert!(apply(dir.path(), &["a.py".into()], &parse(log)).is_err());
    assert!(parse("Changed lib/a.dart\nFormatted 4 files (1 changed)\n").is_empty());
    // A log cut in the middle of a hunk gives no hunk at all.
    assert!(parse("+++ b/a.rs\n@@ -1,3 +1,3 @@\n fn a() {\n").is_empty());
}

#[test]
fn the_printed_path_finds_the_changed_file_and_only_that() {
    let changed = vec!["crates/x/src/lib.rs".to_string(), "src/lib.rs".to_string()];
    let find = |p| resolve(p, &changed);
    assert_eq!(
        find("/home/runner/work/a/a/crates/x/src/lib.rs"),
        Some("crates/x/src/lib.rs")
    );
    assert_eq!(find("D:\\a\\a\\a\\src\\lib.rs"), Some("src/lib.rs"));
    assert_eq!(find("x/src/lib.rs"), Some("crates/x/src/lib.rs"));
    assert_eq!(find("src/main.rs"), None);
}

#[test]
fn a_hunk_that_starts_inside_a_string_or_follows_a_quote_character_is_read_in_context() {
    // The context begins in the middle of a string, and `'"'` is a character, not a string.
    let before = "fn f() {\n    let s = r#\"a\n  \"b\" \"#;\n  g('\"',  s);\n}\n";
    let log = "Diff in /r/src/a.rs:3:\n   \"b\" \"#;\n-  g('\"',  s);\n+    g('\"', s);\n }\n \n";
    let dir = checkout("src/a.rs", before);
    apply(dir.path(), &["src/a.rs".into()], &parse(log)).unwrap();
    assert_eq!(
        read(&dir, "src/a.rs"),
        "fn f() {\n    let s = r#\"a\n  \"b\" \"#;\n    g('\"', s);\n}\n"
    );
}
