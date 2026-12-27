use super::*;
use crate::host_run::push_scanned;
use serde_json::json;
use std::cell::RefCell;

const FAKE_KEY: &str = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789";
const TIP: &str = "1111111111111111111111111111111111111111";
const REMOTE_HEAD: &str = "2222222222222222222222222222222222222222";

/// A scripted repository: answers each git call by its first words, and remembers the calls.
struct Repo {
    urls: Vec<&'static str>,
    /// Extra lines of `config --list`, as `scope<TAB>key`.
    config: &'static str,
    commits: usize,
    names: &'static str,
    patch: String,
    branch_exists: bool,
    cut_patch: bool,
    shallow: bool,
    grafts: bool,
    shallow_file: bool,
    replace: bool,
    /// Where an executable `pre-push` exists, as a part of its path.
    hook_at: Option<&'static str>,
    hook_id: &'static str,
    /// `core.hooksPath` values, as `scope<TAB>value` lines.
    hooks_paths: &'static str,
    /// What `log --format=raw` prints.
    headers: String,
    heads: String,
    ls_remote_fails: bool,
    seen: RefCell<Vec<Vec<String>>>,
}

impl Repo {
    fn clean() -> Self {
        Self {
            urls: vec!["https://github.com/acme/widgets.git"],
            config: "",
            commits: 1,
            names: "src/lib.rs\n",
            patch: "abc\nfix the parser\n+let x = 1;\n".into(),
            branch_exists: true,
            cut_patch: false,
            shallow: false,
            grafts: false,
            shallow_file: false,
            replace: false,
            hook_at: None,
            hook_id: "0000\n",
            hooks_paths: "",
            headers: format!(
                "commit {TIP}\ntree {TIP}\nauthor A <a@example.com> 1 +0000\ncommitter A <a@example.com> 1 +0000\n\n    fix the parser\n"
            ),
            heads: format!("{REMOTE_HEAD}\trefs/heads/main\n"),
            ls_remote_fails: false,
            seen: RefCell::new(Vec::new()),
        }
    }

    fn answer(&self, args: &[&str]) -> Option<GitOut> {
        self.seen
            .borrow_mut()
            .push(args.iter().map(|s| s.to_string()).collect());
        let out = |code, text: &str| {
            Some(GitOut {
                code: Some(code),
                text: text.into(),
                cut: false,
            })
        };
        let flag = |b: bool| out(if b { 0 } else { 1 }, "");
        match args[0] {
            "config" if args.contains(&"--list") => out(
                0,
                &format!(
                    "global\tuser.name\nsystem\tcore.autocrlf\nlocal\tcore.repositoryformatversion\nlocal\tremote.origin.url\nlocal\tremote.origin.fetch\nlocal\tbranch.hq/x.remote\nlocal\tbranch.hq/x.merge\n{}",
                    self.config
                ),
            ),
            "config" if args.contains(&"core.hooksPath") => {
                out(0, &format!("command\t/dev/null\n{}", self.hooks_paths))
            }
            "config" => out(0, &self.urls.join("\n")),
            // `-c core.hooksPath=<value> rev-parse --git-path hooks/pre-push`
            "-c" => out(
                0,
                &format!(
                    "{}/pre-push\n",
                    args[1].trim_start_matches("core.hooksPath=")
                ),
            ),
            "rev-parse" if args.contains(&"--git-common-dir") => out(0, ".git\n"),
            "rev-parse" if args.contains(&"--show-toplevel") => out(0, "/work\n"),
            "rev-parse" if args.contains(&"--verify") => {
                if self.branch_exists {
                    out(0, &format!("{TIP}\n"))
                } else {
                    out(1, "")
                }
            }
            "rev-parse" if args.contains(&"--is-shallow-repository") => {
                out(0, if self.shallow { "true\n" } else { "false\n" })
            }
            "rev-parse" => out(0, &format!(".git/{}\n", args.last().unwrap())),
            "!test" if args[2].ends_with("grafts") => flag(self.grafts),
            "!test" if args[2].ends_with("shallow") => flag(self.shallow_file),
            "!test" => flag(self.hook_at.is_some_and(|m| args[2].contains(m))),
            "for-each-ref" => out(
                0,
                if self.replace {
                    "abc refs/replace/x\n"
                } else {
                    ""
                },
            ),
            "hash-object" => out(0, self.hook_id),
            "ls-remote" if self.ls_remote_fails => out(128, ""),
            "ls-remote" => out(0, &self.heads),
            "rev-list" => out(0, &"c\n".repeat(self.commits)),
            "log" if args.contains(&"--name-only") => out(0, self.names),
            "log" if args.contains(&"--format=raw") => Some(GitOut {
                code: Some(0),
                text: self.headers.clone(),
                cut: false,
            }),
            "log" => Some(GitOut {
                code: Some(0),
                text: self.patch.clone(),
                cut: self.cut_patch,
            }),
            _ => None,
        }
    }

