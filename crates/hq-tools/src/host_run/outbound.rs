//! The outbound check for a `host_run` push that would run with no card.
//!
//! An `hq/` branch push is the one workspace command that carries something out (commit messages
//! and file contents). It runs unasked only when this check is clean, and it is the same check a
//! helper's publish uses (`hq_core::publish_check`): the destination must be the one expected, and
//! every commit the push would send is read on the computer and scanned with the existing
//! credential patterns. Anything it cannot establish makes the push ask instead, never run:
//!
//! - the remote is not `origin`, or `origin` is not a plain GitHub address, or it is not on
//!   `agent_host.publish.repos` when that list is set;
//! - the repository's own configuration redirects a push or names a program a push would run;
//! - the branch is missing locally, or more than [`MAX_COMMITS`] commits would go;
//! - a commit changes a CI, hook or git control file (`refused_path`);
//! - the text of a commit message or change holds a credential shape, or was blanked by the host
//!   (a `[REDACTED]` in the output means the original held one), or is a binary patch (not
//!   readable), or the output was cut or a git call failed.
//!
//! The same check runs again in `execute`, right before the push, for a call governance let
//! through unasked (`SCANNED_ARG`), so a commit added between the two cannot slip past.
//! The destination binding it checks against is `hq_core::publish_check::DestinationBinding`.
//! Today that binding is made from the repository's own `origin`; a job card will supply it.

use hq_core::publish_check::{
    BOUND_REMOTE_NAME, DestinationBinding, ObservedDestination, check_content, check_destination,
    env_secrets, refused_path, repo_slug_of_url,
};
use serde_json::Value;

use crate::agent_host::{ExecAsk, Host, blocking};
use hq_tool_api::util::arg_str;

/// Set by governance, bound to the call's arguments, when it let a push through unasked after this
/// check was clean. `execute` then runs the check again before the push.
pub const SCANNED_ARG: &str = "_hq_native_host_run_scanned";

/// Most commits one unasked push may carry; more asks.
const MAX_COMMITS: usize = 100;
/// Longest one git read of the host may take.
const GIT_TIMEOUT_SECS: u64 = 30;

/// Keys in the repository's own configuration that send a push elsewhere or make it run a program.
const PUSH_KEYS: &str = r"^(core\.sshcommand|core\.gitproxy|core\.askpass|credential\..*|remote\..*\.(receivepack|uploadpack|vcs|pushurl|proxy)|url\..*\.(insteadof|pushinsteadof))$";

/// What one read-only git call on the host gave.
pub struct GitOut {
    pub code: Option<i32>,
    pub text: String,
    /// The host cut the output, or blanked something in it.
    pub cut: bool,
}

/// The result of the check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing found: the push may run with no card.
    Clear,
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

/// Decides one push. `git` runs a read-only git call on the computer (its arguments after
/// `git`) and gives `None` when it could not be run. Pure over that, so tests script the answers.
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
            Some(o) if !o.cut => Ok(o),
            _ => Err(ask(UNREADABLE)),
        }
    };

    // Where it would go.
    let keys = match read(&[
        "config",
        "--show-scope",
        "--name-only",
        "--get-regexp",
        PUSH_KEYS,
    ]) {
        Ok(o) if matches!(o.code, Some(0 | 1)) => o,
        Ok(_) => return ask(UNREADABLE),
        Err(v) => return v,
    };
    if keys
        .text
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .any(|(scope, _)| matches!(scope, "local" | "worktree"))
    {
        return ask("the repository's own settings redirect a push or run a program in it");
    }
    let url = match read(&[
        "config",
        "--get",
        &format!("remote.{BOUND_REMOTE_NAME}.url"),
    ]) {
        Ok(o) if o.code == Some(0) => o.text.trim().to_string(),
        Ok(_) => return ask("the repository has no `origin` address HQ can read"),
        Err(v) => return v,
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

    // What it would send.
    let tip = format!("refs/heads/{branch}");
    let exists = match read(&["rev-parse", "--verify", "--quiet", &tip]) {
        Ok(o) => o.code == Some(0),
        Err(v) => return v,
    };
    if !exists {
        return ask(format!(
            "the branch `{branch}` does not exist in this folder"
        ));
    }
    let range = [tip.as_str(), "--not", "--remotes=origin"];
    let list_args: Vec<&str> = ["rev-list", "--max-count=101"]
        .into_iter()
        .chain(range)
        .collect();
    let commits = match read(&list_args) {
        Ok(o) if o.code == Some(0) => o.text.lines().filter(|l| !l.trim().is_empty()).count(),
        Ok(_) => return ask(UNREADABLE),
        Err(v) => return v,
    };
    if commits == 0 {
        return Verdict::Clear;
    }
    if commits > MAX_COMMITS {
        return ask(format!("it would send more than {MAX_COMMITS} commits"));
    }
    let names: Vec<&str> = ["log", "-m", "--no-renames", "--name-only", "--format="]
        .into_iter()
        .chain(range)
        .collect();
    match read(&names) {
        Ok(o) if o.code == Some(0) => {
            if let Some(path) = o.text.lines().find(|p| refused_path(p).is_some()) {
                return ask(format!("it changes {path}, a CI, hook or git control file"));
            }
        }
        Ok(_) => return ask(UNREADABLE),
        Err(v) => return v,
    }
    let patch: Vec<&str> = [
        "log",
        "-m",
        "-p",
        "-U0",
        "--no-textconv",
        "--no-ext-diff",
        "--no-color",
        "--format=%H%n%B",
    ]
    .into_iter()
    .chain(range)
    .collect();
    match read(&patch) {
        Ok(o) if o.code == Some(0) => {
            if o.text.contains("GIT binary patch")
                || o.text.lines().any(|l| l.starts_with("Binary files "))
            {
                return ask("it sends a binary file, which HQ cannot read for credentials");
            }
            if let Err(why) = check_content(&o.text, secrets) {
                return ask(format!("what it would send is held back: {why}"));
            }
        }
        Ok(_) => return ask(UNREADABLE),
        Err(v) => return v,
    }
    Verdict::Clear
}

/// One read-only git call on the host, with the repository's own hooks, monitor and external
/// transports switched off.
fn run_git(host: &Host, cwd: &str, args: &[&str]) -> Option<GitOut> {
    let mut argv: Vec<String> = [
        "git",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.pager=cat",
        "-c",
        "protocol.ext.allow=never",
        "--no-pager",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    argv.extend(args.iter().map(|s| s.to_string()));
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
