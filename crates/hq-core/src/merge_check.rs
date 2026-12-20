//! What must be true of a pull request before HQ asks the owner to merge it, and again right
//! before HQ merges it. Pure functions over what `gh` reported, so the rules live in one place
//! and run the same in the tool, the host and the tests.

use crate::publish_check::{is_protected_branch, repo_slug_of_url};
use serde::{Deserialize, Serialize};

/// Why a pull request is never merged, for the config's `never_merge` list.
pub const NEVER_MERGE_REASON: &str =
    "this repository's rule is to open pull requests and never merge them";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Passed,
    Pending,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
}

/// Check status of a pull request, read by the host with its own `gh` login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrChecks {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: String,
    pub is_draft: bool,
    pub base: String,
    pub head_ref: String,
    pub head_sha: String,
    pub mergeable: String,
    /// `"passed"`, `"pending"`, `"failed"`, or `"none"` when no checks have reported yet.
    pub overall: String,
    pub checks: Vec<Check>,
}

/// Everything the rules read, gathered by the host from `gh`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrFacts {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: String,
    pub is_draft: bool,
    pub cross_repository: bool,
    pub base: String,
    pub head_ref: String,
    pub head_sha: String,
    pub mergeable: String,
    pub default_branch: String,
    pub checks: Vec<Check>,
    pub merge_commits: usize,
}

impl PrFacts {
    /// Names of the checks that passed, for the owner's approval text.
    pub fn passing(&self) -> Vec<String> {
        self.checks
            .iter()
            .filter(|c| c.state == CheckState::Passed)
            .map(|c| c.name.clone())
            .collect()
    }
}

/// The first rule a pull request breaks, worded for the helper that asked. A pull request that
/// does not aim at the default branch is refused here: a helper's request is for the default
/// branch only. The owner's own chat uses [`judge_with`] with `any_branch`.
pub fn judge(f: &PrFacts) -> Result<(), String> {
    judge_with(f, false)
}

/// Branch names that stay for good in most repositories, on top of the protected ones: a merge
/// from one of them must never delete it (GitHub's `--delete-branch` would).
const LONG_LIVED: [&str; 10] = [
    "staging",
    "stage",
    "dev",
    "development",
    "production",
    "prod",
    "trunk",
    "next",
    "qa",
    "preview",
];

/// Whether `name` is a long-lived branch: protected (the default branch, `develop`, `release/...`)
/// or one of the usual promotion branches such as `staging`.
pub fn branch_is_long_lived(name: &str, default_branch: &str) -> bool {
    is_protected_branch(name, Some(default_branch))
        || LONG_LIVED.iter().any(|l| l.eq_ignore_ascii_case(name))
}

/// Whether the pull request comes from a long-lived branch, which a merge must never delete.
pub fn head_is_long_lived(f: &PrFacts) -> bool {
    branch_is_long_lived(&f.head_ref, &f.default_branch)
}

/// A rule the owner may set aside for one pull request, on a card that says so in plain words.
/// Everything else stays a hard stop: not open, a draft, a fork, a conflict, `never_merge`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Waiver {
    /// No check has reported (a repository with no CI).
    NoChecks,
    /// A check is still running.
    RunningChecks,
    /// A check failed.
    FailedChecks,
    /// The branch holds a merge commit.
    MergeCommit,
}

impl Waiver {
    pub const ALL: [Waiver; 4] = [
        Waiver::NoChecks,
        Waiver::RunningChecks,
        Waiver::FailedChecks,
        Waiver::MergeCommit,
    ];

    /// The word on the wire, in a call's `waive` list.
    pub fn key(self) -> &'static str {
        match self {
            Self::NoChecks => "no_checks",
            Self::RunningChecks => "running_checks",
            Self::FailedChecks => "failed_checks",
            Self::MergeCommit => "merge_commit",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|w| w.key() == key.trim())
    }

    /// What the owner is told they are accepting, in fixed words (never the pull request's own).
    pub fn words(self) -> &'static str {
        match self {
            Self::NoChecks => {
                "no check has reported on this pull request, so HQ cannot tell it is green"
            }
            Self::RunningChecks => "a check is still running and may fail after the merge",
            Self::FailedChecks => "a check has failed",
            Self::MergeCommit => "the branch holds a merge commit",
        }
    }
}

