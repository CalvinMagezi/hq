//! The outbound check for a `host_run` push that would run with no card.
//!
//! An `hq/` branch push is the one workspace command that carries something out (commit messages
//! and file contents). It runs unasked only when this check is clean, and it is the same check a
//! helper's publish uses (`hq_core::publish_check`): the destination must be the one expected, and
//! every commit the push would send is read on the computer and scanned with the existing
//! credential patterns. Anything it cannot establish makes the push ask instead, never run.
//!
//! What is pushed is what was checked: a clean verdict carries the commit and the validated
//! address, and the tool pushes `<sha>:refs/heads/<branch>` to that address with the same git
//! hardening as the reads, not the words the model wrote (`Checked::push_argv`). The push asks when:
//!
//! - the remote is not `origin`, or `origin` is not one plain `github.com` address (exactly one
//!   `remote.origin.url`), or it is not on `agent_host.publish.repos` when that list is set;
//! - the repository's own configuration (local or worktree scope) holds any key not on the short
//!   list of what a clone and a branch with an upstream write (`benign_key`). That covers push
//!   refspecs, proxies, `sslVerify`, signing programs, includes, hook paths and credential helpers;
//! - there is an executable `pre-push` hook, a grafts file, a shallow repository or a
//!   `refs/replace` ref (what git would send would not be what was read);
//! - the branch is missing, or more than [`MAX_COMMITS`] commits would go;
//! - a commit changes a CI, hook or git control file (`refused_path`);
//! - the text of a commit message or change holds a credential shape, or carries a mark where the
//!   host blanked or cut text (`publish_check::has_host_marker`), or is a binary patch, or any git
//!   call failed, timed out or was cut.
//!
//! Every read runs with `--no-replace-objects`. The commits to read are those the destination does
//! not already have: the base comes from `git ls-remote` of the validated address, never from the
//! local remote-tracking refs, which a repository can set to anything.
//!
//! The same check runs again in `execute`, right before the push, for a call governance let
//! through unasked (`SCANNED_ARG`), so a commit added between the two cannot slip past.
//! The destination binding it checks against is `hq_core::publish_check::DestinationBinding`.
//! Today that binding is made from the repository's own `origin`; a job card will supply it.
//!
//! Limit: a credential that is encoded, split, encrypted or only a secret in meaning is not found
//! by shape. The destination is the real limit (`docs/security/PUBLISH.md`).

use hq_core::publish_check::{
    BOUND_REMOTE_NAME, DestinationBinding, ObservedDestination, check_content, check_destination,
    env_secrets, has_host_marker, refused_path, repo_slug_of_url,
};
use serde_json::{Value, json};

use crate::agent_host::{ExecAsk, Host, blocking};
use hq_tool_api::util::arg_str;

/// Set by governance, bound to the call's arguments, when it let a push through unasked after this
/// check was clean. `execute` then runs the check again before the push.
pub const SCANNED_ARG: &str = "_hq_native_host_run_scanned";

/// Most commits one unasked push may carry; more asks.
const MAX_COMMITS: usize = 100;
/// Most branches on the destination the check will exclude by name; more asks.
const MAX_REMOTE_HEADS: usize = 300;
/// Longest one git read of the host may take.
const GIT_TIMEOUT_SECS: u64 = 30;
/// Marks a call for a program that is not git (`test`), in the first word.
const TEST_PROGRAM: &str = "!test";

/// The `-c` settings every git call here runs with: no hooks, monitor, pager, external transport,
/// signing, tag following or submodule recursion from the repository's own say.
const HARDENING: [&str; 14] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.pager=cat",
    "-c",
    "protocol.ext.allow=never",
    "-c",
    "push.gpgSign=false",
    "-c",
    "push.followTags=false",
    "-c",
    "push.recurseSubmodules=no",
];

/// What one read-only git call on the host gave.
pub struct GitOut {
    pub code: Option<i32>,
    pub text: String,
    /// The host cut the output.
    pub cut: bool,
}

/// What the check read and cleared: the commit and the address it will push to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub sha: String,
    pub url: String,
    pub branch: String,
}

