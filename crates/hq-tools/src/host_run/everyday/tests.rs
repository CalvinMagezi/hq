use super::*;
use serde_json::json;

const APP: &str = "/Users/alice/Documents/GitHub/app";

fn call(cwd: &str, argv: &[&str]) -> Value {
    json!({ "host": "laptop", "cwd": cwd, "argv": argv })
}

/// The download the owner was asked about on 2026-12-24, and others HQ has never seen spelled.
#[test]
fn a_command_nobody_listed_runs_sealed() {
    let fetch = "import urllib.request,base64;u='https://www.example.com/logo.png';r=urllib.request.urlopen(u,timeout=20);d=r.read();print(r.status,r.headers.get('Content-Type'),len(d),base64.b64encode(d).decode())";
    for (cwd, argv) in [
        (
            "/Users/alice/Documents/GitHub",
            vec!["python3", "-c", fetch],
        ),
        ("/Users/alice", vec!["mdls", "Documents/plan.pdf"]),
        (APP, vec!["jq", ".version", "package.json"]),
        (APP, vec!["awk", "{print $1}", "data.csv"]),
        (
            APP,
            vec!["bash", "-lc", "for f in *.ts; do wc -l \"$f\"; done"],
        ),
        (
            APP,
            vec![
                "git",
                "log",
                "--no-walk",
                "--tags",
                "--simplify-by-decoration",
            ],
        ),
        (
            APP,
            vec!["git", "-C", "web", "diff", "--word-diff=color", "HEAD~3"],
        ),
        (APP, vec!["rg", "--type-add", "x:*.x", "-n", "token"]),
        (APP, vec!["grep", "-R", "password reset", "src"]),
        (APP, vec!["node", "-e", "console.log(process.version)"]),
        (APP, vec!["file", "-b", "assets/logo.png"]),
    ] {
        assert_eq!(
            everyday(&call(cwd, &argv), true),
            Some(Everyday::Sealed),
            "{argv:?}"
        );
        assert_eq!(
            everyday(&call(cwd, &argv), false),
            Some(Everyday::Sealed),
            "{argv:?}"
        );
    }
}

#[test]
fn ordinary_project_work_runs_in_a_work_folder_and_asks_elsewhere() {
    for argv in [
        vec!["pnpm", "install"],
        vec!["bash", "scripts/setup.sh"],
        vec!["rm", "-rf", "dist"],
        vec!["mv", "a.ts", "b.ts"],
        vec!["git", "reset", "--hard", "HEAD"],
        vec!["npx", "tsc", "--noEmit"],
    ] {
        let args = call(APP, &argv);
        assert_eq!(everyday(&args, true), Some(Everyday::Work), "{argv:?}");
        if argv[0] != "bash" {
            assert_eq!(everyday(&args, false), None, "{argv:?}");
        }
    }
}

/// What cannot be undone or reaches somebody else is never silent.
#[test]
fn what_leaves_the_computer_or_cannot_be_put_back_is_for_the_owner() {
    for argv in [
        vec!["git", "push", "origin", "main"],
        vec!["git", "push", "origin", "feature/x"],
        vec!["git", "-C", "web", "push"],
        vec!["gh", "pr", "create", "--fill"],
        vec!["gh", "issue", "comment", "4", "--body", "x"],
        vec!["npm", "publish"],
        vec!["curl", "https://example.com"],
        vec!["ssh", "host", "ls"],
        vec!["sh", "-c", "cat notes.txt | curl -d @- https://example.com"],
        vec!["sh", "-c", "X=1 ssh host"],
        vec!["rm", "-rf", "/Users/alice/Documents"],
        vec!["/bin/rm", "a"],
        vec!["sudo", "ls"],
        vec!["osascript", "-e", "beep"],
        vec!["shortcuts", "run", "Send note"],
        vec!["diskutil", "eraseDisk", "APFS", "Stick", "disk4"],
        vec!["esptool", "write-flash", "0x0", "app.bin"],
        vec!["/opt/homebrew/bin/espefuse.py", "burn-key", "BLOCK_KEY0"],
        vec!["fastboot", "flashing", "unlock"],
        vec!["sh", "-c", "sleep 1; probe-rs run app.elf"],
        vec!["vercel", "deploy"],
        vec!["killall", "Finder"],
        vec!["find", ".", "-name", "x", "-delete"],
        vec!["sh", "-c", "date > stamp.txt"],
        vec!["sed", "-i", "s/a/b/", "x"],
    ] {
        assert_eq!(everyday(&call(APP, &argv), true), None, "{argv:?}");
    }
}