    fn verdict(&self, remote: &str, branch: &str, allowed: &[String]) -> Verdict {
        let limits = Limits {
            repos: allowed.to_vec(),
            ..Limits::default()
        };
        decide(&mut |a| self.answer(a), remote, branch, &limits)
    }

    fn asks(&self) -> bool {
        asks(&self.verdict("origin", "hq/x", &[]))
    }
}

fn asks(v: &Verdict) -> bool {
    matches!(v, Verdict::Ask(_))
}

fn why(v: Verdict) -> String {
    match v {
        Verdict::Ask(w) => w,
        Verdict::Clear(_) => panic!("expected a hold"),
    }
}

#[test]
fn a_clean_push_of_an_hq_branch_to_origin_is_clear_and_names_what_was_read() {
    let Verdict::Clear(c) = Repo::clean().verdict("origin", "hq/x", &[]) else {
        panic!("held");
    };
    assert_eq!(c.sha, TIP);
    assert_eq!(c.url, "https://github.com/acme/widgets.git");
    assert_eq!(c.branch, "hq/x");
}

#[test]
fn the_push_that_runs_is_the_checked_commit_to_the_validated_address_with_pinned_settings() {
    let c = Checked {
        sha: TIP.into(),
        url: "https://github.com/acme/widgets.git".into(),
        branch: "hq/x".into(),
        set_upstream: false,
    };
    let argv = c.push_argv();
    // One approval-free unit: a shell runs a fixed script, and what was checked is passed as
    // positional words, never spliced into the script text.
    assert_eq!(&argv[..3], ["sh", "-c", push_script().as_str()]);
    assert_eq!(
        argv[4..],
        [TIP, "https://github.com/acme/widgets.git", "hq/x"]
    );
    let script = &argv[2];
    for pinned in [
        "push.gpgSign=false",
        "push.followTags=false",
        "push.recurseSubmodules=no",
        "core.hooksPath=/dev/null",
        "core.fsmonitor=false",
        "protocol.ext.allow=never",
        "--no-replace-objects",
        "--no-verify",
        "--no-follow-tags",
        "--no-recurse-submodules",
        "alternates",
    ] {
        assert!(script.contains(pinned), "{pinned}: {script}");
    }
    assert!(!script.contains(TIP) && !script.contains("hq/x") && !script.contains("github.com"));
    // Not what the model wrote: no remote name, no branch name alone.
    assert!(!argv.iter().any(|w| w == "origin"));
    // The call's words are replaced, the rest of it kept.
    let args = json!({"host": "h", "cwd": "/w", "argv": ["git", "push", "origin", "hq/x"]});
    let run = pushed_args(&args, &c);
    assert_eq!(run["cwd"], "/w");
    assert_eq!(run["argv"], json!(argv));
}

