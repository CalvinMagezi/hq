//! Merge on green: the one case where HQ merges a pull request without the owner's card.
//!
//! Off unless the owner listed the repository (`agent_host.publish.merge.on_green`). Even then it
//! applies only to a pull request HQ's own pipeline made: the `hq/*` branch HQ recorded when it
//! published and started watching, whose latest independent review approved, with every check
//! green and nothing touched that the owner keeps for themselves ([`protected`]). A fixed number
//! of merges per 24 hours stops a runaway night. Everything else keeps the merge card.
//!
//! This module is the rule and its words, with no I/O, so the rule is the same in the daemon and
//! in tests. What it decides is a yes, or the plain reason the card is used instead. The facts it
//! reads come from HQ's own records and from the host's read of the pull request, never from a
//! model's words and never from pull request text.

/// A change to any of these stays the owner's to merge, whatever else is true. A path matches when
/// it starts with a prefix, or has a component named like a CI folder.
const PROTECTED_PREFIXES: &[&str] = &[
    "docs/security/",
    "crates/hq-db/sql/",
    "apps/android/",
    "apps/desktop/",
    "deploy/",
    "scripts/ci/",
    "security.md",
    "deny.toml",
    "rust-toolchain.toml",
];

/// Folder names a CI system reads, at any depth.
const CI_DIRS: &[&str] = &[".github", ".circleci", ".buildkite", ".gitlab"];

/// Most changed files a read may list. A longer list is treated as unknown: a change that wide is
/// not one HQ merges alone.
pub const MAX_FILES: usize = 200;

/// The first protected path in `files`, if there is one.
pub fn protected(files: &[String]) -> Option<&str> {
    files.iter().map(String::as_str).find(|f| {
        let lower = f.trim_start_matches("./").to_ascii_lowercase();
        PROTECTED_PREFIXES.iter().any(|p| lower.starts_with(p))
            || lower.split('/').any(|part| CI_DIRS.contains(&part))
    })
}

/// What is true of one green pull request when the question is asked.
#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    /// The owner listed this repository, and `never_merge` does not.
    pub listed: bool,
    /// The `hq/*` branch HQ recorded for the pull request when it published it.
    pub recorded_branch: Option<&'a str>,
    /// The branch the host read on the pull request now.
    pub read_branch: &'a str,
    /// The commit CI settled green on, and the commit the pull request is at now.
    pub settled_sha: &'a str,
    pub read_sha: &'a str,
    /// The latest independent review of this pull request approved it.
    pub review_approved: bool,
    /// Changed file names as the host read them; `None` when it did not say (an older host).
    pub files: Option<&'a [String]>,
    /// Merges on green in the last 24 hours, and the most allowed.
    pub merged_today: u32,
    pub per_day: u32,
}

/// Why a green pull request still gets the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// Not turned on here: say nothing.
    Off,
    /// Not a pull request HQ's pipeline made, or the branch on GitHub is not the recorded one.
    NotOurs,
    /// A commit landed after CI went green: the next green decides.
    Moved,
    /// The latest review did not approve it, or there is none on record.
    NoReview,
    /// The host did not list the changed files.
    FilesUnknown,
    /// A protected path changed.
    Protected(String),
    /// The 24 hour limit is used.
    Cap(u32),
    /// The computer refused the merge when asked (the pull request moved, a rule failed).
    Refused,
}

impl Why {
    /// A sentence for the chat line, or `None` when the rule is simply off. Names a path only from
    /// the fixed list's own prefixes, never the file name itself, so no repository text is quoted.
    pub fn words(&self) -> Option<String> {
        Some(match self {
            Self::Off => return None,
            Self::NotOurs => "it is not a pull request HQ's pipeline made".to_string(),
            Self::Moved => "a commit landed after CI went green".to_string(),
            Self::NoReview => "no independent review approved it".to_string(),
            Self::FilesUnknown => {
                "the computer could not list its changed files (it may need an update)".to_string()
            }
            Self::Protected(_) => {
                "it touches a path you keep for yourself (CI, security docs, migrations, the apps' release files)".to_string()
            }
            Self::Refused => "the computer refused the merge when asked".to_string(),
            Self::Cap(n) => format!("{n} merges on green were already made in the last 24 hours"),
        })
    }
}

/// `Ok` when HQ may merge this pull request without a card.
pub fn judge(f: &Facts<'_>) -> Result<(), Why> {
    if !f.listed {
        return Err(Why::Off);
    }
    let ours = f
        .recorded_branch
        .is_some_and(|b| is_hq_branch(b) && b == f.read_branch);
    if !ours {
        return Err(Why::NotOurs);
    }
    if !f.settled_sha.eq_ignore_ascii_case(f.read_sha) {
        return Err(Why::Moved);
    }
    if !f.review_approved {
        return Err(Why::NoReview);
    }
    let Some(files) = f.files.filter(|l| !l.is_empty() && l.len() <= MAX_FILES) else {
        return Err(Why::FilesUnknown);
    };
    if let Some(path) = protected(files) {
        return Err(Why::Protected(path.to_string()));
    }
    if f.merged_today >= f.per_day {
        return Err(Why::Cap(f.per_day));
    }
    Ok(())
}

