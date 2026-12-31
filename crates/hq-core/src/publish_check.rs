//! Mechanical checks shared by everything that publishes on an agent's behalf: the `hq/` branch
//! tool for a tarball checkout (`github_write`) and the host's push for a helper's own worktree.
//! One copy, so the two paths cannot drift on what counts as a branch name, a credential or a
//! path that is never pushed.

use regex::Regex;
use std::sync::LazyLock;

pub const MAX_BRANCH_CHARS: usize = 100;
/// GitHub's own limits, checked before anything is pushed so a refusal never comes halfway.
pub const MAX_TITLE_CHARS: usize = 256;
pub const MAX_BODY_CHARS: usize = 65_536;

/// Branches HQ never pushes from a helper, whatever the remote calls its default.
const PROTECTED_BRANCHES: [&str; 3] = ["main", "master", "develop"];
const PROTECTED_PREFIXES: [&str; 2] = ["release/", "releases/"];

/// Directories whose contents run with the repository's secrets or change how CI runs.
const CI_DIRS: [&str; 4] = [".github", ".circleci", ".buildkite", ".gitlab"];
/// Single files that configure CI or a git hook runner.
const CI_FILES: [&str; 7] = [
    ".gitlab-ci.yml",
    "azure-pipelines.yml",
    "Jenkinsfile",
    "bitbucket-pipelines.yml",
    ".travis.yml",
    "lefthook.yml",
    ".pre-commit-config.yaml",
];
const HOOK_DIRS: [&str; 2] = [".husky", ".githooks"];

static BRANCH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]*(/[A-Za-z0-9][A-Za-z0-9._-]*)*$").unwrap()
});

/// Plain names joined by `/`, each one a name git accepts for a branch component.
pub fn check_branch(name: &str) -> Result<(), &'static str> {
    let parts_ok = name
        .split('/')
        .all(|part| !part.ends_with(".lock") && !part.ends_with('.'));
    let ok =
        BRANCH.is_match(name) && name.len() <= MAX_BRANCH_CHARS && !name.contains("..") && parts_ok;
    if ok {
        Ok(())
    } else {
        Err("`branch` must be plain names joined by /, such as fix-plant-log")
    }
}

/// Longest branch name a rule or a push word may carry.
const MAX_PLAIN_BRANCH_CHARS: usize = 80;

/// A branch named the way a person types it, with nothing git reads as more than a name: letters,
/// digits and `_-./`, no leading `-`, `/` or `.`, no trailing `/`, not `HEAD`, at most 80
/// characters. So `+feat`, `HEAD:feat`, `a:b`, `:feat`, `--force` and every refspec are not plain.
/// The one definition behind both the shape a rule may name (`hq_tools::host_run::rule`) and the
/// words of a declined push that retire a rule by its branch (`hq_db::approval_rules`).
pub fn is_plain_branch_name(w: &str) -> bool {
    !w.is_empty()
        && w.len() <= MAX_PLAIN_BRANCH_CHARS
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-/.".contains(c))
        && !w.starts_with(['-', '/', '.'])
        && !w.ends_with('/')
        && w != "HEAD"
}

/// A branch a helper may never publish: the usual defaults, release lines, and `default`
/// (what the remote's HEAD names, when the caller knows it).
pub fn is_protected_branch(name: &str, default: Option<&str>) -> bool {
    PROTECTED_BRANCHES.contains(&name)
        || PROTECTED_PREFIXES.iter().any(|p| name.starts_with(p))
        || default.is_some_and(|d| d == name)
}

/// Why a changed path is never pushed from a helper, or `None` when it may be. Matches on
/// every component so a nested `.github` is caught as well as the root one.
pub fn refused_path(path: &str) -> Option<&'static str> {
    let parts: Vec<&str> = path.split('/').collect();
    let last = parts.last().copied().unwrap_or_default();
    if parts.iter().any(|p| CI_DIRS.contains(p)) {
        return Some("CI configuration runs with the repository's secrets");
    }
    if parts.iter().any(|p| HOOK_DIRS.contains(p)) {
        return Some("hook configuration runs code on every contributor's machine");
    }
    if CI_FILES.contains(&last) {
        return Some("CI or hook configuration runs code outside review");
    }
    if parts.contains(&".git") || last.starts_with(".git") {
        return Some("git control files change how the repository behaves");
    }
    None
}

/// The name of the call HQ keeps beside a card asking to push a workflow change.
pub const PUBLISH_WORKFLOWS_CALL: &str = "publish_workflows";