/// The wire words of a `waive` list as rules, sorted and without repeats. An unknown word is an
/// error, so a typo never reads as "nothing waived".
pub fn parse_waivers<S: AsRef<str>>(keys: &[S]) -> Result<Vec<Waiver>, String> {
    let mut out = Vec::new();
    for k in keys {
        let Some(w) = Waiver::parse(k.as_ref()) else {
            let known: Vec<&str> = Waiver::ALL.iter().map(|w| w.key()).collect();
            return Err(format!(
                "`{}` is not a rule the owner can set aside; the choices are {}",
                k.as_ref().chars().take(40).collect::<String>(),
                known.join(", ")
            ));
        };
        out.push(w);
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// A rule that was set aside: which one, and what the host saw (its wording, which may carry check
/// names from the pull request: show it only through a sanitising helper).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waived {
    pub rule: String,
    pub detail: String,
}

/// The rule that a refusal from [`judge`] names, when the owner may set it aside on a card.
pub fn waiver_for(reason: &str) -> Option<Waiver> {
    let r = reason.to_ascii_lowercase();
    if r.contains("no checks reported") {
        Some(Waiver::NoChecks)
    } else if r.contains("checks still running") {
        Some(Waiver::RunningChecks)
    } else if r.contains("checks failed") {
        Some(Waiver::FailedChecks)
    } else if r.contains("merge commit") {
        Some(Waiver::MergeCommit)
    } else {
        None
    }
}

/// [`judge`], with `any_branch` for a merge the owner approves on a card that names both
/// branches. Then the base may be any branch, and the head may be a long-lived one (a release
/// from `staging` into `main`), whose merge commits are the branch's own history. What is not
/// relaxed: open, not a draft, not from a fork, mergeable, every check passed.
pub fn judge_with(f: &PrFacts, any_branch: bool) -> Result<(), String> {
    judge_waiving(f, any_branch, &[]).map(|_| ())
}

/// [`judge_with`], setting aside the rules in `waive` that the owner accepted on the card. The
/// rules that were actually set aside come back, so the card and the host's report say what was
/// accepted. A rule in `waive` that was not broken is not reported.
pub fn judge_waiving(
    f: &PrFacts,
    any_branch: bool,
    waive: &[Waiver],
) -> Result<Vec<Waived>, String> {
    if f.state != "OPEN" {
        return Err(format!(
            "the pull request is {}, not open",
            f.state.to_lowercase()
        ));
    }
    if f.is_draft {
        return Err("the pull request is a draft; mark it ready for review first".into());
    }
    if f.cross_repository {
        return Err(
            "the pull request comes from a fork; HQ merges only branches of the repository itself"
                .into(),
        );
    }
    if !any_branch && f.base != f.default_branch {
        return Err(format!(
            "the pull request targets {}, not the default branch {}",
            f.base, f.default_branch
        ));
    }
    if !any_branch && head_is_long_lived(f) {
        return Err(format!(
            "{} is a protected branch and is never merged from; ask the owner to merge it by hand",
            f.head_ref
        ));
    }
    if f.mergeable != "MERGEABLE" {
        return Err(format!(
            "the pull request is not mergeable ({}); resolve conflicts first",
            f.mergeable.to_lowercase()
        ));
    }
    let mut set_aside = Vec::new();
    if f.merge_commits > 0 && !(any_branch && head_is_long_lived(f)) {
        let why = "the branch holds a merge commit; rebase it onto the base first";
        if !waive.contains(&Waiver::MergeCommit) {
            return Err(why.into());
        }
        set_aside.push(waived(Waiver::MergeCommit, why));
    }
    judge_checks(&f.checks, waive, &mut set_aside)?;
    Ok(set_aside)
}

fn waived(w: Waiver, detail: &str) -> Waived {
    Waived {
        rule: w.key().to_string(),
        detail: detail.to_string(),
    }
}

/// Which rule [`judge`] broke, for a caller that must act on the kind and not on the wording. It
/// reads the reason text back, so a test below pins every reason `judge` can give to a kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    /// Merged or closed already: nothing is left to ask the owner.
    NotOpen,
    Draft,
    Fork,
    WrongBase,
    Protected,
    /// A merge conflict: the branch has to change before anyone can merge it.
    Conflict,
    /// GitHub has not worked out mergeability yet; the read is worth repeating shortly.
    Computing,
    MergeCommit,
    /// A check failed, is still running, or none has reported: CI is not green (any more).
    NotGreen,
    /// A reason this list does not know (a host that words it differently).
    Other,
}

