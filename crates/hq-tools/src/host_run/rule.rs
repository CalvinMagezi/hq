//! Which `host_run` commands may earn a rule ("always allow this here"), and the one shape that
//! does today (`docs/security/APPROVAL_RULES.md`, W4a of `docs/plans/unattended-work.md`).
//!
//! This is an allow-list. A command offers a rule only when its words are exactly
//! `git push origin <branch>` and `<branch>` is a plain branch name that is neither protected
//! nor under `hq/` (those already run unasked after the outbound check). Everything else is
//! refused by being absent: a wrapped form (`env`, `sudo`, `sh -c`, `xargs`, `find -exec`, `git -c
//! alias.x=...`), a force (`--force`, `-f`, `+branch`, `--force-with-lease`), a delete (`:branch`,
//! `--delete`), a refspec, another remote or a URL, an extra or reordered word, an install, an
//! interpreter, a network tool, credential access, a payment, a deploy: none of them is this shape,
//! and no denylist is consulted.
//!
//! What the rule names is read from the computer, never from the model: the project is the
//! repository `origin` points at (`outbound::check_rule_push`), so the rule follows the repository
//! to every computer and clone, not a folder path. The destination is that repository and the
//! branch. A rule that fixes its destination is the only kind, so it applies after the chat has
//! read outside text too: what outside text can steer is the commits, which the outbound check
//! reads, never where they go.

use hq_core::publish_check::DestinationBinding;
use serde_json::Value;

use super::{jobs, probe};

/// The tool the rule is for.
pub const TOOL: &str = super::TOOL;
/// The shape a rule stores: the command's program and subcommand, never its argument values.
pub const SHAPE: &str = "git push";
/// Set by the governance layer, bound to the call's arguments, when a rule let the push through.
/// `execute` then reads the push again and pushes only to this project (`bound_project`).
pub const RULE_ARG: &str = "_hq_native_host_run_rule";

const MAX_BRANCH_CHARS: usize = 80;

/// A call that may earn a rule: the branch it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub branch: String,
}

/// `Some` when `args` is exactly `git push origin <branch>` with a plain, unprotected branch.
pub fn candidate(args: &Value) -> Option<Candidate> {
    if jobs::background(args) {
        return None;
    }
    let cwd = args.get("cwd").and_then(Value::as_str)?;
    if !probe::plain_cwd(cwd) || cwd.chars().any(char::is_control) {
        return None;
    }
    let argv: Vec<&str> = args
        .get("argv")?
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<_>>()?;
    let [program, sub, remote, branch] = argv.as_slice() else {
        return None;
    };
    if (*program, *sub) != ("git", "push") || *remote != hq_core::publish_check::BOUND_REMOTE_NAME {
        return None;
    }
    plain_branch(branch).then(|| Candidate {
        branch: branch.to_string(),
    })
}

/// A branch named the way a person types it, which the one destination check would also accept.
fn plain_branch(w: &str) -> bool {
    let chars_ok = w
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_-/.".contains(c));
    let shape_ok = !w.is_empty()
        && w.len() <= MAX_BRANCH_CHARS
        && !w.starts_with(['-', '/', '.'])
        && !w.ends_with('/')
        && w != "HEAD"
        // `hq/` pushes already run with no card after the outbound check; a rule adds nothing.
        && !w.starts_with("hq/");
    // The binding refuses a protected or default branch and anything `check_branch` refuses.
    chars_ok && shape_ok && DestinationBinding::new("a/b", "a/b", w).is_some()
}

/// What a rule stores as the destination: the repository and the branch.
pub fn destination(project: &str, branch: &str) -> String {
    format!("{project}:{branch}")
}

/// The marker value for a push a rule let through: the digest of these arguments and the project
/// the rule is for.
pub fn rule_marker(args: &Value, project: &str) -> String {
    format!("{}|{project}", hq_core::approval_key::args_digest(args))
}