impl Checked {
    /// The push that sends exactly what was checked, to the validated address, with the same
    /// hardening as the reads and the push-side settings pinned.
    pub fn push_argv(&self) -> Vec<String> {
        let mut argv = vec!["git".to_string()];
        argv.extend(HARDENING.iter().map(|s| s.to_string()));
        argv.extend(
            [
                "--no-replace-objects",
                "--no-pager",
                "push",
                "--no-verify",
                "--no-follow-tags",
                "--no-recurse-submodules",
            ]
            .map(String::from),
        );
        argv.push(self.url.clone());
        argv.push(format!("{}:refs/heads/{}", self.sha, self.branch));
        argv
    }

    /// A clean answer for tests of other crates, which have no computer to read.
    #[cfg(feature = "test-support")]
    pub fn placeholder() -> Self {
        Self {
            sha: "0".repeat(40),
            url: "https://github.com/acme/widgets.git".into(),
            branch: "hq/placeholder".into(),
        }
    }
}

/// `args` with the words replaced by the push that was checked.
pub fn pushed_args(args: &Value, checked: &Checked) -> Value {
    let mut out = args.clone();
    out["argv"] = json!(checked.push_argv());
    out
}

/// The result of the check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing found: the push may run with no card, as this exact push.
    Clear(Checked),
    /// The push must ask, and this is why, in words for the card.
    Ask(String),
}

fn ask(why: impl Into<String>) -> Verdict {
    Verdict::Ask(why.into())
}

/// The remote and branch of an unasked-shape push (`git push [-u] <remote> <branch>`).
pub fn push_target(args: &Value) -> Option<(String, String)> {
    let words: Vec<&str> = args
        .get("argv")?
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<_>>()?;
    match words.as_slice() {
        ["git", "push", remote, branch]
        | ["git", "push", "-u" | "--set-upstream", remote, branch] => {
            Some((remote.to_string(), branch.to_string()))
        }
        _ => None,
    }
}

/// The GitHub address a push would go to, or `None` for any other host or form.
fn github_slug(url: &str) -> Option<String> {
    const HOSTS: [&str; 3] = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ];
    HOSTS
        .iter()
        .any(|h| url.starts_with(h))
        .then(|| repo_slug_of_url(url))
        .flatten()
        .filter(|_| {
            !url.contains(['@', ' '])
                || url.starts_with("git@github.com:")
                || url.starts_with("ssh://git@github.com/")
        })
}

fn is_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Whether a key of the repository's own configuration is what a fresh clone and a branch with an
/// upstream write, and nothing a push or a read could act on. `user.*`, `core.sshCommand` and
/// `credential.*` are deliberately not here.
pub fn benign_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    if matches!(
        key.as_str(),
        "core.repositoryformatversion"
            | "core.filemode"
            | "core.bare"
            | "core.logallrefupdates"
            | "core.ignorecase"
            | "core.precomposeunicode"
            | "remote.origin.url"
            | "remote.origin.fetch"
    ) {
        return true;
    }
    key.strip_prefix("branch.").is_some_and(|rest| {
        ["remote", "merge", "vscode-merge-base"].iter().any(|k| {
            rest.strip_suffix(k)
                .is_some_and(|n| n.ends_with('.') && n.len() > 1)
        })
    })
}