/// Most workflow files one publish may carry, and the most their patch may take, so the card
/// the owner reads can hold every changed line.
pub const MAX_WORKFLOW_FILES: usize = 8;
pub const MAX_WORKFLOW_DIFF_BYTES: usize = 12 * 1024;

/// A GitHub Actions workflow file: the one kind of CI file a publish may carry, and only once the
/// owner has read the change and said yes. Workflows are only read from the root folder, so a
/// nested `.github` is not one.
pub fn is_workflow_file(path: &str) -> bool {
    path.strip_prefix(".github/workflows/").is_some_and(|name| {
        !name.contains('/') && (name.ends_with(".yml") || name.ends_with(".yaml"))
    })
}

/// `owner/name` from a remote URL (`https://host/owner/name.git`, `git@host:owner/name.git`,
/// `ssh://git@host/owner/name`, a local path ending in `owner/name.git`): its last two path
/// parts. `None` for anything with fewer, or with a part that is not a plain repository name.
/// Whether a path is prose (markdown, text, reStructuredText, or under `docs/`), not code.
pub fn is_doc_path(path: &str) -> bool {
    const DOC_EXTENSIONS: [&str; 4] = [".md", ".mdx", ".txt", ".rst"];
    let p = path.to_ascii_lowercase();
    DOC_EXTENSIONS.iter().any(|e| p.ends_with(e)) || p.starts_with("docs/")
}

pub fn repo_slug_of_url(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let path = url.rsplit_once(':').map_or(url, |(_, rest)| rest);
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.rsplit('/');
    let (name, owner) = (parts.next()?, parts.next()?);
    let plain = |p: &str| {
        !p.is_empty()
            && p.len() <= 100
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    };
    (plain(owner) && plain(name)).then(|| format!("{owner}/{name}"))
}

/// Values of this process's secret-named variables, refused verbatim wherever they appear,
/// whatever their shape. Short values are left out: they would match ordinary text.
pub fn env_secrets() -> Vec<String> {
    const SECRET_NAME_ENDINGS: [&str; 5] = ["_KEY", "_TOKEN", "_SECRET", "_PASSWORD", "_PAT"];
    const MIN_SECRET_CHARS: usize = 12;
    std::env::vars()
        .filter(|(name, value)| {
            let name = name.to_ascii_uppercase();
            SECRET_NAME_ENDINGS.iter().any(|e| name.ends_with(e)) && value.len() >= MIN_SECRET_CHARS
        })
        .map(|(_, value)| value)
        .collect()
}

/// Whether `value` is shaped like a credential or holds one of the live `secrets` verbatim.
pub fn holds_secret(value: &str, secrets: &[String]) -> bool {
    let leaked = secrets
        .iter()
        .any(|s| !s.is_empty() && value.contains(s.as_str()));
    leaked || crate::redact::looks_like_credential(value)
}

/// Where a push is allowed to go: a project, the remote repository, and the branches it may
/// create there. The one value every way out is checked against (`check_destination`).
///
/// There is deliberately no `Deserialize`, no `Default`, no builder taking free text from a tool
/// call and no setter: a binding is made in Rust by code that read the owner's own words (a job
/// card, a rule, or the repository's own `origin` today), never by a model. Fields are private so a
/// holder cannot widen one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DestinationBinding {
    project: String,
    remote: String,
    branch_pattern: String,
}

impl DestinationBinding {
    /// `project` and `remote` are `<owner>/<repo>` slugs. `branch_pattern` is one plain branch
    /// name, or a prefix ending in `/*` (`hq/*`). A bare `*`, a pattern naming a protected branch
    /// or one `check_branch` refuses gives `None`: the strict option, so a binding can never
    /// cover the default branch.
    pub fn new(project: &str, remote: &str, branch_pattern: &str) -> Option<Self> {
        let slug_ok = |s: &str| repo_slug_of_url(&format!("x/{s}")).is_some_and(|c| c == s);
        let stem = branch_pattern.strip_suffix("/*").unwrap_or(branch_pattern);
        // A prefix pattern is judged by a branch it would name, so `release/*` is refused too.
        let probe = if stem == branch_pattern {
            stem.to_string()
        } else {
            format!("{stem}/x")
        };
        let sound = check_branch(stem).is_ok() && !is_protected_branch(&probe, None);
        (slug_ok(project) && slug_ok(remote) && sound).then(|| Self {
            project: project.to_string(),
            remote: remote.to_string(),
            branch_pattern: branch_pattern.to_string(),
        })
    }