/// An `hq/` branch, the namespace HQ's own helpers publish under.
fn is_hq_branch(branch: &str) -> bool {
    branch.starts_with("hq/") && branch.len() > 3
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    fn good<'a>(list: &'a [String]) -> Facts<'a> {
        Facts {
            listed: true,
            recorded_branch: Some("hq/slice-1"),
            read_branch: "hq/slice-1",
            settled_sha: "abc",
            read_sha: "ABC",
            review_approved: true,
            files: Some(list),
            merged_today: 0,
            per_day: 5,
        }
    }

    #[test]
    fn a_reviewed_green_pipeline_pull_request_in_a_listed_repo_merges() {
        let l = files(&["crates/hq-tools/src/lib.rs", "docs/WATCH_CI.md"]);
        assert_eq!(judge(&good(&l)), Ok(()));
    }

    #[test]
    fn nothing_changes_unless_the_owner_listed_the_repository() {
        let l = files(&["a.rs"]);
        let f = Facts {
            listed: false,
            ..good(&l)
        };
        assert_eq!(judge(&f), Err(Why::Off));
        assert_eq!(Why::Off.words(), None);
    }

    #[test]
    fn the_branch_must_be_the_one_hq_recorded_and_an_hq_branch() {
        let l = files(&["a.rs"]);
        let moved = Facts {
            read_branch: "hq/other",
            ..good(&l)
        };
        assert_eq!(judge(&moved), Err(Why::NotOurs));
        let unrecorded = Facts {
            recorded_branch: None,
            ..good(&l)
        };
        assert_eq!(judge(&unrecorded), Err(Why::NotOurs));
        let foreign = Facts {
            recorded_branch: Some("feature/x"),
            read_branch: "feature/x",
            ..good(&l)
        };
        assert_eq!(judge(&foreign), Err(Why::NotOurs));
        let bare = Facts {
            recorded_branch: Some("hq/"),
            read_branch: "hq/",
            ..good(&l)
        };
        assert_eq!(judge(&bare), Err(Why::NotOurs));
    }

    #[test]
    fn a_commit_that_landed_after_green_waits_for_the_next_green() {
        let l = files(&["a.rs"]);
        let f = Facts {
            read_sha: "def",
            ..good(&l)
        };
        assert_eq!(judge(&f), Err(Why::Moved));
    }

    #[test]
    fn a_review_that_did_not_approve_keeps_the_card() {
        let l = files(&["a.rs"]);
        let f = Facts {
            review_approved: false,
            ..good(&l)
        };
        assert_eq!(judge(&f), Err(Why::NoReview));
    }

    #[test]
    fn an_unlisted_empty_or_huge_file_list_is_unknown() {
        let l = files(&["a.rs"]);
        let none = Facts {
            files: None,
            ..good(&l)
        };
        assert_eq!(judge(&none), Err(Why::FilesUnknown));
        let empty: Vec<String> = Vec::new();
        let f = Facts {
            files: Some(&empty),
            ..good(&l)
        };
        assert_eq!(judge(&f), Err(Why::FilesUnknown));
        let many: Vec<String> = (0..=MAX_FILES).map(|i| format!("f{i}.rs")).collect();
        let f = Facts {
            files: Some(&many),
            ..good(&l)
        };
        assert_eq!(judge(&f), Err(Why::FilesUnknown));
    }

    #[test]
    fn protected_paths_keep_the_card_at_any_depth_and_in_any_case() {
        for p in [
            ".github/workflows/ci.yml",
            "sub/.GitHub/x.yml",
            "docs/security/JOB_CARDS.md",
            "crates/hq-db/sql/236_team_settle.sql",
            "apps/android/app/build.gradle.kts",
            "./deploy/install.sh",
            "scripts/ci/file-size.py",
            "SECURITY.md",
        ] {
            let l = files(&["ok.rs", p]);
            assert_eq!(judge(&good(&l)), Err(Why::Protected(p.to_string())), "{p}");
        }
        for p in [
            "docs/WATCH_CI.md",
            "crates/hq-db/src/lib.rs",
            "apps/site/index.html",
            "my-github-notes.md",
        ] {
            let l = files(&[p]);
            assert_eq!(judge(&good(&l)), Ok(()), "{p}");
        }
    }

    #[test]
    fn the_daily_limit_holds() {
        let l = files(&["a.rs"]);
        let f = Facts {
            merged_today: 5,
            ..good(&l)
        };
        assert_eq!(judge(&f), Err(Why::Cap(5)));
        assert!(Why::Cap(5).words().unwrap().contains("5 merges"));
        let f = Facts {
            merged_today: 4,
            ..good(&l)
        };
        assert_eq!(judge(&f), Ok(()));
    }

    #[test]
    fn the_words_never_quote_a_file_name() {
        let w = Why::Protected("docs/security/SECRET_PLAN.md".into())
            .words()
            .unwrap();
        assert!(!w.contains("SECRET_PLAN"));
    }
}
