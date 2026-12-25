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
        (
            &[
                "gh", "pr", "view", "12", "--json", "title", "--jq", ".title",
            ],
            Kind::Reads,
        ),
        (&["gh", "api", "repos/o/r"], Kind::Reads),
        (
            &[
                "gh",
                "api",
                "repos/o/r/pulls?state=open&per_page=5",
                "--paginate",
                "-q",
                ".[] | {number, title}",
            ],
            Kind::Reads,
        ),
        (&["gh", "api", "-X", "GET", "/user"], Kind::Reads),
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
        &["gh", "pr", "view", "12", "--jq", "env.GH_TOKEN"],
        &["gh", "pr", "view", "12", "--jq", "$ENV"],
        &["gh", "pr", "view", "12", "--template", "{{.title}}"],
        &["gh", "pr", "create"],
        &["gh", "api", "repos/o/r", "-f", "name=x"],
        &["gh", "api", "repos/o/r", "-X", "DELETE"],
        &["gh", "api", "repos/o/r", "--input", "x.json"],
        &["gh", "api", "graphql"],
        &["gh", "api", "https://example.com/x"],
        &["gh", "api", "repos/o/r", "--hostname", "example.com"],
        &["gh", "api", "repos/o/r", "--jq", "\"\\(env)\""],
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

#[test]
fn the_wider_set_of_looks() {
    for (argv, want) in [
        (&["pwd"][..], Kind::Static),
        (&["whoami"], Kind::Static),
        (&["uname", "-a"], Kind::Static),
        (&["tail", "-n", "40", "CHANGELOG.md"], Kind::Reads),
        (&["wc", "-l", "src/main.rs"], Kind::Reads),
        (&["stat", "Cargo.toml"], Kind::Reads),
        (&["du", "-sh", "target"], Kind::Reads),
        (&["tree", "-L", "2", "crates"], Kind::Reads),
        (&["rg", "host_run", "crates"], Kind::Reads),
        (&["rg", "-n", "-i", "fn main", "src"], Kind::Reads),
        (&["rg", "--files", "crates/hq-agent"], Kind::Reads),
        (&["rg", "-t", "rust", "-C", "3", "probe"], Kind::Reads),
        (&["grep", "-rn", "probe", "src"], Kind::Reads),
        (&["grep", "-il", "token", "docs"], Kind::Reads),
        (&["git", "show", "HEAD", "--stat"], Kind::Reads),
        (&["git", "branch"], Kind::Reads),
        (&["git", "branch", "-a"], Kind::Reads),
        (&["git", "branch", "--show-current"], Kind::Reads),
        (&["git", "remote", "-v"], Kind::Reads),
        (&["git", "tag", "-l"], Kind::Reads),
        (&["git", "stash", "list"], Kind::Reads),
        (&["git", "worktree", "list"], Kind::Reads),
        (&["git", "rev-parse", "--abbrev-ref", "HEAD"], Kind::Reads),
        (&["git", "rev-list", "--count", "main..HEAD"], Kind::Reads),
        (&["git", "ls-files", "crates"], Kind::Reads),
        (&["git", "blame", "src/main.rs"], Kind::Reads),
        (&["git", "grep", "-n", "probe", "src"], Kind::Reads),
    ] {
        assert_eq!(kind(argv), Some(want), "{argv:?}");
    }
}

