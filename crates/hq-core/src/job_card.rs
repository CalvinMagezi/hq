//! A job card: what the owner allowed for one long job, in their own words, before anything outside
//! was read (`docs/plans/unattended-work.md` W3, `docs/security/JOB_CARDS.md`).
//!
//! A card names a folder, the one repository and the one branch the job may publish to, a time
//! limit and a cap on helpers. It is the value later checks compare against: the destination goes
//! through [`DestinationBinding`] and [`check_destination`], the same check every other way out uses.
//!
//! There is deliberately no `Deserialize`, no `Default` and no setter. A card is built in Rust by
//! [`JobCard::from_fields`] from fields the owner approved on a card, and its fields are private, so
//! a holder cannot widen one.

use std::path::{Component, Path};

use crate::publish_check::{
    BOUND_REMOTE_NAME, DestinationBinding, ObservedDestination, check_destination,
};

/// The time a job may run when the owner's words name none.
pub const DEFAULT_TIME_SECS: i64 = 8 * 60 * 60;
/// The longest a card may last. A job that needs more is a second card the owner approves again.
pub const MAX_TIME_SECS: i64 = 72 * 60 * 60;
/// Helpers a card allows when it names no number.
pub const DEFAULT_HELPERS: i64 = 3;
/// The most helpers one card may start. A helper spends its lane's allowance, so this is the
/// spend limit HQ can enforce in code (`docs/techdebt/job-card-spend-is-helper-count.md`).
pub const MAX_HELPERS: i64 = 10;
/// The most a card may allow its helpers to spend, in US cents. A bigger number is a typo.
pub const MAX_SPEND_CAP_CENTS: i64 = 1_000 * 100;

/// Hosts a job's helper may reach besides the model and HQ: package registries only. Everything
/// else the strict sandbox denies, and a helper asks for it with `sandbox_request` as before.
pub const PACKAGE_REGISTRIES: &[(&str, u16)] = &[
    ("registry.npmjs.org", 443),
    ("registry.yarnpkg.com", 443),
    ("pypi.org", 443),
    ("files.pythonhosted.org", 443),
    ("crates.io", 443),
    ("index.crates.io", 443),
    ("static.crates.io", 443),
    ("proxy.golang.org", 443),
    ("sum.golang.org", 443),
];

/// What a chat is told when it asks for a card after it read outside text.
pub const NOT_TYPED_REFUSAL: &str = "Not made: a job card is made only from a turn the owner typed in their own chat. Nothing was asked. Say in your reply what job you would run, and the owner can ask for it from their chat.";

/// What the owner is told on the card about the package registries: the strict sandbox lets a job's
/// helper reach them, and the proxy cannot tell a download from an upload.
pub const REGISTRY_WARNING: &str = "The helper may reach package registries (npm, PyPI, crates.io and the like) to install what it needs. The sandbox cannot tell a download from an upload there, so a helper could also publish or send data to a registry.";

pub const TAINTED_REFUSAL: &str = "Not made: a job card is made only from the owner's own words, before this chat reads anything from outside (a web page, a file, an email or another agent), and this chat already has. Nothing was asked. Ordinary approvals still apply: the owner is asked for each step that needs a yes. To start a job card, the owner can begin a new chat.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobCard {
    folder: String,
    host: String,
    binding: DestinationBinding,
    repo: String,
    branch: String,
    time_limit_secs: i64,
    max_helpers: i64,
    spend_cap_cents: Option<i64>,
}

impl JobCard {
    /// A card from the fields on an approval card. `Err` says what to fix, in words for the model.
    /// `repo` is `<owner>/<repo>` and `branch` one plain branch name: a pattern, `*` and the default
    /// branch are refused, so a card can never name more than one non-default branch.
    pub fn from_fields(
        folder: &str,
        host: &str,
        repo: &str,
        branch: &str,
        time_limit_secs: Option<i64>,
        max_helpers: Option<i64>,
    ) -> Result<Self, String> {
        let folder = folder.trim();
        check_folder(folder)?;
        let host = host.trim();
        if host.is_empty()
            || host.len() > 80
            || !host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        {
            return Err("host is the computer's name, as host_overview shows it".into());
        }
        if branch.contains('*') {
            return Err("name one branch, not a pattern".into());
        }
        let binding = DestinationBinding::new(repo.trim(), repo.trim(), branch.trim()).ok_or(
            "repo is <owner>/<repo>, and branch one plain branch name that is not the default or a protected one (for example hq/my-job)",
        )?;
        let time = time_limit_secs.unwrap_or(DEFAULT_TIME_SECS);
        if !(60..=MAX_TIME_SECS).contains(&time) {
            return Err(format!(
                "time_limit_secs is between 60 and {MAX_TIME_SECS} (72 hours)"
            ));
        }
        let helpers = max_helpers.unwrap_or(DEFAULT_HELPERS);
        if !(1..=MAX_HELPERS).contains(&helpers) {
            return Err(format!("max_helpers is between 1 and {MAX_HELPERS}"));
        }
        Ok(Self {
            folder: folder.to_string(),
            host: host.to_string(),
            repo: binding.remote().to_string(),
            branch: binding.branch_pattern().to_string(),
            binding,
            time_limit_secs: time,
            max_helpers: helpers,
            spend_cap_cents: None,
        })
    }

