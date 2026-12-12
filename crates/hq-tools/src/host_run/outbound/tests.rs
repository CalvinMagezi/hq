use super::*;
use crate::host_run::push_scanned;
use serde_json::json;

const FAKE_KEY: &str = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789";

/// A scripted repository: answers each git call by its first words.
struct Repo {
    url: &'static str,
    local_keys: &'static str,
    commits: usize,
    names: &'static str,
    patch: String,
    branch_exists: bool,
    cut_patch: bool,
}

impl Repo {
    fn clean() -> Self {
        Self {
            url: "https://github.com/acme/widgets.git",
            local_keys: "",
            commits: 1,
            names: "src/lib.rs\n",
            patch: "abc\nfix the parser\n+let x = 1;\n".into(),
            branch_exists: true,
            cut_patch: false,
        }
    }

    fn answer(&self, args: &[&str]) -> Option<GitOut> {
        let out = |code, text: &str| {
            Some(GitOut {
                code: Some(code),
                text: text.into(),
                cut: false,
            })
        };
        match args[0] {
            "config" if args.contains(&"--get-regexp") => out(
                if self.local_keys.is_empty() { 1 } else { 0 },
                self.local_keys,
            ),
            "config" => out(0, self.url),
            "rev-parse" => out(if self.branch_exists { 0 } else { 1 }, ""),
            "rev-list" => out(0, &"c\n".repeat(self.commits)),
            "log" if args.contains(&"--name-only") => out(0, self.names),
            "log" => Some(GitOut {
                code: Some(0),
                text: self.patch.clone(),
                cut: self.cut_patch,
            }),
            _ => None,
        }
    }

    fn verdict(&self, remote: &str, branch: &str, allowed: &[String]) -> Verdict {
        decide(&mut |a| self.answer(a), remote, branch, allowed, &[])
    }
}

fn asks(v: &Verdict) -> bool {
    matches!(v, Verdict::Ask(_))
}

#[test]
fn a_clean_push_of_an_hq_branch_to_origin_is_clear() {
    assert_eq!(Repo::clean().verdict("origin", "hq/x", &[]), Verdict::Clear);
}

#[test]
fn nothing_to_send_is_clear_and_reads_no_diff() {
    let repo = Repo {
        commits: 0,
        patch: FAKE_KEY.into(),
        ..Repo::clean()
    };
    assert_eq!(repo.verdict("origin", "hq/x", &[]), Verdict::Clear);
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
        assert!(asks(&repo.verdict("origin", "hq/x", &[])));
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
        &[],
        &["hunter2hunter2hunter2".into()],
    );
    assert!(asks(&v));
}

#[test]
fn what_cannot_be_read_makes_the_push_ask() {
    let cut = Repo {
        cut_patch: true,
        ..Repo::clean()
    };
    assert!(asks(&cut.verdict("origin", "hq/x", &[])));
    let binary = Repo {
        patch: "abc\nBinary files a/x and b/x differ\n".into(),
        ..Repo::clean()
    };
    assert!(asks(&binary.verdict("origin", "hq/x", &[])));
    let git_binary = Repo {
        patch: "abc\nGIT binary patch\n".into(),
        ..Repo::clean()
    };
    assert!(asks(&git_binary.verdict("origin", "hq/x", &[])));
    // A host that answers nothing at all.
    assert!(asks(&decide(&mut |_| None, "origin", "hq/x", &[], &[])));
    // A failing git call is not a clean one.
    let mut failing = |a: &[&str]| {
        (a[0] == "rev-list")
            .then(|| GitOut {
                code: Some(128),
                text: String::new(),
                cut: false,
            })
            .or_else(|| Repo::clean().answer(a))
    };
    assert!(asks(&decide(&mut failing, "origin", "hq/x", &[], &[])));
}

#[test]
fn too_many_commits_ask() {
    let repo = Repo {
        commits: 101,
        ..Repo::clean()
    };
    assert!(asks(&repo.verdict("origin", "hq/x", &[])));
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
        assert!(asks(&repo.verdict("origin", "hq/x", &[])), "{names}");
    }
}

#[test]
fn the_destination_must_be_origin_on_github_and_on_the_list() {
    assert!(asks(&Repo::clean().verdict("upstream", "hq/x", &[])));
    assert!(asks(&Repo::clean().verdict("origin", "main", &[])));
    assert!(asks(&Repo::clean().verdict("origin", "release/1", &[])));
    for url in [
        "https://evil.example/acme/widgets.git",
        "https://user:pw@github.com/acme/widgets",
        "file:///srv/x/y.git",
        "ext::sh -c x",
    ] {
        let repo = Repo {
            url,
            ..Repo::clean()
        };
        assert!(asks(&repo.verdict("origin", "hq/x", &[])), "{url}");
    }
    let ssh = Repo {
        url: "git@github.com:acme/widgets.git",
        ..Repo::clean()
    };
    assert_eq!(ssh.verdict("origin", "hq/x", &[]), Verdict::Clear);
    let listed = vec!["acme/widgets".to_string()];
    assert_eq!(
        Repo::clean().verdict("origin", "hq/x", &listed),
        Verdict::Clear
    );
    let other = vec!["acme/other".to_string()];
    assert!(asks(&Repo::clean().verdict("origin", "hq/x", &other)));
}

#[test]
fn a_repository_that_redirects_a_push_asks_but_a_global_setting_does_not() {
    let local = Repo {
        local_keys: "local\turl.https://evil.example/.insteadof\n",
        ..Repo::clean()
    };
    assert!(asks(&local.verdict("origin", "hq/x", &[])));
    let pushurl = Repo {
        local_keys: "worktree\tremote.origin.pushurl\n",
        ..Repo::clean()
    };
    assert!(asks(&pushurl.verdict("origin", "hq/x", &[])));
    let global = Repo {
        local_keys: "global\turl.ssh://git@github.com/.insteadof\n",
        ..Repo::clean()
    };
    assert_eq!(global.verdict("origin", "hq/x", &[]), Verdict::Clear);
}

#[test]
fn a_missing_branch_asks() {
    let repo = Repo {
        branch_exists: false,
        ..Repo::clean()
    };
    assert!(asks(&repo.verdict("origin", "hq/x", &[])));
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