#[test]
fn a_look_that_could_run_a_program_write_or_leave_is_not_one() {
    for argv in [
        // Another program, a pattern file, unzipping, hidden and ignored files.
        &["rg", "--pre", "sh", "x"][..],
        &["rg", "--pre=sh", "x"],
        &["rg", "-z", "x"],
        &["rg", "-u", "x"],
        &["rg", "--hidden", "x"],
        &["rg", "-f", "patterns", "."],
        &["rg", "--hostname-bin", "sh", "x"],
        &["rg", "x", "../other"],
        &["rg", "x", "/etc"],
        &["rg"],
        &["grep", "-R", "x", "."],
        &["grep", "--include=*.rs", "x"],
        &["grep", "-f", "patterns", "x"],
        &["grep", "-rn"],
        // Writes, follows, other programs.
        &["tail", "-f", "log"],
        &["tail", "-n", "5", "../x"],
        &["tree", "-o", "out.txt"],
        &["du", "-sh", "/"],
        &["wc", "-l", "/etc/passwd"],
        &["stat", "-f", "%z", "x"],
        &["date", "-s", "2020-01-01"],
        &["uname", "-a", "-b"],
        // Git that writes, edits, or names a program.
        &["git", "branch", "-d", "x"],
        &["git", "branch", "newname"],
        &["git", "tag", "v1"],
        &["git", "remote", "add", "x", "https://example.com/x.git"],
        &["git", "stash", "drop"],
        &["git", "worktree", "add", "../x"],
        &["git", "show", "--output=x"],
        &["git", "blame", "-L", "1,5", "x"],
        &["git", "grep", "-O", "sh", "x"],
        &["git", "ls-files", "--", "../x"],
        &["git", "config", "--get", "remote.origin.url"],
    ] {
        assert_eq!(kind(argv), None, "{argv:?}");
    }
}

#[test]
fn a_folder_that_belongs_to_the_computer_or_holds_mail_is_no_place_to_look() {
    for cwd in [
        "/etc/ssh",
        "/var/log",
        "/usr/local/bin",
        "/private/etc",
        "/Users/alice/Library/Mail",
        "/Users/alice/Library/Keychains",
        "/Applications/Foo.app",
    ] {
        assert_eq!(classify(&call(cwd, &["ls"])), None, "{cwd}");
    }
    assert_eq!(
        classify(&call("/Users/alice/Documents/HQ", &["ls", "-la"])),
        Some(Kind::Reads)
    );
}

#[test]
fn a_search_never_reads_files_that_hold_logins_and_a_pattern_is_not_a_path() {
    let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let rg = safe_argv(&args(&["rg", "token", "src"]));
    assert_eq!(rg[..2], ["rg", "--no-config"]);
    assert!(rg.contains(&"--glob=!.env*".to_string()));
    assert!(rg.contains(&"--glob=!.ssh".to_string()));
    assert_eq!(rg[rg.len() - 2..], ["token", "src"]);
    let grep = safe_argv(&args(&["grep", "-rn", "token", "."]));
    assert!(grep.contains(&"--exclude=.env*".to_string()));
    assert!(grep.contains(&"--exclude-dir=.git".to_string()));
    // Only the folders and files are judged as paths, never the pattern or a switch's value.
    assert_eq!(
        file_words(&args(&["rg", "-C", "3", "password", "src", "docs"])),
        ["src", "docs"]
    );
    assert_eq!(file_words(&args(&["rg", "--files", "crates"])), ["crates"]);
    assert_eq!(
        file_words(&args(&["cat", "a.md", "b.md"])),
        ["a.md", "b.md"]
    );
    assert_eq!(
        file_words(&args(&["grep", "-rn", "secret"])),
        Vec::<&str>::new()
    );
}