/// Decides one push. `git` runs a read-only call on the computer (the arguments after `git`, or
/// `!test <flag> <path>` for the `test` program) and gives `None` when it could not be run. Pure
/// over that, so tests script the answers.
pub fn decide(
    git: &mut dyn FnMut(&[&str]) -> Option<GitOut>,
    remote: &str,
    branch: &str,
    allowed_repos: &[String],
    secrets: &[String],
) -> Verdict {
    const UNREADABLE: &str = "HQ could not read what this push would send";
    let mut read = |args: &[&str]| -> Result<GitOut, Verdict> {
        match git(args) {
            Some(o) if !o.cut && !has_host_marker(&o.text) => Ok(o),
            _ => Err(ask(UNREADABLE)),
        }
    };
    // `Ok(true)` when the exit code is 0, `Ok(false)` when 1, a hold for anything else.
    macro_rules! yes_no {
        ($args:expr) => {
            match read($args) {
                Ok(o) => match o.code {
                    Some(0) => true,
                    Some(1) => false,
                    _ => return ask(UNREADABLE),
                },
                Err(v) => return v,
            }
        };
    }
    macro_rules! text {
        ($args:expr) => {
            match read($args) {
                Ok(o) if o.code == Some(0) => o.text,
                Ok(_) => return ask(UNREADABLE),
                Err(v) => return v,
            }
        };
    }

    // The repository's own settings: anything not on the short list asks.
    let listed = text!(&["config", "--show-scope", "--list", "--name-only"]);
    for (scope, key) in listed.lines().filter_map(|l| l.split_once('\t')) {
        if matches!(scope, "local" | "worktree") && !benign_key(key) {
            return ask(format!(
                "the repository's own settings hold `{key}`, which a push could act on"
            ));
        }
    }
    // Where it would go: exactly one address.
    let urls = text!(&["config", "--get-all", "remote.origin.url"]);
    let mut urls = urls.lines().map(str::trim).filter(|l| !l.is_empty());
    let (Some(url), None) = (urls.next().map(str::to_string), urls.next()) else {
        return ask("`origin` does not have exactly one address");
    };
    let Some(slug) = github_slug(&url) else {
        return ask("`origin` is not a plain github.com address");
    };
    if !allowed_repos.is_empty() && !allowed_repos.iter().any(|r| r.eq_ignore_ascii_case(&slug)) {
        return ask(format!(
            "{slug} is not on your list of repositories HQ may publish to"
        ));
    }
    let Some(binding) = DestinationBinding::new(&slug, &slug, "hq/*") else {
        return ask("the destination is not one HQ can bind a push to");
    };
    let seen = ObservedDestination {
        remote_name: remote,
        remote_url: &url,
        branch,
    };
    if let Err(why) = check_destination(&binding, &seen) {
        return ask(why);
    }

    // The commit, and anything that would make git send something other than what is read.
    let tip_ref = format!("refs/heads/{branch}^{{commit}}");
    let sha = match read(&["rev-parse", "--verify", "--quiet", &tip_ref]) {
        Ok(o) if o.code == Some(0) && is_sha(o.text.trim()) => o.text.trim().to_string(),
        Ok(_) => {
            return ask(format!(
                "the branch `{branch}` does not exist in this folder"
            ));
        }
        Err(v) => return v,
    };
    if text!(&["rev-parse", "--is-shallow-repository"]).trim() != "false" {
        return ask("the repository is shallow, so what a push sends is not what HQ can read");
    }
    for file in ["info/grafts", "shallow"] {
        let path = text!(&["rev-parse", "--git-path", file]);
        if yes_no!(&[TEST_PROGRAM, "-e", path.trim()]) {
            return ask(format!("the repository has a `{file}` file"));
        }
    }
    if !text!(&["for-each-ref", "--count=1", "refs/replace"])
        .trim()
        .is_empty()
    {
        return ask("the repository replaces objects (`refs/replace`)");
    }
    let hook = text!(&["rev-parse", "--git-path", "hooks/pre-push"]);
    if yes_no!(&[TEST_PROGRAM, "-x", hook.trim()]) {
        return ask("the repository has a pre-push hook");
    }

    // What the destination already has, from the destination itself.
    let remote_heads = text!(&["ls-remote", "--heads", &url]);
    let mut have: Vec<&str> = remote_heads
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(sha, _)| sha)
        .collect();
    have.sort_unstable();
    have.dedup();
    if have.len() > MAX_REMOTE_HEADS || have.iter().any(|h| !is_sha(h)) {
        return ask("what the destination already has could not be read");
    }

    // What it would send.
    let mut list = vec![
        "rev-list",
        "--max-count=101",
        "--ignore-missing",
        sha.as_str(),
    ];
    let mut range = vec![sha.as_str()];
    if !have.is_empty() {
        list.push("--not");
        range.push("--not");
        for h in &have {
            list.push(h);
            range.push(h);
        }
    }
    let commits = text!(&list)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count();
    let checked = Checked {
        sha: sha.clone(),
        url,
        branch: branch.to_string(),
    };
    if commits == 0 {
        return Verdict::Clear(checked);
    }
    if commits > MAX_COMMITS {
        return ask(format!("it would send more than {MAX_COMMITS} commits"));
    }
    let mut names = vec![
        "log",
        "-m",
        "--no-renames",
        "--name-only",
        "--format=",
        "--ignore-missing",
    ];
    names.extend(&range);
    let names = text!(&names);
    if let Some(path) = names.lines().find(|p| refused_path(p).is_some()) {
        return ask(format!("it changes {path}, a CI, hook or git control file"));
    }
    let mut patch = vec![
        "log",
        "-m",
        "-p",
        "-U0",
        "--no-textconv",
        "--no-ext-diff",
        "--no-color",
        "--ignore-missing",
        "--format=%H%n%B",
    ];
    patch.extend(&range);
    let patch = text!(&patch);
    if patch.contains("GIT binary patch") || patch.lines().any(|l| l.starts_with("Binary files ")) {
        return ask("it sends a binary file, which HQ cannot read for credentials");
    }
    if let Err(why) = check_content(&patch, secrets) {
        return ask(format!("what it would send is held back: {why}"));
    }
    Verdict::Clear(checked)
}