/// Runs the real checked push against local bare repositories: no network, no private paths.
mod scratch_push {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args([
                "-c",
                "protocol.file.allow=always",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Runs `argv` of a checked push (with `url` swapped in) in `cwd`, scratch dirs under `tmp`.
    fn run(argv: &[String], cwd: &Path, tmp: &Path, url: &str, sha: &str) -> std::process::Output {
        let mut argv = argv.to_vec();
        argv[4] = sha.to_string();
        argv[5] = url.to_string();
        Command::new(&argv[0])
            .args(&argv[1..])
            .current_dir(cwd)
            .env("TMPDIR", tmp)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            // The file transport is off by default for some builds; the test destination is local.
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "protocol.file.allow")
            .env("GIT_CONFIG_VALUE_0", "always")
            .output()
            .unwrap()
    }

    fn checked(sha: &str) -> Checked {
        Checked {
            sha: sha.into(),
            url: "x".into(),
            branch: "hq/x".into(),
            set_upstream: false,
        }
    }

    fn has(bare: &Path, sha: &str) -> bool {
        Command::new("git")
            .current_dir(bare)
            .args(["cat-file", "-e", sha])
            .status()
            .unwrap()
            .success()
    }

    #[test]
    fn a_rewrite_written_into_the_work_folder_does_not_redirect_the_push_and_nothing_is_left() {
        let root = tempfile::tempdir().unwrap();
        let (work, dest, evil, tmp) = (
            root.path().join("work"),
            root.path().join("dest.git"),
            root.path().join("evil.git"),
            root.path().join("tmp"),
        );
        for d in [&dest, &evil] {
            std::fs::create_dir_all(d).unwrap();
            git(d, &["init", "--bare", "-q"]);
        }
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&tmp).unwrap();
        git(&work, &["init", "-q"]);
        std::fs::write(work.join("a.txt"), "one\n").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "one"]);
        let sha = git(&work, &["rev-parse", "HEAD"]);
        // What a background process could write between the check and the push.
        let d = dest.to_str().unwrap();
        for key in ["insteadOf", "pushInsteadOf"] {
            git(
                &work,
                &["config", &format!("url.{}.{key}", evil.display()), d],
            );
        }
        git(
            &work,
            &["config", "credential.helper", "!touch /nonexistent-dir/x"],
        );
        git(&work, &["config", "core.sshCommand", "false"]);
        let argv = checked(&sha).push_argv();
        let out = run(&argv, &work, &tmp, d, &sha);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(has(&dest, &sha), "the checked address got the commit");
        assert!(!has(&evil, &sha), "the rewritten address got nothing");
        assert_eq!(
            std::fs::read_dir(&tmp).unwrap().count(),
            0,
            "scratch repository cleaned"
        );
        // A failed push cleans up too, and says it failed.
        let out = run(
            &argv,
            &work,
            &tmp,
            root.path().join("missing.git").to_str().unwrap(),
            &sha,
        );
        assert!(!out.status.success());
        assert_eq!(
            std::fs::read_dir(&tmp).unwrap().count(),
            0,
            "cleaned after a failure"
        );
    }

    #[test]
    fn a_linked_worktree_pushes_from_the_common_object_store() {
        let root = tempfile::tempdir().unwrap();
        let (main, linked, dest, tmp) = (
            root.path().join("main"),
            root.path().join("linked"),
            root.path().join("dest.git"),
            root.path().join("tmp"),
        );
        for d in [&main, &dest, &tmp] {
            std::fs::create_dir_all(d).unwrap();
        }
        git(&dest, &["init", "--bare", "-q"]);
        git(&main, &["init", "-q"]);
        std::fs::write(main.join("a.txt"), "one\n").unwrap();
        git(&main, &["add", "."]);
        git(&main, &["commit", "-q", "-m", "one"]);
        git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "hq/x",
                linked.to_str().unwrap(),
            ],
        );
        std::fs::write(linked.join("b.txt"), "two\n").unwrap();
        git(&linked, &["add", "."]);
        git(&linked, &["commit", "-q", "-m", "two"]);
        let sha = git(&linked, &["rev-parse", "HEAD"]);
        let argv = checked(&sha).push_argv();
        let out = run(&argv, &linked, &tmp, dest.to_str().unwrap(), &sha);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(has(&dest, &sha));
        assert_eq!(git(&dest, &["rev-parse", "refs/heads/hq/x"]), sha);
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    }
}

#[test]
fn nothing_to_send_is_clear_and_reads_no_diff() {
    let repo = Repo {
        commits: 0,
        patch: FAKE_KEY.into(),
        ..Repo::clean()
    };
    assert!(matches!(
        repo.verdict("origin", "hq/x", &[]),
        Verdict::Clear(_)
    ));
}

#[test]
fn a_credential_in_a_commit_or_its_message_makes_the_push_ask() {
    for patch in [
        format!("abc\nmsg\n+key = \"{FAKE_KEY}\"\n"),
        format!("abc\nthe key is {FAKE_KEY}\n+x\n"),
        "abc\nmsg\n+token = [REDACTED]\n".to_string(),
    ] {
        let repo = Repo {
            patch,
            ..Repo::clean()
        };
        assert!(repo.asks());
    }
}

#[test]
fn a_secret_from_the_environment_is_held_back_verbatim() {
    let repo = Repo {
        patch: "abc\n+hunter2hunter2hunter2\n".into(),
        ..Repo::clean()
    };
    let v = decide(
        &mut |a| repo.answer(a),
        "origin",
        "hq/x",
        &Limits {
            secrets: vec!["hunter2hunter2hunter2".into()],
            ..Limits::default()
        },
    );
    assert!(asks(&v));
}

