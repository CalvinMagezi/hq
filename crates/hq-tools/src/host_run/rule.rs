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

/// Whether `args` is a push the tool may send as the one that was checked: [`candidate`]'s shape,
/// or the same with `-u`. A rule is only ever made for the first; walk-away lets either through.
pub fn pushes_one_branch(args: &Value) -> bool {
    if jobs::background(args) {
        return false;
    }
    super::outbound::push_target(args).is_some_and(|(remote, branch)| {
        remote == hq_core::publish_check::BOUND_REMOTE_NAME && plain_branch(&branch)
    })
}

/// A branch a rule may name: plain (`hq_core::publish_check::is_plain_branch_name`, the same test
/// a declined push is read with), not under `hq/` (those already run with no card after the
/// outbound check, so a rule adds nothing), and not one the destination binding refuses.
fn plain_branch(w: &str) -> bool {
    hq_core::publish_check::is_plain_branch_name(w)
        && !w.starts_with("hq/")
        && DestinationBinding::new("a/b", "a/b", w).is_some()
}

/// The shape a rule for one kind of command in one folder stores.
pub const KIND_SHAPE: &str = hq_core::rule_words::SHAPE_KIND;

/// The workspace kinds that may earn a rule, by label. An allow-list of four local, reversible
/// shapes: nothing that runs the project's own code (`cargo`, `npm`, `make`, `pytest`, `go`),
/// nothing that reaches a cloud account, no push of any kind, no clone, no merge or pull that
/// changes the tree from outside, no `mkdir` or `touch`. A kind is offered only by being listed.
const KIND_LABELS: &[&str] = &["git add", "git commit", "git fetch", "git switch"];

/// A call that may earn a rule for its kind: the computer, the folder and the kind's label, each
/// trimmed the way the chat's own command allow reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindCandidate {
    pub host: String,
    pub cwd: String,
    pub label: String,
}

impl KindCandidate {
    /// What a rule stores as its project: the computer and the folder, because for a kind the
    /// folder is the thing the owner trusts.
    pub fn project(&self) -> String {
        format!("{}:{}", self.host, self.cwd)
    }
}

/// `Some` when `args` is a listed workspace kind, on a named computer, in a plain folder, and
/// not a background job.
pub fn kind_candidate(args: &Value) -> Option<KindCandidate> {
    if jobs::background(args) {
        return None;
    }
    let text = |k: &str| {
        args.get(k)
            .and_then(Value::as_str)
            .map(|v| v.trim().to_string())
    };
    let (host, cwd) = (text("host")?, text("cwd")?);
    // The project is `<computer>:<folder>`, so the computer's name holds no colon.
    if host.is_empty()
        || host.chars().count() > 60
        || host.chars().any(|c| c.is_control() || c == ':')
        || cwd.chars().any(char::is_control)
    {
        return None;
    }
    let kind = super::class::workspace_kind(args)?;
    if kind.runs_project_code || kind.cloud || !KIND_LABELS.contains(&kind.label.as_str()) {
        return None;
    }
    Some(KindCandidate {
        host,
        cwd,
        label: kind.label,
    })
}

/// What a rule stores as the destination: the repository and the branch.
pub fn destination(project: &str, branch: &str) -> String {
    format!("{project}:{branch}")
}

type Cover = Box<dyn Fn() -> bool + Send + Sync>;

/// Rules that let a call through, each with the check that says whether the rule still holds, by
/// the digest of the call's arguments. Governance adds one when a rule covers a call; the tool
/// takes it right before it pushes. The check is the owner's store read again, so a rule removed
/// (or Stop everything) between the first read and the push is felt. Not the store itself: this
/// crate never names it.
static VOUCHED: std::sync::Mutex<Vec<(String, std::time::Instant, Cover)>> =
    std::sync::Mutex::new(Vec::new());
/// A vouch nobody used within this long is dropped.
const VOUCH_LASTS: std::time::Duration = std::time::Duration::from_secs(600);

/// Governance: a rule covers this call, and `still_covers` says whether it still does.
pub fn vouch(args: &Value, still_covers: impl Fn() -> bool + Send + Sync + 'static) {
    let digest = hq_core::approval_key::args_digest(args);
    let mut all = VOUCHED.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|(d, at, _)| *d != digest && at.elapsed() < VOUCH_LASTS);
    all.push((digest, std::time::Instant::now(), Box::new(still_covers)));
}