#[test]
fn the_everyday_looks_that_used_to_ask() {
    for (argv, want) in [
        (&["df", "-h"][..], Kind::Static),
        (&["uptime"], Kind::Static),
        (&["cat", "-n", "src/main.rs"], Kind::Reads),
        (&["ls", "-lhR", "src"], Kind::Reads),
        (&["ls", "-ld", "src"], Kind::Reads),
        (&["find", ".", "-name", "*.rs"], Kind::Reads),
        (
            &["find", "crates", "-maxdepth", "2", "-type", "d"],
            Kind::Reads,
        ),
        (&["find", "-type", "f", "-iname", "readme*"], Kind::Reads),
        (
            &["find", "src", "docs", "-not", "-path", "*/target/*"],
            Kind::Reads,
        ),
        (&["diff", "-u", "a.txt", "b.txt"], Kind::Reads),
        (
            &["git", "--no-pager", "log", "--oneline", "-5"],
            Kind::Reads,
        ),
        (&["git", "status", "-uno"], Kind::Reads),
        (
            &["git", "log", "--all", "--oneline", "--graph"],
            Kind::Reads,
        ),
        (
            &["git", "log", "--pretty=format:%h %an %s", "-20"],
            Kind::Reads,
        ),
        (&["git", "log", "--format=%H", "-n", "1"], Kind::Reads),
        (
            &["git", "log", "--since=2.weeks.ago", "--author=alice"],
            Kind::Reads,
        ),
        (&["git", "log", "--grep=probe", "--date=short"], Kind::Reads),
        (
            &["git", "diff", "-w", "--diff-filter=AM", "main...HEAD"],
            Kind::Reads,
        ),
        (&["git", "diff", "--numstat", "HEAD~3"], Kind::Reads),
        (&["git", "show", "HEAD:src/main.rs"], Kind::Reads),
    ] {
        assert_eq!(kind(argv), Some(want), "{argv:?}");
    }
}

#[test]
fn the_wider_everyday_looks_still_cannot_run_write_or_leave() {
    for argv in [
        &["find", ".", "-exec", "rm", "{}", ";"][..],
        &["find", ".", "-name", "x", "-delete"],
        &["find", ".", "-ok", "sh", ";"],
        &["find", ".", "-fprint", "out.txt"],
        &["find", "-L", "."],
        &["find", "..", "-name", "x"],
        &["find", "/", "-name", "x"],
        &["find", ".", "-name", "../x"],
        &["find", ".", "-maxdepth", "99"],
        &["find", ".", "-type", "x"],
        &["find", ".ssh", "-name", "id_rsa"],
        &["diff", "a"],
        &["diff", "a", "b", "c"],
        &["diff", "a", "/etc/passwd"],
        &["diff", "--to-file=x", "a", "b"],
        &["df", "-h", "-x"],
        &["id", "-u", "root"],
        &["git", "log", "--pretty=format:$(id)`x`"],
        &["git", "log", "--format="],
        &["git", "log", "--since=1;rm"],
        &["git", "log", "--output=x"],
        &["git", "--no-pager", "push"],
        &["git", "--no-pager", "-c", "core.pager=sh", "log"],
        &["git", "--paginate", "log"],
        &["git", "show", "HEAD:.env"],
        &["git", "show", "HEAD:../x"],
        &["git", "show", "HEAD:/etc/passwd"],
        &["git", "diff", "--diff-filter=;"],
        &["git", "diff", "--diff-filter="],
        &["git", "status", "--untracked-files=../x"],
    ] {
        assert_eq!(kind(argv), None, "{argv:?}");
    }
}

#[test]
fn walking_everything_under_the_home_folder_itself_asks() {
    for argv in [
        &["find", ".", "-name", "*.eml"][..],
        &["rg", "invoice"],
        &["grep", "-rn", "invoice", "."],
        &["tree", "-L", "2"],
        &["du", "-sh", "."],
        &["ls", "-R"],
    ] {
        assert_eq!(classify(&call("/Users/alice", argv)), None, "{argv:?}");
        assert!(
            classify(&call("/Users/alice/notes", argv)).is_some(),
            "{argv:?}"
        );
    }
    // A look at one level is fine in the home folder.
    assert_eq!(
        classify(&call("/Users/alice", &["ls", "-la"])),
        Some(Kind::Reads)
    );
}

#[test]
fn find_names_only_folders_to_confine() {
    let words = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let argv = words(&["find", "crates", "docs", "-name", "*.rs", "-type", "f"]);
    assert_eq!(file_words(&argv), ["crates", "docs"]);
    assert!(reads_files(&call("/Users/alice/p", &["find", "."])));
    assert!(reads_files(&call("/Users/alice/p", &["diff", "a", "b"])));
}