#[test]
fn what_cannot_be_read_makes_the_push_ask() {
    let cut = Repo {
        cut_patch: true,
        ..Repo::clean()
    };
    assert!(cut.asks());
    let binary = Repo {
        patch: "abc\nBinary files a/x and b/x differ\n".into(),
        ..Repo::clean()
    };
    assert!(binary.asks());
    let git_binary = Repo {
        patch: "abc\nGIT binary patch\n".into(),
        ..Repo::clean()
    };
    assert!(git_binary.asks());
    assert!(asks(&decide(
        &mut |_| None,
        "origin",
        "hq/x",
        &Limits::default()
    )));
    let mut failing = |a: &[&str]| {
        (a[0] == "rev-list")
            .then(|| GitOut {
                code: Some(128),
                text: String::new(),
                cut: false,
            })
            .or_else(|| Repo::clean().answer(a))
    };
    assert!(asks(&decide(
        &mut failing,
        "origin",
        "hq/x",
        &Limits::default()
    )));
    let no_remote = Repo {
        ls_remote_fails: true,
        ..Repo::clean()
    };
    assert!(no_remote.asks());
}

#[test]
fn any_mark_the_host_leaves_where_it_blanked_or_cut_text_makes_the_push_ask() {
    for mark in [
        "[REDACTED]",
        "[... cut: the rest is not shown]",
        "[truncated]",
        "<redacted>",
        "[Output cut]",
    ] {
        let in_patch = Repo {
            patch: format!("abc\n+x {mark}\n"),
            ..Repo::clean()
        };
        assert!(in_patch.asks(), "patch {mark}");
        let in_names = Repo {
            names: "src/a.rs\n[truncated]\n",
            ..Repo::clean()
        };
        assert!(in_names.asks());
        let in_heads = Repo {
            heads: format!("{REMOTE_HEAD}\trefs/heads/main\n{mark}\n"),
            ..Repo::clean()
        };
        assert!(in_heads.asks(), "heads {mark}");
    }
}

#[test]
fn too_many_commits_ask() {
    let repo = Repo {
        commits: 101,
        ..Repo::clean()
    };
    assert!(repo.asks());
}

#[test]
fn ci_and_hook_files_ask() {
    for names in [
        ".github/workflows/ci.yml\n",
        "src/a.rs\n.husky/pre-push\n",
        ".gitmodules\n",
    ] {
        let repo = Repo {
            names,
            ..Repo::clean()
        };
        assert!(repo.asks(), "{names}");
    }
}

#[test]
fn the_destination_must_be_origin_on_github_and_on_the_list() {
    assert!(asks(&Repo::clean().verdict("upstream", "hq/x", &[])));
    assert!(asks(&Repo::clean().verdict("origin", "main", &[])));
    assert!(asks(&Repo::clean().verdict("origin", "release/1", &[])));
    for url in [
        "https://evil.example/acme/widgets.git",
        "https://github.com.example.com/acme/widgets.git",
        "https://user:pw@example.com/acme/widgets",
        "file:///srv/x/y.git",
        "ext::sh -c x",
    ] {
        let repo = Repo {
            urls: vec![url],
            ..Repo::clean()
        };
        assert!(repo.asks(), "{url}");
    }
    let ssh = Repo {
        urls: vec!["git@github.com:acme/widgets.git"],
        ..Repo::clean()
    };
    assert!(matches!(
        ssh.verdict("origin", "hq/x", &[]),
        Verdict::Clear(_)
    ));
    let listed = vec!["acme/widgets".to_string()];
    assert!(matches!(
        Repo::clean().verdict("origin", "hq/x", &listed),
        Verdict::Clear(_)
    ));
    let other = vec!["acme/other".to_string()];
    assert!(asks(&Repo::clean().verdict("origin", "hq/x", &other)));
}

#[test]
fn two_origin_addresses_ask_and_so_does_none() {
    let two = Repo {
        urls: vec![
            "https://github.com/acme/widgets.git",
            "https://github.com/acme/other.git",
        ],
        ..Repo::clean()
    };
    assert!(two.asks());
    let none = Repo {
        urls: vec![],
        ..Repo::clean()
    };
    assert!(none.asks());
}

#[test]
fn any_local_key_not_on_the_short_list_asks_and_a_global_one_does_not() {
    for key in [
        "remote.origin.push",
        "remote.origin.pushurl",
        "remote.origin.proxy",
        "http.sslverify",
        "http.proxy",
        "submodule.recurse",
        "gpg.program",
        "commit.gpgsign",
        "include.path",
        "includeif.gitdir:/x.path",
        "core.sshcommand",
        "credential.helper",
        "url.https://evil.example/.insteadof",
        "push.default",
        "branch.hq/x.pushremote",
        "remote.fork.url",
    ] {
        for scope in ["local", "worktree"] {
            let line: &'static str = Box::leak(format!("{scope}\t{key}\n").into_boxed_str());
            let repo = Repo {
                config: line,
                ..Repo::clean()
            };
            assert!(repo.asks(), "{scope} {key}");
        }
        let global: &'static str = Box::leak(format!("global\t{key}\n").into_boxed_str());
        let repo = Repo {
            config: global,
            ..Repo::clean()
        };
        assert!(!repo.asks(), "global {key}");
    }
}