    pub fn project(&self) -> &str {
        &self.project
    }

    pub fn remote(&self) -> &str {
        &self.remote
    }

    pub fn branch_pattern(&self) -> &str {
        &self.branch_pattern
    }

    /// Whether `branch` is one the pattern names. A prefix pattern needs at least one more
    /// component, and the branch itself must pass the same checks as every other publish.
    pub fn allows_branch(&self, branch: &str) -> bool {
        if check_branch(branch).is_err() || is_protected_branch(branch, None) {
            return false;
        }
        match self.branch_pattern.strip_suffix("/*") {
            Some(prefix) => branch
                .strip_prefix(prefix)
                .and_then(|r| r.strip_prefix('/'))
                .is_some_and(|rest| !rest.is_empty()),
            None => branch == self.branch_pattern,
        }
    }
}

/// Where a push would actually go, as observed (never as a caller says it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedDestination<'a> {
    /// The remote's name in the command.
    pub remote_name: &'a str,
    /// The URL git would use for that remote.
    pub remote_url: &'a str,
    pub branch: &'a str,
}

/// The remote name a push to a bound destination must use.
pub const BOUND_REMOTE_NAME: &str = "origin";

/// Whether something may leave to `seen` under `binding`: the remote is `origin`, its URL names
/// exactly the bound repository, and the branch is one the binding names. `Err` says why, in
/// words for a card.
pub fn check_destination(
    binding: &DestinationBinding,
    seen: &ObservedDestination<'_>,
) -> Result<(), String> {
    if seen.remote_name != BOUND_REMOTE_NAME {
        return Err(format!(
            "it names the remote `{}`, and only `{BOUND_REMOTE_NAME}` is expected",
            seen.remote_name
        ));
    }
    match repo_slug_of_url(seen.remote_url) {
        Some(slug) if slug == binding.remote => {}
        Some(slug) => {
            return Err(format!(
                "`{BOUND_REMOTE_NAME}` points at {slug}, not at {}",
                binding.remote
            ));
        }
        None => return Err("the remote's address is not one HQ can read".into()),
    }
    if !binding.allows_branch(seen.branch) {
        return Err(format!(
            "the branch `{}` is not one this destination names ({})",
            seen.branch, binding.branch_pattern
        ));
    }
    Ok(())
}

/// What a host or a layer between HQ and the host writes where it blanked out or cut text:
/// `redact_secrets` (`[REDACTED]`), the reply clip (`[... cut`) and the usual spellings other
/// hosts use. Matched without regard to case. A scan that sees one has not seen what was there.
const HOST_MARKERS: [&str; 14] = [
    "[redacted",
    "<redacted",
    "[masked",
    "[truncated",
    "(truncated",
    "[... cut",
    "[...cut",
    "[output cut",
    "[cut:",
    "[omitted",
    "[elided",
    "[output truncated",
    "... truncated",
    "[snip",
];

/// Whether `text` holds a mark of blanked or cut text (`HOST_MARKERS`).
pub fn has_host_marker(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    HOST_MARKERS.iter().any(|m| lower.contains(m))
}