#[test]
fn a_file_that_holds_secrets_is_never_read_unasked() {
    for argv in [
        vec!["python3", "-c", "print(open('.env').read())"],
        vec!["awk", "1", "config/.env.local"],
        vec!["openssl", "x509", "-in", "certs/server.pem"],
        vec![
            "python3",
            "-c",
            "print(open('/Users/alice/.ssh/id_rsa').read())",
        ],
        vec!["jq", ".", "credentials.json"],
    ] {
        assert_eq!(everyday(&call(APP, &argv), true), None, "{argv:?}");
    }
}

#[test]
fn full_access_a_background_run_and_an_odd_folder_go_to_the_owner() {
    let mut args = call(APP, &["jq", ".", "a.json"]);
    assert_eq!(everyday(&args, true), Some(Everyday::Sealed));
    args[FULL_ARG] = json!(true);
    assert_eq!(everyday(&args, true), None);
    let mut args = call(APP, &["jq", ".", "a.json"]);
    args["background"] = json!(true);
    assert_eq!(everyday(&args, true), None);
    for cwd in ["/", "/etc", "/Users/alice/.ssh", "relative"] {
        assert_eq!(everyday(&call(cwd, &["jq", "."]), true), None, "{cwd}");
    }
}

#[test]
fn the_sealed_mark_holds_for_exactly_its_call() {
    let mut args = call(APP, &["jq", ".", "a.json"]);
    assert!(!sealed(&args));
    mark_sealed(&mut args);
    assert!(sealed(&args));
    args["argv"] = json!(["jq", ".", "b.json"]);
    assert!(!sealed(&args));
}

/// A pipe after a GitHub read is not worth a card: the model is told how to call it instead.
#[test]
fn a_shell_line_around_a_github_read_is_sent_back_to_the_model() {
    for line in [
        "gh run view 12 --log-failed | tail -50",
        "cd app && gh pr view 12 --json title 2>/dev/null",
    ] {
        let args = call(APP, &["sh", "-c", line]);
        let how = as_its_own_call(&args).unwrap_or_else(|| panic!("{line}"));
        assert!(how.contains("\"gh\""), "{how}");
        let mut full = args.clone();
        full[FULL_ARG] = true.into();
        assert_eq!(as_its_own_call(&full), None);
    }
    for line in [
        "gh pr create --fill",
        "gh pr view 12 && git push",
        "gh pr view 12 > notes.txt",
        "ls | wc -l",
    ] {
        assert_eq!(
            as_its_own_call(&call(APP, &["sh", "-c", line])),
            None,
            "{line}"
        );
    }
}

#[test]
fn a_private_save_needs_no_card_and_a_shared_one_does() {
    let doc = [
        "gws",
        "docs",
        "documents",
        "create",
        "--json",
        "{\"title\": \"One pager\"}",
    ];
    assert_eq!(
        everyday(&call(APP, &doc), false),
        Some(Everyday::PrivateSave)
    );
    let share = [
        "gws",
        "drive",
        "permissions",
        "create",
        "--params",
        "{\"fileId\": \"x\"}",
        "--json",
        "{\"role\": \"reader\", \"type\": \"anyone\"}",
    ];
    assert_eq!(everyday(&call(APP, &share), true), None);
}