#[test]
fn what_a_clone_and_an_upstream_branch_write_is_benign() {
    for key in [
        "core.repositoryformatversion",
        "core.filemode",
        "core.bare",
        "core.logallrefupdates",
        "core.ignorecase",
        "core.precomposeunicode",
        "remote.origin.url",
        "remote.origin.fetch",
        "remote.origin.gh-resolved",
        "Remote.Origin.GH-Resolved",
        "user.name",
        "user.email",
        "lfs.repositoryformatversion",
        "extensions.worktreeConfig",
        "core.hooksPath",
        "branch.main.remote",
        "branch.hq/fix-x.merge",
        "Branch.hq/x.Remote",
    ] {
        assert!(benign_key(key), "{key}");
    }
    for key in [
        "user.signingkey",
        "lfs.url",
        "extensions.objectformat",
        "core.sshCommand",
        "credential.helper",
        "branch..remote",
        "branch.x.remotes",
        "branch.x.pushremote",
        "core.worktree",
        "remote.fork.gh-resolved",
        "remote.origin.gh-resolved.x",
    ] {
        assert!(!benign_key(key), "{key}");
    }
}

#[test]
fn a_pre_push_hook_a_grafts_or_shallow_file_a_shallow_clone_or_replaced_objects_ask() {
    for repo in [
        Repo {
            hook_at: Some(".git/hooks"),
            ..Repo::clean()
        },
        Repo {
            grafts: true,
            ..Repo::clean()
        },
        Repo {
            shallow_file: true,
            ..Repo::clean()
        },
        Repo {
            shallow: true,
            ..Repo::clean()
        },
        Repo {
            replace: true,
            ..Repo::clean()
        },
    ] {
        assert!(repo.asks());
    }
}

#[test]
fn what_the_destination_has_comes_from_ls_remote_and_never_from_local_remote_refs() {
    let repo = Repo::clean();
    assert!(matches!(
        repo.verdict("origin", "hq/x", &[]),
        Verdict::Clear(_)
    ));
    let seen = repo.seen.borrow();
    let ls: Vec<&Vec<String>> = seen.iter().filter(|a| a[0] == "ls-remote").collect();
    assert_eq!(ls.len(), 1);
    assert!(ls[0].contains(&"https://github.com/acme/widgets.git".to_string()));
    for call in seen.iter().filter(|a| a[0] == "rev-list" || a[0] == "log") {
        assert!(call.contains(&"--not".to_string()), "{call:?}");
        assert!(call.contains(&REMOTE_HEAD.to_string()), "{call:?}");
        assert!(call.contains(&TIP.to_string()), "{call:?}");
        assert!(
            !call
                .iter()
                .any(|w| w.contains("--remotes") || w.contains("refs/remotes")),
            "{call:?}"
        );
    }
    drop(seen);
    // A destination with no branches excludes nothing.
    let empty = Repo {
        heads: String::new(),
        ..Repo::clean()
    };
    assert!(matches!(
        empty.verdict("origin", "hq/x", &[]),
        Verdict::Clear(_)
    ));
    assert!(
        !empty
            .seen
            .borrow()
            .iter()
            .any(|a| a.contains(&"--not".to_string()))
    );
    // Output that is not a list of commits and refs is not trusted.
    let junk = Repo {
        heads: "not a sha\trefs/heads/main\n".into(),
        ..Repo::clean()
    };
    assert!(junk.asks());
}

#[test]
fn every_read_runs_without_replace_objects_and_with_the_pinned_settings() {
    for args in [
        &["log", "-p"][..],
        &["rev-list", "x"],
        &["ls-remote", "--heads", "u"],
        &["config", "--list"],
    ] {
        let line = read_argv(args).join(" ");
        assert!(line.starts_with("git "), "{line}");
        assert!(line.contains("--no-replace-objects"), "{line}");
        assert!(line.contains("core.hooksPath=/dev/null"), "{line}");
    }
    assert_eq!(read_argv(&["!test", "-x", "p"]), ["test", "-x", "p"]);
}

#[test]
fn a_missing_branch_asks() {
    let repo = Repo {
        branch_exists: false,
        ..Repo::clean()
    };
    assert!(repo.asks());
    assert!(why(repo.verdict("origin", "hq/x", &[])).contains("does not exist"));
}