/// The project a rule let this exact call through for, when the marker is bound to these
/// arguments. `None` for a call no rule vouched for.
pub fn bound_project(args: &Value) -> Option<String> {
    let marker = args.get(RULE_ARG)?.as_str()?;
    let (digest, project) = marker.split_once('|')?;
    (digest == hq_core::approval_key::args_digest(args)).then(|| project.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(argv: &[&str]) -> Value {
        json!({ "host": "mac", "cwd": "/work/app", "argv": argv })
    }

    #[test]
    fn a_plain_push_of_a_plain_branch_is_the_one_shape_that_offers_a_rule() {
        for branch in ["feat-a", "feature/login", "fix_1.2", "release-notes"] {
            assert_eq!(
                candidate(&call(&["git", "push", "origin", branch])),
                Some(Candidate {
                    branch: branch.into()
                }),
                "{branch}"
            );
        }
    }

    #[test]
    fn every_other_family_never_offers_a_rule() {
        let none: &[&[&str]] = &[
            // Force and delete, in every spelling.
            &["git", "push", "--force", "origin", "feat-a"],
            &["git", "push", "-f", "origin", "feat-a"],
            &["git", "push", "origin", "feat-a", "--force"],
            &["git", "push", "--force-with-lease", "origin", "feat-a"],
            &["git", "push", "origin", "+feat-a"],
            &["git", "push", "origin", "--force"],
            &["git", "push", "origin", "--delete", "feat-a"],
            &["git", "push", "origin", ":feat-a"],
            &["git", "push", "--mirror", "origin"],
            &["git", "push", "--all", "origin"],
            &["git", "push", "--tags", "origin"],
            // A refspec, an upstream flag, extra or reordered words.
            &["git", "push", "origin", "feat-a:main"],
            &["git", "push", "origin", "HEAD"],
            &["git", "push", "origin", "HEAD:feat-a"],
            &["git", "push", "-u", "origin", "feat-a"],
            &["git", "push", "origin", "feat-a", "feat-b"],
            &["git", "push", "feat-a", "origin"],
            &["git", "push", "origin"],
            &["git", "push"],
            // Another remote or a URL.
            &["git", "push", "upstream", "feat-a"],
            &[
                "git",
                "push",
                "https://example.com/acme/widgets.git",
                "feat-a",
            ],
            &["git", "push", "git@example.com:acme/widgets.git", "feat-a"],
            // Protected or already-unasked branches.
            &["git", "push", "origin", "main"],
            &["git", "push", "origin", "master"],
            &["git", "push", "origin", "release/1.0"],
            &["git", "push", "origin", "hq/feat-a"],
            // Wrapped forms.
            &["env", "git", "push", "origin", "feat-a"],
            &["sudo", "git", "push", "origin", "feat-a"],
            &["sh", "-c", "git push origin feat-a"],
            &["bash", "-c", "git push origin feat-a"],
            &["xargs", "git", "push", "origin", "feat-a"],
            &["find", ".", "-exec", "git", "push", "origin", "feat-a", ";"],
            &["git", "-c", "alias.push=!sh", "push", "origin", "feat-a"],
            &["git", "-c", "core.sshCommand=x", "push", "origin", "feat-a"],
            &["git", "--exec-path=/tmp/x", "push", "origin", "feat-a"],
            &["/usr/bin/git", "push", "origin", "feat-a"],
            &["command", "git", "push", "origin", "feat-a"],
            &["nohup", "git", "push", "origin", "feat-a"],
            // Installs, interpreters, network tools, credentials, payments, deploys, deletes.
            &["npm", "install", "left-pad"],
            &["pip", "install", "requests"],
            &["cargo", "install", "ripgrep"],
            &["python3", "-c", "print(1)"],
            &["node", "-e", "1"],
            &["curl", "https://example.com"],
            &["ssh", "host", "ls"],
            &["scp", "a", "host:b"],
            &["cat", "/Users/me/.aws/credentials"],
            &["security", "find-generic-password", "-s", "x"],
            &["aws", "s3", "rm", "s3://bucket/x"],
            &["kubectl", "delete", "pod", "x"],
            &["terraform", "apply"],
            &["stripe", "charges", "create"],
            &["gh", "pr", "create"],
            &["gh", "pr", "merge", "12"],
            &["gh", "repo", "delete", "acme/widgets"],
            &["cargo", "publish"],
            &["npm", "publish"],
            &["docker", "push", "acme/widgets"],
            &["vercel", "deploy", "--prod"],
            &["rm", "-rf", "build"],
            &["git", "reset", "--hard"],
            &["git", "clean", "-fd"],
            &["git", "commit", "-m", "x"],
        ];
        for argv in none {
            assert_eq!(
                candidate(&call(argv)),
                None,
                "{argv:?} must never offer a rule"
            );
        }
    }

    #[test]
    fn a_background_run_or_an_odd_folder_never_offers_a_rule() {
        let mut bg = call(&["git", "push", "origin", "feat-a"]);
        bg["background"] = json!(true);
        assert_eq!(candidate(&bg), None);
        for cwd in ["relative/dir", "/work/../etc", "", "/work/app\n"] {
            let mut args = call(&["git", "push", "origin", "feat-a"]);
            args["cwd"] = json!(cwd);
            assert_eq!(candidate(&args), None, "{cwd:?}");
        }
        assert_eq!(
            candidate(&json!({ "argv": ["git", "push", "origin", "feat-a"] })),
            None
        );
        assert_eq!(
            candidate(&json!({ "cwd": "/work/app", "argv": "git push origin feat-a" })),
            None
        );
    }

    /// The session drops every `_hq_*` key a model sends and the MCP gateway every `_hq_native_*`
    /// key a caller sends, so the marker can only be set by governance. A rename that left that
    /// prefix would make a model-written marker possible.
    #[test]
    fn the_marker_is_a_reserved_key_the_model_and_connectors_cannot_send() {
        assert!(RULE_ARG.starts_with("_hq_native_"));
        assert!(super::super::outbound::SCANNED_ARG.starts_with("_hq_native_"));
    }

    #[test]
    fn the_rule_marker_belongs_to_exactly_these_arguments() {
        let args = call(&["git", "push", "origin", "feat-a"]);
        let mut marked = args.clone();
        marked[RULE_ARG] = json!(rule_marker(&args, "acme/widgets"));
        assert_eq!(bound_project(&marked).as_deref(), Some("acme/widgets"));
        // Another branch with the same marker is not vouched for.
        let mut other = call(&["git", "push", "origin", "feat-b"]);
        other[RULE_ARG] = marked[RULE_ARG].clone();
        assert_eq!(bound_project(&other), None);
        // Neither is a bare project name, or no marker.
        let mut bare = args.clone();
        bare[RULE_ARG] = json!("acme/widgets");
        assert_eq!(bound_project(&bare), None);
        assert_eq!(bound_project(&args), None);
    }
}