/// The kind of rule a refusal reason from [`judge`] (or a host wrapping it) names.
pub fn classify(reason: &str) -> Block {
    let r = reason.to_ascii_lowercase();
    if r.contains("not open") {
        Block::NotOpen
    } else if r.contains("is a draft") {
        Block::Draft
    } else if r.contains("comes from a fork") {
        Block::Fork
    } else if r.contains("not the default branch") {
        Block::WrongBase
    } else if r.contains("protected branch") {
        Block::Protected
    } else if r.contains("not mergeable (unknown)") {
        Block::Computing
    } else if r.contains("not mergeable") {
        Block::Conflict
    } else if r.contains("merge commit") {
        Block::MergeCommit
    } else if r.contains("checks failed")
        || r.contains("checks still running")
        || r.contains("no checks reported")
    {
        Block::NotGreen
    } else {
        Block::Other
    }
}

fn judge_checks(
    checks: &[Check],
    waive: &[Waiver],
    set_aside: &mut Vec<Waived>,
) -> Result<(), String> {
    let mut rule = |w: Waiver, why: String| -> Result<(), String> {
        if waive.contains(&w) {
            set_aside.push(waived(w, &why));
            Ok(())
        } else {
            Err(why)
        }
    };
    if checks.is_empty() {
        return rule(
            Waiver::NoChecks,
            "no checks reported, so HQ cannot tell the pull request is green".into(),
        );
    }
    let named = |state| {
        checks
            .iter()
            .filter(|c| c.state == state)
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let failed = named(CheckState::Failed);
    if !failed.is_empty() {
        rule(Waiver::FailedChecks, format!("checks failed: {failed}"))?;
    }
    let pending = named(CheckState::Pending);
    if !pending.is_empty() {
        rule(
            Waiver::RunningChecks,
            format!("checks still running: {pending}"),
        )?;
    }
    Ok(())
}

/// A pull request named as `<owner>/<repo>#<n>` or by its address
/// (`https://host/<owner>/<repo>/pull/<n>`): the repository and the number.
pub fn parse_pr_ref(text: &str) -> Option<(String, u64)> {
    let text = text.trim();
    if text.starts_with("https://") {
        return parse_pr_url(text);
    }
    if let Some((repo, n)) = text.rsplit_once('#') {
        let number = n.parse::<u64>().ok().filter(|n| *n > 0)?;
        let slug = repo_slug_of_url(repo).filter(|s| s.eq_ignore_ascii_case(repo))?;
        return Some((slug, number));
    }
    None
}

fn parse_pr_url(text: &str) -> Option<(String, u64)> {
    let url = text.split(['?', '#']).next()?.trim_end_matches('/');
    let rest = url.strip_prefix("https://")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let [_host, owner, name, "pull", n] = parts[..] else {
        return None;
    };
    let number = n.parse::<u64>().ok().filter(|n| *n > 0)?;
    let slug = repo_slug_of_url(&format!("{owner}/{name}"))?;
    Some((slug, number))
}

#[derive(Deserialize)]
struct RawView {
    number: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    state: String,
    #[serde(default, rename = "isDraft")]
    is_draft: bool,
    #[serde(default, rename = "isCrossRepository")]
    cross_repository: bool,
    #[serde(rename = "baseRefName")]
    base: String,
    #[serde(rename = "headRefName")]
    head_ref: String,
    #[serde(rename = "headRefOid")]
    head_sha: String,
    #[serde(default)]
    mergeable: String,
    #[serde(default, rename = "statusCheckRollup")]
    rollup: Vec<RawCheck>,
}

/// A check run (`status`, `conclusion`) or a commit status (`state`) in `statusCheckRollup`.
#[derive(Deserialize)]
struct RawCheck {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    context: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    state: Option<String>,
}

impl RawCheck {
    fn into_check(self) -> Check {
        let name = self
            .name
            .or(self.context)
            .unwrap_or_else(|| "unnamed check".into());
        let verdict = self
            .conclusion
            .or(self.state)
            .unwrap_or_default()
            .to_ascii_uppercase();
        let running = self
            .status
            .is_some_and(|s| !s.eq_ignore_ascii_case("COMPLETED"));
        let state = match verdict.as_str() {
            _ if running => CheckState::Pending,
            "SUCCESS" | "NEUTRAL" | "SKIPPED" => CheckState::Passed,
            "" | "PENDING" | "EXPECTED" | "QUEUED" | "IN_PROGRESS" => CheckState::Pending,
            _ => CheckState::Failed,
        };
        Check { name, state }
    }
}

/// `gh pr view --json ...` as structured check status for a helper's own pull request.
pub fn checks_from_view(repo: &str, view_json: &str) -> Result<PrChecks, String> {
    let raw: RawView = serde_json::from_str(view_json)
        .map_err(|e| format!("could not read the pull request from gh: {e}"))?;
    let checks: Vec<Check> = raw.rollup.into_iter().map(RawCheck::into_check).collect();
    let overall = if checks.is_empty() {
        "none"
    } else if checks.iter().any(|c| c.state == CheckState::Failed) {
        "failed"
    } else if checks.iter().any(|c| c.state == CheckState::Pending) {
        "pending"
    } else {
        "passed"
    };
    Ok(PrChecks {
        repo: repo.to_string(),
        number: raw.number,
        title: raw.title,
        url: raw.url,
        state: raw.state.to_ascii_uppercase(),
        is_draft: raw.is_draft,
        base: raw.base,
        head_ref: raw.head_ref,
        head_sha: raw.head_sha,
        mergeable: raw.mergeable.to_ascii_uppercase(),
        overall: overall.to_string(),
        checks,
    })
}

/// `gh pr view --json ...` plus what the other two `gh` calls found, as facts for [`judge`].
pub fn facts_from_view(
    repo: &str,
    view_json: &str,
    default_branch: &str,
    merge_commits: usize,
) -> Result<PrFacts, String> {
    let raw: RawView = serde_json::from_str(view_json)
        .map_err(|e| format!("could not read the pull request from gh: {e}"))?;
    Ok(PrFacts {
        repo: repo.to_string(),
        number: raw.number,
        title: raw.title,
        url: raw.url,
        state: raw.state.to_ascii_uppercase(),
        is_draft: raw.is_draft,
        cross_repository: raw.cross_repository,
        base: raw.base,
        head_ref: raw.head_ref,
        head_sha: raw.head_sha,
        mergeable: raw.mergeable.to_ascii_uppercase(),
        default_branch: default_branch.to_string(),
        checks: raw.rollup.into_iter().map(RawCheck::into_check).collect(),
        merge_commits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn green() -> PrFacts {
        PrFacts {
            repo: "acme/widgets".into(),
            number: 7,
            title: "Add things".into(),
            url: "https://example.com/acme/widgets/pull/7".into(),
            state: "OPEN".into(),
            is_draft: false,
            cross_repository: false,
            base: "main".into(),
            head_ref: "feat/x".into(),
            head_sha: "abc123".into(),
            mergeable: "MERGEABLE".into(),
            default_branch: "main".into(),
            checks: vec![Check {
                name: "ci".into(),
                state: CheckState::Passed,
            }],
            merge_commits: 0,
        }
    }

    #[test]
    fn the_owner_can_set_aside_exactly_the_rules_a_card_names() {
        let mut f = green();
        f.checks.clear();
        assert!(judge_with(&f, true).unwrap_err().contains("no checks"));
        let done = judge_waiving(&f, true, &[Waiver::NoChecks]).unwrap();
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].rule, "no_checks");
        // A different waiver does not cover it.
        assert!(judge_waiving(&f, true, &[Waiver::FailedChecks]).is_err());

        f.checks = vec![
            Check {
                name: "lint".into(),
                state: CheckState::Failed,
            },
            Check {
                name: "test".into(),
                state: CheckState::Pending,
            },
            Check {
                name: "fmt".into(),
                state: CheckState::Passed,
            },
        ];
        assert!(judge_waiving(&f, true, &[Waiver::FailedChecks]).is_err());
        let done = judge_waiving(&f, true, &[Waiver::FailedChecks, Waiver::RunningChecks]).unwrap();
        assert_eq!(done.len(), 2);
        assert!(done[0].detail.contains("lint"));
        assert_eq!(f.passing(), vec!["fmt".to_string()]);

        let mut f = green();
        f.merge_commits = 2;
        assert!(judge_with(&f, true).is_err());
        assert_eq!(
            judge_waiving(&f, true, &[Waiver::MergeCommit]).unwrap()[0].rule,
            "merge_commit"
        );
    }

    #[test]
    fn a_waiver_never_sets_aside_a_draft_a_fork_a_conflict_or_a_closed_pull_request() {
        let all = Waiver::ALL;
        let mut f = green();
        f.is_draft = true;
        assert!(judge_waiving(&f, true, &all).is_err());
        let mut f = green();
        f.cross_repository = true;
        assert!(judge_waiving(&f, true, &all).is_err());
        let mut f = green();
        f.mergeable = "CONFLICTING".into();
        assert!(judge_waiving(&f, true, &all).is_err());
        let mut f = green();
        f.state = "MERGED".into();
        assert!(judge_waiving(&f, true, &all).is_err());
        // Nothing broken: nothing is reported as set aside.
        assert!(judge_waiving(&green(), true, &all).unwrap().is_empty());
    }

    #[test]
    fn waiver_words_round_trip_and_a_typo_is_an_error() {
        for w in Waiver::ALL {
            assert_eq!(Waiver::parse(w.key()), Some(w));
        }
        assert_eq!(
            parse_waivers(&["failed_checks", "no_checks", "failed_checks"]).unwrap(),
            vec![Waiver::NoChecks, Waiver::FailedChecks]
        );
        assert!(parse_waivers(&["failed_check"]).is_err());
        assert_eq!(
            waiver_for("checks failed: lint"),
            Some(Waiver::FailedChecks)
        );
        assert_eq!(
            waiver_for("no checks reported, so HQ cannot tell"),
            Some(Waiver::NoChecks)
        );
        assert_eq!(waiver_for("the pull request is a draft"), None);
    }

    #[test]
    fn a_green_pull_request_passes() {
        assert!(judge(&green()).is_ok());
    }

    #[test]
    fn each_broken_rule_is_named() {
        type Case = (Box<dyn Fn(&mut PrFacts)>, &'static str);
        let cases: Vec<Case> = vec![
            (Box::new(|f| f.state = "MERGED".into()), "not open"),
            (Box::new(|f| f.is_draft = true), "draft"),
            (Box::new(|f| f.cross_repository = true), "fork"),
            (Box::new(|f| f.base = "develop".into()), "default branch"),
            (Box::new(|f| f.head_ref = "main".into()), "protected"),
            (Box::new(|f| f.head_ref = "release/1".into()), "protected"),
            (Box::new(|f| f.head_ref = "staging".into()), "protected"),
            (
                Box::new(|f| f.mergeable = "CONFLICTING".into()),
                "not mergeable",
            ),
            (Box::new(|f| f.merge_commits = 1), "merge commit"),
            (Box::new(|f| f.checks.clear()), "no checks"),
            (
                Box::new(|f| {
                    f.checks.push(Check {
                        name: "lint".into(),
                        state: CheckState::Failed,
                    })
                }),
                "checks failed: lint",
            ),
            (
                Box::new(|f| {
                    f.checks.push(Check {
                        name: "e2e".into(),
                        state: CheckState::Pending,
                    })
                }),
                "still running: e2e",
            ),
        ];
        for (mutate, want) in cases {
            let mut f = green();
            mutate(&mut f);
            let why = judge(&f).unwrap_err();
            assert!(why.contains(want), "{want}: {why}");
        }
    }

    #[test]
    fn the_owners_card_lifts_the_branch_rules_and_nothing_else() {
        let on = |f: &PrFacts| judge_with(f, true);
        // Another base branch.
        let mut f = green();
        f.base = "staging".into();
        assert!(judge(&f).is_err());
        assert!(on(&f).is_ok());
        // A release: a long-lived head, whose history holds merge commits.
        let mut f = green();
        f.head_ref = "staging".into();
        f.merge_commits = 4;
        assert!(judge(&f).is_err());
        assert!(on(&f).is_ok());
        assert!(head_is_long_lived(&f));
        // An ordinary branch with a merge commit still needs a rebase.
        let mut f = green();
        f.merge_commits = 1;
        assert!(on(&f).unwrap_err().contains("merge commit"));
        // Everything else holds.
        type Case = (Box<dyn Fn(&mut PrFacts)>, &'static str);
        let cases: Vec<Case> = vec![
            (Box::new(|f| f.state = "MERGED".into()), "not open"),
            (Box::new(|f| f.is_draft = true), "draft"),
            (Box::new(|f| f.cross_repository = true), "fork"),
            (
                Box::new(|f| f.mergeable = "CONFLICTING".into()),
                "not mergeable",
            ),
            (Box::new(|f| f.checks.clear()), "no checks"),
            (
                Box::new(|f| {
                    f.checks.push(Check {
                        name: "lint".into(),
                        state: CheckState::Failed,
                    })
                }),
                "checks failed",
            ),
        ];
        for (mutate, want) in cases {
            let mut f = green();
            f.base = "staging".into();
            mutate(&mut f);
            let why = on(&f).unwrap_err();
            assert!(why.contains(want), "{want}: {why}");
        }
    }

    #[test]
    fn every_reason_judge_gives_has_its_kind() {
        type Case = (Box<dyn Fn(&mut PrFacts)>, Block);
        let cases: Vec<Case> = vec![
            (Box::new(|f| f.state = "MERGED".into()), Block::NotOpen),
            (Box::new(|f| f.state = "CLOSED".into()), Block::NotOpen),
            (Box::new(|f| f.is_draft = true), Block::Draft),
            (Box::new(|f| f.cross_repository = true), Block::Fork),
            (Box::new(|f| f.base = "develop".into()), Block::WrongBase),
            (Box::new(|f| f.head_ref = "main".into()), Block::Protected),
            (
                Box::new(|f| f.mergeable = "CONFLICTING".into()),
                Block::Conflict,
            ),
            (
                Box::new(|f| f.mergeable = "UNKNOWN".into()),
                Block::Computing,
            ),
            (Box::new(|f| f.merge_commits = 1), Block::MergeCommit),
            (Box::new(|f| f.checks.clear()), Block::NotGreen),
            (
                Box::new(|f| {
                    f.checks.push(Check {
                        name: "lint".into(),
                        state: CheckState::Failed,
                    })
                }),
                Block::NotGreen,
            ),
            (
                Box::new(|f| {
                    f.checks.push(Check {
                        name: "e2e".into(),
                        state: CheckState::Pending,
                    })
                }),
                Block::NotGreen,
            ),
        ];
        for (mutate, want) in cases {
            let mut f = green();
            mutate(&mut f);
            let why = judge(&f).unwrap_err();
            assert_eq!(classify(&why), want, "{why}");
            // A host wraps the reason in its own words; the kind survives.
            let wrapped = format!("merge refused (refused): {why}. Fix what it names.");
            assert_eq!(classify(&wrapped), want, "{wrapped}");
        }
        assert_eq!(classify("something new"), Block::Other);
    }

    #[test]
    fn pull_requests_are_named_by_slug_or_address() {
        let want = Some(("acme/widgets".to_string(), 7));
        assert_eq!(parse_pr_ref("acme/widgets#7"), want);
        assert_eq!(
            parse_pr_ref("https://example.com/acme/widgets/pull/7"),
            want
        );
        assert_eq!(
            parse_pr_ref("https://example.com/acme/widgets/pull/7/files?x=1"),
            None
        );
        assert_eq!(
            parse_pr_ref("https://example.com/acme/widgets/pull/7/"),
            want
        );
        for bad in [
            "",
            "acme/widgets",
            "acme/widgets#0",
            "acme#7",
            "x y/z#1",
            "http://example.com/a/b/pull/1",
            "https://example.com/a/b/issues/1",
        ] {
            assert_eq!(parse_pr_ref(bad), None, "{bad}");
        }
    }

    #[test]
    fn gh_json_becomes_facts() {
        let json = r#"{"number":7,"title":"T","url":"u","state":"OPEN","isDraft":false,
          "isCrossRepository":false,"baseRefName":"main","headRefName":"feat/x",
          "headRefOid":"abc","mergeable":"MERGEABLE","statusCheckRollup":[
          {"name":"ci","status":"COMPLETED","conclusion":"SUCCESS"},
          {"name":"slow","status":"IN_PROGRESS","conclusion":""},
          {"context":"legacy","state":"FAILURE"},
          {"name":"opt","status":"COMPLETED","conclusion":"SKIPPED"}]}"#;
        let f = facts_from_view("acme/widgets", json, "main", 0).unwrap();
        let states: Vec<_> = f.checks.iter().map(|c| c.state).collect();
        assert_eq!(
            states,
            [
                CheckState::Passed,
                CheckState::Pending,
                CheckState::Failed,
                CheckState::Passed
            ]
        );
        assert!(facts_from_view("a/b", "not json", "main", 0).is_err());
    }
}