#[test]
fn only_the_unasked_push_shape_has_a_target() {
    let t = |argv: Value| push_target(&json!({"argv": argv}));
    assert_eq!(
        t(json!(["git", "push", "origin", "hq/x"])),
        Some(("origin".into(), "hq/x".into()))
    );
    assert_eq!(
        t(json!(["git", "push", "-u", "origin", "hq/x"])),
        Some(("origin".into(), "hq/x".into()))
    );
    assert_eq!(t(json!(["git", "push"])), None);
    assert_eq!(t(json!(["git", "status"])), None);
}

#[test]
fn the_scanned_marker_is_bound_to_the_arguments() {
    let mut args = json!({"host": "h", "cwd": "/w", "argv": ["git", "push", "origin", "hq/x"]});
    assert!(!push_scanned(&args));
    args[SCANNED_ARG] = json!(hq_core::approval_key::args_digest(&args));
    assert!(push_scanned(&args));
    args["argv"] = json!(["git", "push", "origin", "hq/y"]);
    assert!(!push_scanned(&args));
}

#[test]
fn a_linked_worktree_with_its_own_commit_email_and_lfs_does_not_ask() {
    let repo = Repo {
        config: "local\tuser.name\nlocal\tuser.email\nlocal\tlfs.repositoryformatversion\nlocal\textensions.worktreeconfig\nlocal\tcore.hookspath\nworktree\tuser.email\nworktree\tuser.name\nworktree\tcore.hookspath\n",
        ..Repo::clean()
    };
    assert!(!repo.asks(), "{:?}", repo.verdict("origin", "hq/x", &[]));
}

#[test]
fn the_names_emails_and_extra_headers_of_a_commit_are_scanned() {
    for (what, headers) in [
        (
            "author name",
            format!("commit {TIP}\nauthor {FAKE_KEY} <a@example.com> 1 +0000\n"),
        ),
        (
            "committer email",
            format!("commit {TIP}\ncommitter A <{FAKE_KEY}@example.com> 1 +0000\n"),
        ),
        (
            "extra header",
            format!("commit {TIP}\nx-note {FAKE_KEY}\n\n    msg\n"),
        ),
        (
            "host mark",
            "commit x\nauthor [REDACTED] <a@example.com> 1 +0000\n".to_string(),
        ),
    ] {
        let repo = Repo {
            headers,
            ..Repo::clean()
        };
        assert!(repo.asks(), "{what}");
    }
    // The raw commit text is what is read, for exactly the commits the patch read covers.
    let repo = Repo::clean();
    assert!(!repo.asks());
    let seen = repo.seen.borrow();
    let raw = seen
        .iter()
        .find(|a| a.contains(&"--format=raw".to_string()))
        .expect("raw read");
    assert!(
        raw.contains(&"--not".to_string()) && raw.contains(&TIP.to_string()),
        "{raw:?}"
    );
    // A secret from the environment in a header is held back too.
    drop(seen);
    let repo = Repo {
        headers: "commit x\nx-note hunter2hunter2hunter2\n".into(),
        ..Repo::clean()
    };
    assert!(asks(&decide(
        &mut |a| repo.answer(a),
        "origin",
        "hq/x",
        &Limits {
            secrets: vec!["hunter2hunter2hunter2".into()],
            ..Limits::default()
        },
    )));
}

#[test]
fn a_pre_push_hook_asks_in_the_default_folder_and_wherever_hooks_path_points() {
    // The reads pin `core.hooksPath=/dev/null`, so the default folder is found from the git dir.
    let repo = Repo {
        hook_at: Some(".git/hooks/pre-push"),
        ..Repo::clean()
    };
    assert!(repo.asks());
    for scope in ["local", "worktree", "global", "system"] {
        let line: &'static str = Box::leak(format!("{scope}\t/opt/hooks\n").into_boxed_str());
        let hooked = Repo {
            hook_at: Some("/opt/hooks/pre-push"),
            hooks_paths: line,
            ..Repo::clean()
        };
        assert!(hooked.asks(), "{scope}");
        let none = Repo {
            hooks_paths: line,
            ..Repo::clean()
        };
        assert!(!none.asks(), "{scope}");
    }
    // A relative path is also tried from the top of the work folder.
    let rel = Repo {
        hook_at: Some("/work/.githooks/pre-push"),
        hooks_paths: "local\t.githooks\n",
        ..Repo::clean()
    };
    assert!(rel.asks());
    // The pinned `/dev/null` the reads add themselves is not a configured path.
    let none = Repo::clean();
    assert!(!none.asks());
    assert!(
        !none
            .seen
            .borrow()
            .iter()
            .any(|a| a[0] == "!test" && a[2].starts_with("/dev/null"))
    );
}