/// The words of one read: git with the hardening above and `--no-replace-objects`, or `test` when
/// the first word is [`TEST_PROGRAM`].
fn read_argv(args: &[&str]) -> Vec<String> {
    match args.split_first() {
        Some((&TEST_PROGRAM, rest)) => std::iter::once("test".to_string())
            .chain(rest.iter().map(|s| s.to_string()))
            .collect(),
        _ => std::iter::once("git".to_string())
            .chain(HARDENING.iter().map(|s| s.to_string()))
            .chain(["--no-replace-objects", "--no-pager"].map(String::from))
            .chain(args.iter().map(|s| s.to_string()))
            .collect(),
    }
}

/// One read-only call on the host: git with the hardening above and `--no-replace-objects`, or
/// `test` when the first word is [`TEST_PROGRAM`].
fn run_git(host: &Host, cwd: &str, args: &[&str]) -> Option<GitOut> {
    let argv = read_argv(args);
    let done = host
        .exec(&ExecAsk {
            argv,
            cwd: cwd.to_string(),
            timeout_secs: Some(GIT_TIMEOUT_SECS),
        })
        .ok()?;
    if done.timed_out {
        return None;
    }
    Some(GitOut {
        code: done.exit_code,
        text: done.stdout,
        cut: done.truncated,
    })
}

/// What the check answers in a test of another crate, which has no computer to read, per branch
/// name (so tests running in threads do not meet each other's answers).
#[cfg(feature = "test-support")]
static TEST_VERDICTS: std::sync::Mutex<Vec<(String, Verdict)>> = std::sync::Mutex::new(Vec::new());

/// Makes [`check_push`] answer `verdict` for pushes of `branch` in this process.
#[cfg(feature = "test-support")]
pub fn set_test_verdict(branch: &str, verdict: Verdict) {
    let mut all = TEST_VERDICTS.lock().unwrap();
    all.retain(|(b, _)| b != branch);
    all.push((branch.to_string(), verdict));
}

/// Checks the push in `args` on its computer. `None` when `args` is not an unasked-shape push.
pub async fn check_push(args: &Value) -> Option<Verdict> {
    let (remote, branch) = push_target(args)?;
    #[cfg(feature = "test-support")]
    if let Some((_, v)) = TEST_VERDICTS
        .lock()
        .unwrap()
        .iter()
        .find(|(b, _)| *b == branch)
    {
        return Some(v.clone());
    }
    let named = arg_str(args, "host").trim().to_string();
    let cwd = arg_str(args, "cwd");
    let allowed = hq_core::config::HqConfig::load()
        .map(|c| c.agent_host.publish.repos)
        .unwrap_or_default();
    let secrets = env_secrets();
    let verdict = blocking(move || {
        let host = crate::agent_host::host(Some(&named)).ok()?;
        Some(decide(
            &mut |a| run_git(&host, &cwd, a),
            &remote,
            &branch,
            &allowed,
            &secrets,
        ))
    })
    .await;
    Some(match verdict {
        Ok(Some(v)) => v,
        _ => ask("HQ could not reach the computer to check what this push would send"),
    })
}

/// What a card says first when the check held a push back.
pub fn card_note(why: &str) -> String {
    format!(
        "HQ checks what a push sends before it goes without a card, and held this one back: {why}. Check the commits, then answer."
    )
}

#[cfg(test)]
mod tests;