#[test]
fn a_program_that_asked_for_no_pager_runs_without_it() {
    let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let out = safe_argv(&args(&["git", "--no-pager", "log", "-3"]));
    assert!(!out.contains(&"--no-pager".to_string()), "{out:?}");
    assert_eq!(out.last().map(String::as_str), Some("-3"));
    assert!(
        out.iter().any(|w| w == "core.hooksPath=/dev/null"),
        "{out:?}"
    );
    assert_eq!(
        out[out.iter().position(|w| w == "log").unwrap() - 1],
        "--no-optional-locks"
    );
}

#[test]
fn printing_numbered_lines_with_sed_is_a_read() {
    for argv in [
        &["sed", "-n", "280,350p", "src/main.rs"][..],
        &["sed", "-n", "12p", "a.txt", "b.txt"],
        &["sed", "-n", "1,5p;20,$p", "a.txt"],
    ] {
        assert_eq!(kind(argv), Some(Kind::Reads), "{argv:?}");
    }
    let argv: Vec<String> = ["sed", "-n", "1,90p", "src/a.rs"].map(String::from).into();
    assert_eq!(file_words(&argv), ["src/a.rs"], "the script is not a path");
}

#[test]
fn every_other_sed_keeps_its_card() {
    for argv in [
        &["sed", "-n", "1,5p"][..],
        &["sed", "1,5p", "a.txt"],
        &["sed", "-i", "1,5p", "a.txt"],
        &["sed", "-n", "-i", "a.txt"],
        &["sed", "-n", "1,5p", "-i", "a.txt"],
        &["sed", "-n", "-f", "script.sed", "a.txt"],
        &["sed", "-n", "w out.txt", "a.txt"],
        &["sed", "-n", "1,5w out.txt", "a.txt"],
        &["sed", "-n", "1e rm x", "a.txt"],
        &["sed", "-n", "s/a/b/p", "a.txt"],
        &["sed", "-n", "/token/p", "a.txt"],
        &["sed", "-n", "1,5p;e id", "a.txt"],
        &["sed", "-n", "0p", "a.txt"],
        &["sed", "-n", "1,5p", "/etc/passwd"],
        &["sed", "-n", "1,5p", "../x"],
        &["sed", "-n", "1,5p", ".env"],
    ] {
        assert_eq!(kind(argv), None, "{argv:?}");
    }
}

#[test]
fn a_look_may_name_a_folder_or_file_in_full_when_it_is_in_a_home_folder() {
    for argv in [
        &["ls", "-la", "/home/alice/project"][..],
        &["ls", "/Users/alice"],
        &["ls", "/root"],
        &["cat", "/home/alice/project/README.md"],
        &["head", "-n", "20", "/Users/alice/notes/todo.md"],
        &["rg", "probe", "/home/alice/project"],
        &["grep", "-rn", "probe", "/root/project/src"],
        &["find", "/home/alice/project", "-name", "*.rs"],
        &["du", "-sh", "/home/alice/project"],
    ] {
        // The folder the call names does not matter when every path is given in full.
        assert_eq!(classify(&call("/tmp", argv)), Some(Kind::Reads), "{argv:?}");
    }
    for argv in [
        // Outside a home folder.
        &["cat", "/etc/passwd"][..],
        &["ls", "/var/log"],
        &["cat", "/opt/app/config.yml"],
        // Hidden at the top of the home folder, secrets, histories, Library.
        &["cat", "/home/alice/.hq/config.yaml"],
        &["ls", "/home/alice/.hq"],
        &["cat", "/home/alice/project/.env"],
        &["cat", "/home/alice/project/.zsh_history"],
        &["ls", "/Users/alice/Library/Mail"],
        &["ls", "/Users/alice/library/Mail"],
        &["cat", "/home/alice/project/../.ssh/id_rsa"],
        // A file directly in the home folder.
        &["cat", "/home/alice/notes.txt"],
        &["head", "-5", "/root/notes.txt"],
        // Walking the whole home folder.
        &["rg", "invoice", "/home/alice"],
        &["find", "/root", "-name", "*.eml"],
        &["du", "-sh", "/Users/alice"],
        &["diff", "-r", "/home/alice", "/home/alice/copy"],
    ] {
        assert_eq!(
            classify(&call("/home/alice/project", argv)),
            None,
            "{argv:?}"
        );
    }
    // One path inside the folder still needs the folder to be a project's.
    assert_eq!(
        classify(&call("/tmp", &["cat", "/home/alice/project/a", "b"])),
        None
    );
    // And a walk that names no path walks the folder it runs in.
    assert_eq!(classify(&call("/root", &["rg", "invoice"])), None);
}

