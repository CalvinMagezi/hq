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
//!   list of what a clone, a branch with an upstream, a per-repository commit identity, Git LFS
//!   and a linked worktree write (`benign_key`). That covers push refspecs, proxies, `sslVerify`,
//!   signing programs, includes and credential helpers;
//! - there is an executable `pre-push` hook in the default folder or wherever `core.hooksPath`
//!   (any scope) points, unless it is this project's own ([`REPO_HOOK`]), whose check for private
//!   words and author addresses HQ then makes itself; a grafts file, a shallow repository or a
//!   `refs/replace` ref (what git would send would not be what was read);
//! - the branch is missing, or more than [`MAX_COMMITS`] commits would go;
//! - a commit changes a CI, hook or git control file (`refused_path`);
//! - the author or committer (name, email) or an extra header of a commit, read raw, or the text of
//!   a commit message or change holds a credential shape, or carries a mark where the
//!   host blanked or cut text (`publish_check::has_host_marker`), or is a binary patch, or any git
//!   call failed, timed out or was cut;
//! - the repository is HQ's own, which anybody can read, and a commit message or an added line holds
//!   a private detail of the owner (`hq_core::private_details`).
//!
//! Every read runs with `--no-replace-objects`. The commits to read are those the destination does
//! not already have: the base comes from `git ls-remote` of the validated address, never from the
//! local remote-tracking refs, which a repository can set to anything.
//!
//! The same check runs again in `execute`, right before the push, for a call governance let
//! through unasked (`SCANNED_ARG`), so a commit added between the two cannot slip past. The push
//! itself runs from a throwaway bare repository that borrows the work repository's objects
//! ([`push_script`]), so configuration written into the work folder after the last read is never
//! read by the push. After a push that went, the tool records
//! `refs/remotes/origin/<branch>` (and the upstream for `-u`) with [`record_push`].
//! The destination binding it checks against is `hq_core::publish_check::DestinationBinding`.
//! Today that binding is made from the repository's own `origin`; a job card will supply it.
//!
//! Limit: a credential that is encoded, split, encrypted or only a secret in meaning is not found
//! by shape. The destination is the real limit (`docs/security/PUBLISH.md`).

use hq_core::private_details;
use hq_core::private_words::{PrivateWords, is_public_address};
use hq_core::publish_check::{
    DestinationBinding, ObservedDestination, check_content, check_destination, env_secrets,
    has_host_marker, refused_path, repo_slug_of_url,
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
const HARDENING: [&str; 16] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.commitGraph=false",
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

/// The shell script behind [`Checked::push_argv`]; `$1` is the commit, `$2` the address, `$3` the
/// branch. It makes a scratch bare repository under `$TMPDIR`, points its `objects/info/alternates`
/// at the work repository's object store (the common git directory, so a linked worktree works),
/// and pushes `$1:refs/heads/$3` to `$2` from there. Git then reads the scratch repository's empty
/// configuration plus the owner's own global one, never the work folder's `.git/config`, so a
/// `url.*.insteadOf`, `credential.helper`, `http.*` or `core.sshCommand` written there after the
/// check cannot redirect the push or run a program. The scratch directory is removed on every exit.
/// The remote-tracking update stays in the real repository ([`Checked::tracking_argvs`]).
pub fn push_script() -> String {
    let h = HARDENING
        .iter()
        .map(|w| format!("'{w}'"))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        r#"t=$(mktemp -d "${{TMPDIR:-/tmp}}/hq-push.XXXXXX") || exit 1
trap 'rm -rf "$t"' EXIT
trap 'exit 130' HUP INT TERM
c=$(git {h} --no-replace-objects --no-pager rev-parse --git-common-dir) || exit 1
c=$(cd "$c" && pwd -P) || exit 1
git {h} --no-pager init --bare --quiet --template= "$t/r" || exit 1
printf '%s\n' "$c/objects" > "$t/r/objects/info/alternates" || exit 1
git {h} --no-replace-objects --no-pager --git-dir="$t/r" push --no-verify --no-follow-tags --no-recurse-submodules "$2" "$1:refs/heads/$3"
"#
    )
}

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
    /// The words asked for `-u`, so the branch gets an upstream once the push went.
    pub set_upstream: bool,
}

impl Checked {
    /// The push that sends exactly what was checked, to the validated address, with the same
    /// hardening as the reads and the push-side settings pinned. It runs as one unit: `sh -c` a
    /// fixed script ([`push_script`]) with the commit, address and branch as positional words, so
    /// nothing checked is spliced into shell text. The script pushes from a throwaway bare
    /// repository that borrows the work repository's objects, so the work folder's own
    /// configuration is not read by the push.
    pub fn push_argv(&self) -> Vec<String> {
        vec![
            "sh".into(),
            "-c".into(),
            push_script(),
            "hq-push".into(),
            self.sha.clone(),
            self.url.clone(),
            self.branch.clone(),
        ]
    }