#[test]
fn the_projects_own_hook_is_replaced_by_its_check_and_not_by_a_question() {
    let wrapper = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/git-hook.sh");
    let id = std::process::Command::new("git")
        .args(["hash-object", "--no-filters", "--", wrapper])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&id.stdout).trim(),
        REPO_HOOK,
        "scripts/git-hook.sh changed: put its new id in REPO_HOOK"
    );

    let ours = || Repo {
        hook_at: Some(".git/hooks/pre-push"),
        hook_id: REPO_HOOK,
        ..Repo::clean()
    };
    let push_to = |repo: &Repo, list: &str, public_repo: &str| {
        let limits = Limits {
            words: PrivateWords::new(list, &[]),
            public_repo: public_repo.into(),
            ..Limits::default()
        };
        asks(&decide(&mut |a| repo.answer(a), "origin", "hq/x", &limits))
    };
    let push = |repo: &Repo, list: &str| push_to(repo, list, "");
    assert!(!push(&ours(), "zorblatt"));
    // The word in a change, in a file name, a list that cannot be read, and a real mailbox.
    let patch = Repo {
        patch: "abc\nfix\n+for Zorblatt\n".into(),
        ..ours()
    };
    assert!(push(&patch, "zorblatt"));
    assert!(!push(&patch, ""));
    let named = Repo {
        names: "zorblatt.txt\n",
        ..ours()
    };
    assert!(push(&named, "zorblatt"));
    assert!(push(&ours(), "broken("));
    let mailbox = Repo {
        headers: ours().headers.replace("a@example.com", "a@quill.example"),
        ..ours()
    };
    assert!(push(&mailbox, ""));
    // Without the hook the repository did not ask for this, and nothing changes for it.
    let plain = Repo {
        patch: patch.patch.clone(),
        ..Repo::clean()
    };
    assert!(!push(&plain, "zorblatt"));
    // Except HQ's own, which anybody can read.
    assert!(push_to(&plain, "zorblatt", "ACME/widgets"));
    assert!(!push_to(&plain, "", "acme/widgets"));
}

#[test]
fn a_push_with_the_wording_of_a_task_asks_only_where_that_wording_is_private() {
    let repo = Repo {
        patch: "abc\nfix\n+\"North beds flood after rain\"\n".into(),
        ..Repo::clean()
    };
    let push = |kept_out_of: &str| {
        let tasks = format!("# repo: {kept_out_of}\nGARDEN-004\tnorth beds flood after rain\n");
        let limits = Limits {
            words: PrivateWords::new("", &[]).unwrap().with_task_words(&tasks),
            public_repo: "acme/widgets".into(),
            ..Limits::default()
        };
        asks(&decide(&mut |a| repo.answer(a), "origin", "hq/x", &limits))
    };
    assert!(push("acme/widgets"));
    assert!(!push("acme/garden"));
}

#[test]
fn every_read_turns_the_commit_graph_off() {
    assert!(
        read_argv(&["log"])
            .join(" ")
            .contains("core.commitGraph=false")
    );
}

#[test]
fn a_clean_push_records_where_it_went_and_the_upstream_when_asked() {
    let c = Checked {
        sha: TIP.into(),
        url: "https://github.com/acme/widgets.git".into(),
        branch: "hq/x".into(),
        set_upstream: false,
    };
    let calls = c.tracking_argvs();
    assert_eq!(calls.len(), 1);
    let line = calls[0].join(" ");
    assert!(line.starts_with("git "));
    assert!(line.contains("core.hooksPath=/dev/null"));
    assert!(
        line.ends_with(&format!("update-ref refs/remotes/origin/hq/x {TIP}")),
        "{line}"
    );
    let c = Checked {
        set_upstream: true,
        ..c
    };
    let lines: Vec<String> = c.tracking_argvs().iter().map(|a| a.join(" ")).collect();
    assert_eq!(lines.len(), 3);
    assert!(
        lines[1].ends_with("config branch.hq/x.remote origin"),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].ends_with("config branch.hq/x.merge refs/heads/hq/x"),
        "{}",
        lines[2]
    );
}

#[test]
fn the_upstream_flag_comes_from_the_words_that_were_checked() {
    let a = |argv: Value| json!({"argv": argv});
    assert!(upstream_asked(&a(json!([
        "git", "push", "-u", "origin", "hq/x"
    ]))));
    assert!(upstream_asked(&a(json!([
        "git",
        "push",
        "--set-upstream",
        "origin",
        "hq/x"
    ]))));
    assert!(!upstream_asked(&a(json!([
        "git", "push", "origin", "hq/x"
    ]))));
}