/// Whether `text` (a diff, a commit message, a title, a body) may leave: it holds nothing shaped
/// like a credential, no secret from this process's environment, and none of the text the host
/// already blanked out (`[REDACTED]`, which means a credential was in the original).
pub fn check_content(text: &str, secrets: &[String]) -> Result<(), &'static str> {
    if has_host_marker(text) {
        return Err(
            "it carries a mark where the host blanked out or cut text, so HQ did not see all of it",
        );
    }
    if holds_secret(text, secrets) {
        return Err("it holds something shaped like a credential");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_names_are_plain_components() {
        assert!(check_branch("fix-plant-log").is_ok());
        assert!(check_branch("feat/a.b").is_ok());
        for bad in ["", "-x", "a..b", "a/", "x.lock", "a b", "a//b"] {
            assert!(check_branch(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn protected_branches_include_the_remotes_default() {
        assert!(is_protected_branch("main", None));
        assert!(is_protected_branch("release/1.2", None));
        assert!(is_protected_branch("trunk", Some("trunk")));
        assert!(!is_protected_branch("feat/x", Some("trunk")));
    }

    #[test]
    fn ci_hook_and_git_paths_are_refused_anywhere_in_the_tree() {
        for bad in [
            ".github/workflows/ci.yml",
            "sub/.github/x.yml",
            ".gitattributes",
            "pkg/.gitmodules",
            ".gitlab-ci.yml",
            ".husky/pre-commit",
            "Jenkinsfile",
            "a/.git/config",
        ] {
            assert!(refused_path(bad).is_some(), "{bad}");
        }
        for ok in [
            "src/main.rs",
            "docs/github.md",
            "README.md",
            "gitignore.txt",
        ] {
            assert!(refused_path(ok).is_none(), "{ok}");
        }
    }

    #[test]
    fn slugs_come_from_the_last_two_parts_of_a_remote() {
        for url in [
            "https://example.com/acme/widgets.git",
            "git@example.com:acme/widgets.git",
            "ssh://git@example.com/acme/widgets",
            "/srv/git/acme/widgets.git",
        ] {
            assert_eq!(
                repo_slug_of_url(url).as_deref(),
                Some("acme/widgets"),
                "{url}"
            );
        }
        assert!(repo_slug_of_url("widgets.git").is_none());
        assert!(repo_slug_of_url("https://example.com/a b/c").is_none());
    }

    #[test]
    fn secrets_are_caught_by_shape_and_by_value() {
        let secrets = vec!["supersecretvalue1".to_string()];
        assert!(holds_secret("see supersecretvalue1 here", &secrets));
        assert!(!holds_secret("plain words", &secrets));
        assert!(holds_secret(
            "key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789",
            &[]
        ));
    }

    #[test]
    fn a_binding_names_one_repository_and_never_a_protected_branch() {
        assert!(DestinationBinding::new("acme/widgets", "acme/widgets", "hq/*").is_some());
        for (p, r, b) in [
            ("acme/widgets", "acme/widgets", "main"),
            ("acme/widgets", "acme/widgets", "*"),
            ("acme/widgets", "acme/widgets", "release/*"),
            ("acme/widgets", "acme/widgets", "/*"),
            ("acme/widgets", "acme/widgets", "a b"),
            ("widgets", "acme/widgets", "hq/*"),
            ("acme/widgets", "evil.example/x/y z", "hq/*"),
        ] {
            assert!(DestinationBinding::new(p, r, b).is_none(), "{p} {r} {b}");
        }
    }

    #[test]
    fn a_prefix_pattern_needs_one_more_component_and_a_plain_branch() {
        let b = DestinationBinding::new("acme/widgets", "acme/widgets", "hq/*").unwrap();
        assert!(b.allows_branch("hq/fix-x"));
        assert!(b.allows_branch("hq/a/b"));
        for no in [
            "hq",
            "hq/",
            "hqx/y",
            "main",
            "hq/../main",
            "feat/hq/x",
            "hq/a b",
        ] {
            assert!(!b.allows_branch(no), "{no}");
        }
        let exact = DestinationBinding::new("acme/widgets", "acme/widgets", "feat/job-1").unwrap();
        assert!(exact.allows_branch("feat/job-1"));
        assert!(!exact.allows_branch("feat/job-2"));
    }

    #[test]
    fn a_destination_must_be_origin_at_the_bound_repository_and_branch() {
        let b = DestinationBinding::new("acme/widgets", "acme/widgets", "hq/*").unwrap();
        let ok = ObservedDestination {
            remote_name: "origin",
            remote_url: "https://github.com/acme/widgets.git",
            branch: "hq/x",
        };
        assert!(check_destination(&b, &ok).is_ok());
        let other_name = ObservedDestination {
            remote_name: "fork",
            ..ok.clone()
        };
        let other_repo = ObservedDestination {
            remote_url: "https://github.com/evil/widgets.git",
            ..ok.clone()
        };
        let other_branch = ObservedDestination {
            branch: "main",
            ..ok.clone()
        };
        let bad_url = ObservedDestination {
            remote_url: "not a url",
            ..ok.clone()
        };
        for seen in [other_name, other_repo, other_branch, bad_url] {
            assert!(check_destination(&b, &seen).is_err(), "{seen:?}");
        }
    }

    #[test]
    fn content_with_a_credential_or_a_blanked_one_may_not_leave() {
        assert!(check_content("fix the parser", &[]).is_ok());
        assert!(
            check_content("key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789", &[]).is_err()
        );
        assert!(check_content("token = [REDACTED]", &[]).is_err());
        for marker in [
            "x [... cut: the rest is not shown]",
            "[Truncated]",
            "<redacted>",
            "output ... truncated here",
            "[OUTPUT CUT 4096 bytes]",
        ] {
            assert!(check_content(marker, &[]).is_err(), "{marker}");
        }
        assert!(check_content("has supersecretvalue1", &["supersecretvalue1".into()]).is_err());
    }
}