    /// The card with a dollar cap, in US cents. Used while a card is being made from the owner's
    /// approved fields; a held card has no way to change it.
    pub fn with_spend_cap_cents(mut self, cents: Option<i64>) -> Result<Self, String> {
        if let Some(c) = cents
            && !(1..=MAX_SPEND_CAP_CENTS).contains(&c)
        {
            return Err(format!(
                "spend_cap_usd is between 0.01 and {}",
                MAX_SPEND_CAP_CENTS / 100
            ));
        }
        self.spend_cap_cents = cents;
        Ok(self)
    }

    pub fn folder(&self) -> &str {
        &self.folder
    }

    /// The one computer the job runs on.
    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn repo(&self) -> &str {
        &self.repo
    }

    pub fn branch(&self) -> &str {
        &self.branch
    }

    pub fn time_limit_secs(&self) -> i64 {
        self.time_limit_secs
    }

    pub fn max_helpers(&self) -> i64 {
        self.max_helpers
    }

    /// What the card's helpers may spend in all, in US cents, or `None` for no dollar cap.
    pub fn spend_cap_cents(&self) -> Option<i64> {
        self.spend_cap_cents
    }

    /// Whether `cwd` is the card's folder or inside it.
    pub fn covers_folder(&self, cwd: &str) -> bool {
        let (card, cwd) = (Path::new(&self.folder), Path::new(cwd.trim()));
        !has_dot_dot(cwd) && cwd.starts_with(card)
    }

    /// Whether a push of `branch` to the repository `origin_repo` (as the host observed it) is the
    /// one the card allows. `Err` says why not; the caller then asks the owner as it always did.
    pub fn allows_push(&self, origin_repo: &str, branch: &str) -> Result<(), String> {
        check_destination(
            &self.binding,
            &ObservedDestination {
                remote_name: BOUND_REMOTE_NAME,
                remote_url: &format!("https://github.com/{origin_repo}"),
                branch,
            },
        )
    }
}

fn has_dot_dot(p: &Path) -> bool {
    p.components().any(|c| matches!(c, Component::ParentDir))
}

fn check_folder(folder: &str) -> Result<(), String> {
    let path = Path::new(folder);
    let depth = path
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count();
    if !path.is_absolute() || has_dot_dot(path) || depth < 2 || folder.contains('\0') {
        return Err(
            "folder is the project's full path, at least two levels deep, with no `..`".into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> JobCard {
        JobCard::from_fields(
            "/work/app",
            "laptop",
            "acme/app",
            "hq/build-app",
            None,
            None,
        )
        .unwrap()
    }

    #[test]
    fn a_card_names_one_repository_and_one_branch() {
        let c = card();
        assert_eq!((c.repo(), c.branch()), ("acme/app", "hq/build-app"));
        assert!(c.allows_push("acme/app", "hq/build-app").is_ok());
        assert!(c.allows_push("acme/other", "hq/build-app").is_err());
        assert!(c.allows_push("acme/app", "hq/other").is_err());
        assert!(c.allows_push("acme/app", "main").is_err());
    }

    #[test]
    fn a_card_never_names_a_pattern_or_a_protected_branch() {
        for branch in ["*", "hq/*", "main", "master", "release/1", "", "a b"] {
            assert!(
                JobCard::from_fields("/work/app", "laptop", "acme/app", branch, None, None)
                    .is_err(),
                "{branch}"
            );
        }
    }

    #[test]
    fn a_card_names_one_computer() {
        for host in ["", " ", "a b", "x/y", "$(id)"] {
            assert!(
                JobCard::from_fields("/work/app", host, "acme/app", "hq/x", None, None).is_err(),
                "{host:?}"
            );
        }
        assert_eq!(card().host(), "laptop");
    }

    #[test]
    fn folders_and_limits_are_checked() {
        for folder in ["", "relative/app", "/", "/work", "/work/../etc/app"] {
            assert!(
                JobCard::from_fields(folder, "laptop", "acme/app", "hq/x", None, None).is_err(),
                "{folder}"
            );
        }
        let f = |t, h| JobCard::from_fields("/work/app", "laptop", "acme/app", "hq/x", t, h);
        assert!(f(Some(10), None).is_err());
        assert!(f(Some(MAX_TIME_SECS + 1), None).is_err());
        assert!(f(None, Some(0)).is_err());
        assert!(f(None, Some(MAX_HELPERS + 1)).is_err());
        assert!(f(Some(MAX_TIME_SECS), Some(MAX_HELPERS)).is_ok());
    }

    #[test]
    fn the_folder_covers_itself_and_below_but_not_a_sibling_or_a_dot_dot() {
        let c = card();
        assert!(c.covers_folder("/work/app"));
        assert!(c.covers_folder("/work/app/src"));
        assert!(!c.covers_folder("/work/app-two"));
        assert!(!c.covers_folder("/work/app/../other"));
    }
}