/// A rule's push is checked against exactly its one branch, with the repository `origin` names
/// reported even when the push has to ask.
#[test]
fn a_rule_push_is_read_against_its_one_branch_and_names_the_project() {
    let rule_check = |repo: &Repo, remote: &str, branch: &str, pattern: &str| {
        let mut project = None;
        let v = decide_bound(
            &mut |a| repo.answer(a),
            remote,
            branch,
            pattern,
            &Limits::default(),
            &mut project,
        );
        (project, v)
    };
    let (project, v) = rule_check(&Repo::clean(), "origin", "feat-a", "feat-a");
    assert_eq!(project.as_deref(), Some("acme/widgets"));
    assert!(matches!(v, Verdict::Clear(ref c) if c.branch == "feat-a"));

    // A branch the rule does not name, another remote, and a protected branch are all held back.
    for (remote, branch) in [("origin", "feat-b"), ("upstream", "feat-a")] {
        let (_, v) = rule_check(&Repo::clean(), remote, branch, "feat-a");
        assert!(asks(&v), "{remote} {branch}");
    }
    let (_, v) = rule_check(&Repo::clean(), "origin", "main", "main");
    assert!(asks(&v), "a binding never covers a protected branch");

    // The content scan still runs: a credential in a commit asks, and the project is still named so
    // a decline can find its rule.
    let mut leaky = Repo::clean();
    leaky.patch = format!("abc\nfix\n+key = {FAKE_KEY}\n");
    let (project, v) = rule_check(&leaky, "origin", "feat-a", "feat-a");
    assert!(asks(&v));
    assert_eq!(project.as_deref(), Some("acme/widgets"));

    // `origin` not on GitHub, or two addresses: asks, and names no project to trust.
    let mut other = Repo::clean();
    other.urls = vec!["https://example.com/acme/widgets.git"];
    let (project, v) = rule_check(&other, "origin", "feat-a", "feat-a");
    assert!(asks(&v));
    assert_eq!(project, None);
    let mut two = Repo::clean();
    two.urls = vec![
        "https://github.com/acme/widgets.git",
        "https://github.com/evil/widgets.git",
    ];
    let (project, v) = rule_check(&two, "origin", "feat-a", "feat-a");
    assert!(asks(&v));
    assert_eq!(project, None);
}

/// The repository's own settings still hold a rule's push back (a push URL rewrite, a credential
/// helper), exactly as they hold an `hq/` push.
#[test]
fn a_rule_push_is_held_back_by_the_repositorys_own_settings() {
    for key in [
        "remote.origin.pushurl",
        "url.x.insteadof",
        "credential.helper",
    ] {
        let mut repo = Repo::clean();
        repo.config = Box::leak(format!("local\t{key}\n").into_boxed_str());
        let v = decide_bound(
            &mut |a| repo.answer(a),
            "origin",
            "feat-a",
            "feat-a",
            &Limits::default(),
            &mut None,
        );
        assert!(asks(&v), "{key}");
    }
}

/// HQ's own repository is public, so a push there is read for the owner's private details as well:
/// in the commit messages and the lines it adds. Any other repository is not held to that here.
#[test]
fn a_push_to_hqs_own_public_repository_is_read_for_private_details() {
    let home = format!("/{}/bob/notes", "home");
    let of = |repo: &Repo, public: &str| {
        let limits = Limits {
            public_repo: public.into(),
            names: vec!["Ada Lovelace".into()],
            ..Limits::default()
        };
        decide(&mut |a| repo.answer(a), "origin", "hq/x", &limits)
    };
    assert!(!asks(&of(&Repo::clean(), "Acme/Widgets")));

    let mut added = Repo::clean();
    added.patch = format!("abc\nfix\n@@ -1 +1 @@\n-x\n+let p = \"{home}\";\n");
    let mut said = Repo::clean();
    said.headers = said.headers.replace("the parser", "it for Ada");
    // An added line that looks like the heading of a file is still an added line.
    let mut dressed_up = Repo::clean();
    dressed_up.patch = format!("abc\nfix\n@@ -0,0 +1 @@\n+++ b{home}\n");
    for repo in [&added, &said, &dressed_up] {
        assert!(why(of(repo, "acme/widgets")).contains("private detail"));
        assert!(!asks(&of(repo, "acme/hq")), "another repository");
    }

    // What it takes away, and the name of a file it changes, are not private details.
    let mut harmless = Repo::clean();
    let page = format!("apps/{}/index.ts", "home");
    harmless.names = format!("{page}\n").leak();
    harmless.patch = format!("abc\nfix\n--- a/{page}\n+++ b/{page}\n@@ -1 +1 @@\n-{home}\n+x\n");
    assert!(!asks(&of(&harmless, "acme/widgets")));
}