/// The tool, right before the push: the rule that let this call through must still cover it. One
/// look per vouch; a call nobody vouched for, a vouch used already and a rule that is gone all
/// refuse.
pub fn confirm(args: &Value) -> Result<(), &'static str> {
    let digest = hq_core::approval_key::args_digest(args);
    let taken = {
        let mut all = VOUCHED.lock().unwrap_or_else(|e| e.into_inner());
        let at = all.iter().position(|(d, _, _)| *d == digest);
        at.map(|i| all.swap_remove(i))
    };
    match taken {
        Some((_, at, check)) if at.elapsed() < VOUCH_LASTS && check() => Ok(()),
        Some(_) => Err("the owner's rule for this push is gone"),
        None => Err("no rule vouched for this push"),
    }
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
    fn a_push_is_confirmed_only_while_its_rule_still_covers_and_only_once() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let args = call(&["git", "push", "origin", "feat-confirm"]);
        assert!(confirm(&args).is_err(), "nobody vouched");
        let live = Arc::new(AtomicBool::new(true));
        let flag = live.clone();
        vouch(&args, move || flag.load(Ordering::SeqCst));
        // Another call's confirmation is not this one's.
        assert!(confirm(&call(&["git", "push", "origin", "feat-other"])).is_err());
        assert!(confirm(&args).is_ok());
        assert!(confirm(&args).is_err(), "a vouch is used once");
        // The rule is removed after the vouch and before the push.
        let flag = live.clone();
        vouch(&args, move || flag.load(Ordering::SeqCst));
        live.store(false, Ordering::SeqCst);
        assert!(confirm(&args).is_err());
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

    fn kind_of(argv: &[&str]) -> Option<String> {
        kind_candidate(&call(argv)).map(|k| k.label)
    }

    #[test]
    fn four_local_git_kinds_may_earn_a_rule_in_their_folder() {
        let k = kind_candidate(&call(&["git", "commit", "-m", "Fix typo"])).unwrap();
        assert_eq!(k.label, "git commit");
        assert_eq!(k.project(), "mac:/work/app");
        assert_eq!(kind_of(&["git", "add", "-A"]).as_deref(), Some("git add"));
        assert_eq!(
            kind_of(&["git", "fetch", "origin"]).as_deref(),
            Some("git fetch")
        );
        assert_eq!(
            kind_of(&["git", "switch", "feature-x"]).as_deref(),
            Some("git switch")
        );
    }

    #[test]
    fn every_other_kind_never_offers_a_rule() {
        let none: &[&[&str]] = &[
            // Runs the project's own code.
            &["cargo", "test"],
            &["cargo", "build"],
            &["npm", "test"],
            &["bun", "run", "build"],
            &["go", "test", "./..."],
            &["make", "test"],
            &["pytest"],
            // Goes out, merges from outside, or changes the tree from elsewhere.
            &["git", "push", "origin", "hq/feat-a"],
            &["git", "push", "origin", "feat-a"],
            &["git", "pull", "--ff-only"],
            &["git", "merge", "feature-x"],
            &["git", "cherry-pick", "abc123"],
            &["git", "clone", "https://github.com/acme/widgets"],
            &["git", "stash"],
            &["git", "restore", "--staged", "a.txt"],
            // Not a listed shape at all: a flag that runs another program, a path out of the folder.
            &["git", "-c", "core.sshCommand=x", "fetch", "origin"],
            &["git", "commit", "--amend", "-m", "x"],
            &["git", "fetch", "https://example.com/a.git"],
            &["git", "add", "../secrets"],
            &["mkdir", "out"],
            &["touch", "a.txt"],
            &["sh", "-c", "git commit -m x"],
            &["env", "git", "commit", "-m", "x"],
            &["sudo", "git", "add", "-A"],
            &["rm", "-rf", "build"],
            &["gh", "pr", "create"],
            &["gcloud", "compute", "instances", "list"],
        ];
        for argv in none {
            assert_eq!(kind_of(argv), None, "{argv:?}");
        }
    }

    #[test]
    fn a_kind_needs_a_named_computer_a_plain_folder_and_no_background_job() {
        let ok = json!({ "host": "mac", "cwd": "/work/app", "argv": ["git", "add", "-A"] });
        assert!(kind_candidate(&ok).is_some());
        for bad in [
            json!({ "cwd": "/work/app", "argv": ["git", "add", "-A"] }),
            json!({ "host": "", "cwd": "/work/app", "argv": ["git", "add", "-A"] }),
            json!({ "host": "a:b", "cwd": "/work/app", "argv": ["git", "add", "-A"] }),
            json!({ "host": "mac", "cwd": "work/app", "argv": ["git", "add", "-A"] }),
            json!({ "host": "mac", "cwd": "/etc", "argv": ["git", "add", "-A"] }),
            json!({ "host": "mac", "cwd": "/work/../etc/x", "argv": ["git", "add", "-A"] }),
            json!({ "host": "mac", "cwd": "/work/app", "argv": ["git", "add", "-A"], "background": true }),
        ] {
            assert!(kind_candidate(&bad).is_none(), "{bad}");
        }
    }
}