    /// What to record in the work folder after the push to the address went through: git did not
    /// move `refs/remotes/origin/<branch>` (it pushed to a URL, not to the remote name), so `gh pr
    /// create` and `git status` would not know the branch was sent. With `-u`, the upstream too.
    /// Same hardening as the reads; each call is one argv.
    pub fn tracking_argvs(&self) -> Vec<Vec<String>> {
        let git = |rest: Vec<String>| {
            let mut argv = vec!["git".to_string()];
            argv.extend(HARDENING.iter().map(|s| s.to_string()));
            argv.extend(["--no-replace-objects", "--no-pager"].map(String::from));
            argv.extend(rest);
            argv
        };
        let b = &self.branch;
        let mut calls = vec![git(vec![
            "update-ref".into(),
            format!("refs/remotes/origin/{b}"),
            self.sha.clone(),
        ])];
        if self.set_upstream {
            calls.push(git(vec![
                "config".into(),
                format!("branch.{b}.remote"),
                "origin".into(),
            ]));
            calls.push(git(vec![
                "config".into(),
                format!("branch.{b}.merge"),
                format!("refs/heads/{b}"),
            ]));
        }
        calls
    }

    /// A clean answer for tests of other crates, which have no computer to read.
    #[cfg(feature = "test-support")]
    pub fn placeholder() -> Self {
        Self {
            sha: "0".repeat(40),
            url: "https://github.com/acme/widgets.git".into(),
            branch: "hq/placeholder".into(),
            set_upstream: false,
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

/// Whether the unasked-shape push asked for `-u`.
pub fn upstream_asked(args: &Value) -> bool {
    args.get("argv")
        .and_then(Value::as_array)
        .and_then(|w| w.get(2))
        .and_then(Value::as_str)
        .is_some_and(|w| matches!(w, "-u" | "--set-upstream"))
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
/// upstream write, plus what a per-repository commit identity, Git LFS and a linked worktree add:
/// `user.name` and `user.email` (scanned with every commit), `lfs.repositoryformatversion`,
/// `extensions.worktreeConfig`, `remote.origin.gh-resolved` (written by `gh repo set-default`) and `core.hooksPath` (a push runs with hooks off; a real `pre-push`
/// hook still asks, wherever it is). `core.sshCommand`, `credential.*` and the other `user.*` keys
/// are deliberately not here.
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
            | "core.hookspath"
            | "user.name"
            | "user.email"
            | "lfs.repositoryformatversion"
            | "extensions.worktreeconfig"
            | "remote.origin.url"
            | "remote.origin.fetch"
            | "remote.origin.gh-resolved"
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

/// The id git gives `scripts/git-hook.sh`, the hook this project installs in its own clones: it runs
/// the check for personal data. A push from the throwaway repository runs no hook, so where this
/// one is installed HQ makes the same check itself ([`Limits::words`], author addresses) instead of
/// asking each time. Any other hook, or this one with a single byte changed, still asks.
const REPO_HOOK: &str = "8e2ac620698197b665ee30b1dc0c65c31a89f1df";

/// Decides one push. `git` runs a read-only call on the computer (the arguments after `git`, or
/// `!test <flag> <path>` for the `test` program) and gives `None` when it could not be run. Pure
/// over that, so tests script the answers.
pub fn decide(
    git: &mut dyn FnMut(&[&str]) -> Option<GitOut>,
    remote: &str,
    branch: &str,
    limits: &Limits,
) -> Verdict {
    decide_bound(git, remote, branch, HQ_BRANCHES, limits, &mut None)
}

/// What a push is held against.
pub struct Limits {
    /// The repositories HQ may publish to; empty means any.
    pub repos: Vec<String>,
    /// Secrets of this process, looked for as they are.
    pub secrets: Vec<String>,
    /// HQ's own repository, which anybody can read: a push there is read for private details too.
    pub public_repo: String,
    /// The owner's names, looked for there.
    pub names: Vec<String>,
    /// The owner's private words, looked for there and where the repository installed
    /// [`REPO_HOOK`]. A list that cannot be read holds such a push back.
    pub words: Result<PrivateWords, String>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            repos: Vec::new(),
            secrets: Vec::new(),
            public_repo: String::new(),
            names: Vec::new(),
            words: Ok(PrivateWords::default()),
        }
    }
}

impl Limits {
    /// The ones in force now.
    fn now() -> Self {
        let config = hq_core::config::HqConfig::load_cached().unwrap_or_default();
        Self {
            repos: config.agent_host.publish.repos.clone(),
            secrets: env_secrets(),
            public_repo: config.agent_host.update.repo().to_string(),
            names: super::own_repo::owner_names(&config),
            words: PrivateWords::load(),
        }
    }
}

/// The branches an unasked push may name: HQ's own.
const HQ_BRANCHES: &str = "hq/*";

/// [`decide`] for a destination whose branch pattern the caller fixes (a rule's one branch).
/// `project` gets the repository `origin` names as soon as it is read, even when the push then
/// has to ask, so a decline can still find the rule it belongs to.
pub fn decide_bound(
    git: &mut dyn FnMut(&[&str]) -> Option<GitOut>,
    remote: &str,
    branch: &str,
    pattern: &str,
    limits: &Limits,
    project: &mut Option<String>,
) -> Verdict {
    let (allowed_repos, secrets) = (&limits.repos, &limits.secrets);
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
    *project = Some(slug.clone());
    if !allowed_repos.is_empty() && !allowed_repos.iter().any(|r| r.eq_ignore_ascii_case(&slug)) {
        return ask(format!(
            "{slug} is not on your list of repositories HQ may publish to"
        ));
    }
    let Some(binding) = DestinationBinding::new(&slug, &slug, pattern) else {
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
    // The reads pin `core.hooksPath=/dev/null`, so where a hook would be found is worked out here:
    // the default folder under the common git dir, and every configured `core.hooksPath` (any
    // scope), each resolved by git, a relative one also from the top of the work folder.
    let common = text!(&["rev-parse", "--git-common-dir"]);
    let mut hooks = vec![format!(
        "{}/hooks/pre-push",
        common.trim().trim_end_matches('/')
    )];
    // Exit 1 is "no such key", which is the common case (`command` scope alone is the pin).
    let configured = match read(&["config", "--show-scope", "--get-all", "core.hooksPath"]) {
        Ok(o) if matches!(o.code, Some(0 | 1)) => o.text,
        Ok(_) => return ask(UNREADABLE),
        Err(v) => return v,
    };
    let values: Vec<&str> = configured
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(scope, v)| *scope != "command" && !v.is_empty())
        .map(|(_, v)| v)
        .collect();
    if !values.is_empty() {
        let top = text!(&["rev-parse", "--show-toplevel"]);
        for v in values {
            let setting = format!("core.hooksPath={v}");
            let path = text!(&["-c", &setting, "rev-parse", "--git-path", "hooks/pre-push"]);
            let path = path.trim().to_string();
            if !path.starts_with('/') {
                hooks.push(format!("{}/{path}", top.trim().trim_end_matches('/')));
            }
            hooks.push(path);
        }
    }
    let mut checks_words = false;
    for hook in &hooks {
        if yes_no!(&[TEST_PROGRAM, "-x", hook]) {
            if text!(&["hash-object", "--no-filters", "--", hook]).trim() != REPO_HOOK {
                return ask("the repository has a pre-push hook");
            }
            checks_words = true;
        }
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
        set_upstream: false,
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
    // What a commit carries outside its message and files: author and committer name and email,
    // and any extra header, as git stored them.
    let mut headers = vec![
        "log",
        "-s",
        "--format=raw",
        "--no-abbrev-commit",
        "--ignore-missing",
    ];
    headers.extend(&range);
    let headers = text!(&headers);
    if let Err(why) = check_content(&headers, secrets) {
        return ask(format!("what it would send is held back: {why}"));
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
    let public = slug.eq_ignore_ascii_case(&limits.public_repo);
    if checks_words {
        let mut people = headers
            .lines()
            .filter(|l| l.starts_with("author ") || l.starts_with("committer "));
        if !people.all(|l| {
            l.split_once('<')
                .and_then(|(_, r)| r.split_once('>'))
                .is_some_and(|(address, _)| is_public_address(address))
        }) {
            return ask("a commit names an address that is not a GitHub no-reply one");
        }
    }
    if checks_words || public {
        match limits.words.clone().map(|w| w.for_repo(&slug)) {
            Err(why) => return ask(why),
            Ok(w) if [&headers, &names, &patch].iter().any(|t| w.found_in(t)) => {
                return ask(
                    "it holds a word from your private list or the wording of one of your tasks",
                );
            }
            Ok(_) => {}
        }
    }
    if public {
        let sent = messages(&headers).chain(added(&patch, &names));
        if private_details::found(sent, &private_details::name_words(&limits.names)) {
            return ask(
                "anybody can read this repository, and what it would send holds a private detail (a home folder, an email address, a phone number or your name)",
            );
        }
    }
    Verdict::Clear(checked)
}

/// The lines of the commit messages in `log --format=raw`, which prints them behind four spaces.
/// The author and committer are left out: they are on every commit the repository already shows.
fn messages(headers: &str) -> impl Iterator<Item = &str> {
    headers.lines().filter_map(|l| l.strip_prefix("    "))
}

/// The lines a patch adds. The `+++` line that names a file is not one, and is known by the name
/// being on the list of changed files, not by its look, so an added line cannot pass for it.
fn added<'a>(patch: &'a str, names: &str) -> impl Iterator<Item = &'a str> {
    let headings: std::collections::HashSet<String> = names
        .lines()
        .flat_map(|name| [format!("+++ b/{name}"), format!("+++ b/{name}\t")])
        .collect();
    patch
        .lines()
        .filter(move |l| !headings.contains(*l))
        .filter_map(|l| l.strip_prefix('+'))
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
pub(super) fn run_git(host: &Host, cwd: &str, args: &[&str]) -> Option<GitOut> {
    let argv = read_argv(args);
    let done = host
        .exec(&ExecAsk {
            argv,
            cwd: cwd.to_string(),
            timeout_secs: Some(GIT_TIMEOUT_SECS),
            wall: None,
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

/// After a push that went to the address: records it in the work folder (`Checked::tracking_argvs`).
/// `Err` says what did not work; the push itself has already happened and stays done.
pub fn record_push(host: &Host, cwd: &str, checked: &Checked) -> Result<(), String> {
    for argv in checked.tracking_argvs() {
        let done = host
            .exec(&ExecAsk {
                argv,
                cwd: cwd.to_string(),
                timeout_secs: Some(GIT_TIMEOUT_SECS),
                wall: None,
            })
            .map_err(|e| format!("{e}"))?;
        if done.timed_out || done.exit_code != Some(0) {
            return Err("git could not record it".into());
        }
    }
    Ok(())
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
    Some(run_check(args, &remote, &branch, HQ_BRANCHES).await.1)
}

/// What the check read for a push that may run under a rule: the repository `origin` names (when
/// it could be read) and the verdict for exactly this one branch. `None` when `args` is not a
/// plain push of a branch. The branch is the pattern, so the destination check refuses a
/// protected branch, another remote and any address `origin` does not give.
pub async fn check_rule_push(args: &Value) -> Option<(Option<String>, Verdict)> {
    let (remote, branch) = push_target(args)?;
    #[cfg(feature = "test-support")]
    if let Some((_, project, v)) = TEST_RULE_VERDICTS
        .lock()
        .unwrap()
        .iter()
        .find(|(b, _, _)| *b == branch)
    {
        return Some((project.clone(), v.clone()));
    }
    Some(run_check(args, &remote, &branch, &branch).await)
}

/// What [`check_rule_push`] answers in a test of another crate, per branch name.
#[cfg(feature = "test-support")]
static TEST_RULE_VERDICTS: std::sync::Mutex<Vec<(String, Option<String>, Verdict)>> =
    std::sync::Mutex::new(Vec::new());

/// Makes [`check_rule_push`] answer `project` and `verdict` for pushes of `branch` in this process.
#[cfg(feature = "test-support")]
pub fn set_test_rule_verdict(branch: &str, project: Option<&str>, verdict: Verdict) {
    let mut all = TEST_RULE_VERDICTS.lock().unwrap();
    all.retain(|(b, _, _)| b != branch);
    all.push((branch.to_string(), project.map(str::to_string), verdict));
}

async fn run_check(
    args: &Value,
    remote: &str,
    branch: &str,
    pattern: &str,
) -> (Option<String>, Verdict) {
    let named = arg_str(args, "host").trim().to_string();
    let cwd = arg_str(args, "cwd");
    let (remote, branch, pattern) = (remote.to_string(), branch.to_string(), pattern.to_string());
    let verdict = blocking(move || {
        let host = crate::agent_host::host(Some(&named)).ok()?;
        let mut project = None;
        let verdict = decide_bound(
            &mut |a| run_git(&host, &cwd, a),
            &remote,
            &branch,
            &pattern,
            &Limits::now(),
            &mut project,
        );
        Some((project, verdict))
    })
    .await;
    let upstream = upstream_asked(args);
    match verdict {
        Ok(Some((project, Verdict::Clear(c)))) => (
            project,
            Verdict::Clear(Checked {
                set_upstream: upstream,
                ..c
            }),
        ),
        Ok(Some((project, v))) => (project, v),
        _ => (
            None,
            ask("HQ could not reach the computer to check what this push would send"),
        ),
    }
}

/// What a card says first when the check held a push back.
pub fn card_note(why: &str) -> String {
    format!(
        "HQ checks what a push sends before it goes without a card, and held this one back: {why}. Check the commits, then answer."
    )
}

#[cfg(test)]
mod tests;