#[test]
fn a_computer_that_runs_as_root_has_project_folders_too() {
    assert_eq!(classify(&call("/root", &["ls", "-la"])), Some(Kind::Reads));
    assert_eq!(
        classify(&call("/root/project", &["git", "status"])),
        Some(Kind::Reads)
    );
    assert_eq!(classify(&call("/root/.ssh", &["ls"])), None);
}

#[test]
fn git_dash_c_is_the_same_look_in_that_folder() {
    let args = call(
        "/tmp",
        &["git", "-C", "/home/alice/project", "log", "--oneline", "-5"],
    );
    assert_eq!(classify(&args), Some(Kind::Reads));
    let folded = in_folder(&args);
    assert_eq!(folded["cwd"], "/home/alice/project");
    assert_eq!(folded["argv"], json!(["git", "log", "--oneline", "-5"]));
    let inside = in_folder(&call("/home/alice/code", &["git", "-C", "app", "status"]));
    assert_eq!(inside["cwd"], "/home/alice/code/app");
    for argv in [
        &["git", "-C", "/home/alice/project", "push"][..],
        &[
            "git",
            "-C",
            "/home/alice/project",
            "-c",
            "core.pager=sh",
            "log",
        ],
        &["git", "-C", "/home/alice/project", "-C", "/etc", "status"],
        &["git", "-C", "../other", "status"],
        &["git", "-C", "/etc/app", "status"],
        &["git", "-C", "/home/alice/.ssh", "status"],
        &["git", "-C"],
    ] {
        assert_eq!(
            classify(&call("/home/alice/project", argv)),
            None,
            "{argv:?}"
        );
    }
}

#[test]
fn how_full_a_disk_is_may_be_asked_of_any_path() {
    for argv in [
        &["df", "/"][..],
        &["df", "-h", "/"],
        &["df", "-h", "/System/Volumes/Data"],
        &["df", "-h", "."],
    ] {
        assert_eq!(kind(argv), Some(Kind::Static), "{argv:?}");
    }
    for argv in [
        &["df", "/a/../b"][..],
        &["df", "/net/example.com/x"],
        &["df", "--output=x", "/"],
        &["df", "-h", "a b"],
    ] {
        assert_eq!(kind(argv), None, "{argv:?}");
    }
}

#[test]
fn the_usual_ways_of_asking_about_runs_and_branches_need_no_card() {
    for argv in [
        &["gh", "run", "view", "123", "--job", "456", "--log-failed"][..],
        &["gh", "run", "view", "123", "--exit-status", "--verbose"],
        &["gh", "run", "list", "--commit", "abc123", "--event=push"],
        &[
            "gh", "pr", "list", "--head", "hq/x", "--base", "main", "--draft",
        ],
        &["gh", "pr", "checks", "12", "--required"],
        &["git", "branch", "-avv"],
        &["git", "branch", "--list", "hq/*"],
        &["git", "branch", "--contains", "HEAD~1"],
        &["git", "branch", "-r", "--merged", "origin/main"],
        &[
            "git",
            "branch",
            "--sort=-committerdate",
            "--format=%(refname:short)",
        ],
        &["git", "rev-parse", "--verify", "-q", "origin/main"],
    ] {
        assert_eq!(kind(argv), Some(Kind::Reads), "{argv:?}");
    }
    for argv in [
        &["gh", "run", "view", "123", "--jq", "env.GH_TOKEN"][..],
        &["gh", "pr", "view", "1", "--template", "x"],
        &["gh", "pr", "checks", "12", "--watch"],
        &["git", "branch", "newname"],
        &["git", "branch", "--sort=refname", "newname"],
        &["git", "branch", "-a", "newname"],
        &["git", "branch", "-D", "x"],
        &["git", "branch", "--contains", "main", "newname"],
        &["git", "branch", "--format=%(refname)", "newname"],
        &["git", "branch", "--edit-description"],
        &["git", "branch", "--set-upstream-to=origin/main"],
    ] {
        assert_eq!(kind(argv), None, "{argv:?}");
    }
}

#[test]
fn a_search_of_a_revision_and_the_other_plain_git_looks_are_reads() {
    let look = |line: &str| {
        let argv: Vec<&str> = line.split(' ').collect();
        classify(&json!({"cwd": "/Users/alice/Documents/GitHub", "argv": argv}))
    };
    for line in [
        "git -C /Users/alice/Documents/GitHub/app grep -n loadDetail origin/main -- src/server/detail.ts",
        "git -C /Users/alice/Documents/GitHub/app show origin/main:src/server/chats.ts",
        "git grep -n x origin/main -- *.ts packages/web",
        "git grep x -- src",
        "git merge-base origin/main HEAD",
        "git rev-parse --show-toplevel --abbrev-ref HEAD HEAD refs/remotes/origin/feature",
        "git rev-parse --is-inside-work-tree --git-common-dir HEAD~2 origin/main^{commit}",
        "git grep -n x origin/main -- app/.env.example app/a.test.ts",
        "git merge-base --is-ancestor a b",
        "git ls-tree -r --name-only origin/main src",
        "git cat-file -p HEAD:src/a.ts",
        "git describe --tags --always",
        "git for-each-ref --sort=-committerdate --count=10 refs/heads",
        "git shortlog -sn HEAD",
        "git rev-list --left-right --count main...feature/x",
        "git config --get branch.main.merge",
        "git stash show -p",
        "git worktree list --porcelain",
    ] {
        assert_eq!(look(line), Some(Kind::Reads), "{line}");
    }
    for line in [
        "git grep x -- ../other",
        "git grep x -- .env",
        "git grep x -- .env*",
        "git grep x -- /etc/*",
        "git grep -Oless x",
        "git grep x origin/main -- /etc/hosts",
        "git cat-file -p HEAD:.env",
        "git cat-file --batch",
        "git shortlog",
        "git config user.name x",
        "git config --get credential.helper",
        "git config --list",
        "git ls-remote https://example.com/r.git",
        "git stash drop",
    ] {
        assert_eq!(look(line), None, "{line}");
    }
}

/// Looks the owner was asked about on 2026-12-24 with nothing in them to decide.
#[test]
fn a_filtered_history_and_a_listing_of_the_owners_notes_are_reads() {
    let look = |cwd: &str, line: &str| {
        let argv: Vec<&str> = line.split(' ').collect();
        classify(&json!({"cwd": cwd, "argv": argv}))
    };
    let (code, home) = ("/Users/alice/Documents/GitHub", "/Users/alice");
    for (cwd, line) in [
        (
            code,
            "git -C /Users/alice/Documents/GitHub/app log --all --oneline --grep=invoice --regexp-ignore-case -20",
        ),
        (code, "git -C app log -Sinvoice --oneline"),
        (
            home,
            "ls -la /Users/alice/.vault/Notebooks/Projects/Acme/Branding",
        ),
    ] {
        assert_eq!(look(cwd, line), Some(Kind::Reads), "{line}");
    }
    assert_eq!(look(home, "which curl"), Some(Kind::Static));
    for line in [
        "ls -la /Users/alice/.vault",
        "ls /Users/alice/.vault/_data",
        "cat /Users/alice/.vault/Notebooks/../_data/vault.db",
        "cat /Users/alice/.vault/Notebooks/.env",
        "ls /Users/alice/.ssh",
        "ls /Users/alice/.hq",
    ] {
        assert_eq!(look(home, line), None, "{line}");
    }
}
