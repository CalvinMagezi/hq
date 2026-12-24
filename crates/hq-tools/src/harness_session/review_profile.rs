//! What a review is about, in a few counts, so routing can look at the code under review (F8).
//!
//! The profile comes from `git diff --numstat <start>..<head>` of the builder's own checkout, read
//! on the computer that holds it: the stack tags of the files that changed most, how big the diff
//! is, and whether it touches a path where a miss costs more (governance, auth, publishing, the
//! sandbox). Paths and line counts only; no file content leaves the computer or reaches a model.
//! A read that fails gives no profile, and routing falls back to allowance alone.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::agent_host::{ExecAsk, ExecOutcome, ExecWall, HostBackend};

/// Most stack tags a profile keeps (the ones with the most changed lines).
const MAX_TAGS: usize = 3;
/// A tag that carries less than this share of the changed lines is left out.
const MIN_SHARE_PCT: usize = 10;
/// Added plus removed lines under which a diff is small, and from which it is large.
const SMALL_LINES: usize = 100;
const LARGE_LINES: usize = 500;
/// The runtime's own spawn argument naming the builder session a review is for. A model cannot set
/// it: the native session strips every `_hq_*` key it sends.
pub const REVIEW_OF_ARG: &str = "_hq_review_of";
/// The tag a diff gets when it touches a security-relevant path.
pub const SECURITY_TAG: &str = "security";
const GIT_TIMEOUT_SECS: u64 = 15;

/// How big a diff is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Small,
    Medium,
    Large,
}

impl Size {
    pub fn as_str(self) -> &'static str {
        match self {
            Size::Small => "small",
            Size::Medium => "medium",
            Size::Large => "large",
        }
    }
}

/// The code under review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewProfile {
    /// Stack tags, the most changed first (`rust`, `ts`, `kotlin`, `python`, `sql`, `docs`).
    pub languages: Vec<String>,
    /// Lines added plus removed.
    pub diff_lines: usize,
    pub size: Size,
    /// A path under governance, auth, publish or sandbox code changed.
    pub touches_security: bool,
}

impl ReviewProfile {
    /// The tags routing and the record are keyed by: the stacks, then `security` when it applies.
    pub fn tags(&self) -> Vec<String> {
        let mut tags = self.languages.clone();
        if self.touches_security {
            tags.push(SECURITY_TAG.to_string());
        }
        tags
    }

    pub fn to_json(&self) -> Value {
        json!({
            "stacks": self.languages,
            "diff_lines": self.diff_lines,
            "size": self.size.as_str(),
            "touches_security": self.touches_security,
        })
    }
}

fn stack_of(path: &str) -> Option<&'static str> {
    let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "rs" => "rust",
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => "ts",
        "kt" | "kts" => "kotlin",
        "py" => "python",
        "sql" => "sql",
        "md" | "mdx" | "rst" | "txt" => "docs",
        _ => return None,
    })
}

/// Whether a path sits in code where a missed defect costs more: a folder, or a file whose name
/// starts with the word (`governance/`, `auth.rs`, `auth_token.rs`, `publish.rs`, `sandbox/`).
fn security_path(path: &str) -> bool {
    const WORDS: [&str; 4] = ["governance", "auth", "publish", "sandbox"];
    path.to_ascii_lowercase().split('/').any(|part| {
        let stem = part.split('.').next().unwrap_or(part);
        WORDS
            .iter()
            .any(|w| stem == *w || stem.starts_with(&format!("{w}_")))
    })
}

/// The profile of `git diff --numstat` output (`added<TAB>removed<TAB>path` per line, `-` for a
/// binary file). `None` when nothing changed.
pub fn from_numstat(numstat: &str) -> Option<ReviewProfile> {
    let mut by_stack: BTreeMap<&'static str, usize> = BTreeMap::new();
    let (mut total, mut files, mut security) = (0usize, 0usize, false);
    for line in numstat.lines() {
        let mut cells = line.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (cells.next(), cells.next(), cells.next())
        else {
            continue;
        };
        files += 1;
        let lines = added.parse::<usize>().unwrap_or(0) + removed.parse::<usize>().unwrap_or(0);
        total += lines;
        security |= security_path(path);
        if let Some(stack) = stack_of(path) {
            // A changed file counts at least one, so a rename or a binary still shows its stack.
            *by_stack.entry(stack).or_default() += lines.max(1);
        }
    }
    if files == 0 {
        return None;
    }
    let weight: usize = by_stack.values().sum();
    let mut ranked: Vec<(&str, usize)> = by_stack.into_iter().collect();
    // Most lines first, the name second, so the order never depends on the diff's file order.
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let languages = ranked
        .into_iter()
        .filter(|(_, n)| n * 100 >= weight * MIN_SHARE_PCT)
        .take(MAX_TAGS)
        .map(|(s, _)| s.to_string())
        .collect();
    Some(ReviewProfile {
        languages,
        diff_lines: total,
        size: match total {
            n if n < SMALL_LINES => Size::Small,
            n if n < LARGE_LINES => Size::Medium,
            _ => Size::Large,
        },
        touches_security: security,
    })
}

/// A commit id, and nothing a shell or git option could read as more.
fn is_rev(s: &str) -> bool {
    (7..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// The profile of the work between `base` and `head` in `cwd` on `host`. `None` when either is not
/// a plain commit id, git fails, or nothing changed.
pub fn gather(host: &dyn HostBackend, cwd: &str, base: &str, head: &str) -> Option<ReviewProfile> {
    gather_with(|ask| host.exec(ask).ok(), cwd, base, head)
}

fn gather_with(
    run: impl Fn(&ExecAsk) -> Option<ExecOutcome>,
    cwd: &str,
    base: &str,
    head: &str,
) -> Option<ReviewProfile> {
    if !is_rev(base) || !is_rev(head) {
        return None;
    }
    let done = run(&ExecAsk {
        argv: ["git", "diff", "--numstat", "--no-renames", "--no-ext-diff"]
            .into_iter()
            .map(String::from)
            .chain([format!("{base}..{head}"), "--".to_string()])
            .collect(),
        cwd: cwd.to_string(),
        timeout_secs: Some(GIT_TIMEOUT_SECS),
        wall: Some(ExecWall::Closed),
    })?;
    if done.timed_out || done.exit_code != Some(0) {
        return None;
    }
    from_numstat(&done.stdout)
}

/// How well `strengths` (stack tags the owner named for a lane) fit `profile`: 3 for each of the
/// profile's stacks listed, the first one counting double. 0 when the owner named none.
pub fn affinity(profile: &ReviewProfile, strengths: &[String]) -> i32 {
    profile
        .languages
        .iter()
        .enumerate()
        .filter(|(_, tag)| strengths.iter().any(|s| s.eq_ignore_ascii_case(tag)))
        .map(|(i, _)| if i == 0 { 6 } else { 3 })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacks_are_ranked_by_changed_lines_and_a_thin_one_is_left_out() {
        let diff = "120\t30\tcrates/a/src/lib.rs\n15\t5\tapps/web/App.tsx\n1\t0\tdocs/x.md\n";
        let p = from_numstat(diff).unwrap();
        assert_eq!(p.languages, vec!["rust", "ts"]);
        assert_eq!(p.diff_lines, 171);
        assert_eq!(p.size, Size::Medium);
        assert!(!p.touches_security);
    }

    #[test]
    fn size_buckets_and_binary_files() {
        assert_eq!(from_numstat("3\t1\ta.py\n").unwrap().size, Size::Small);
        assert_eq!(from_numstat("400\t150\ta.py\n").unwrap().size, Size::Large);
        // A binary file has `-` counts: it counts as a file, with no lines.
        let p = from_numstat("-\t-\tlogo.png\n1\t0\tnote.md\n").unwrap();
        assert_eq!(p.diff_lines, 1);
        assert_eq!(p.languages, vec!["docs"]);
        assert_eq!(from_numstat(""), None);
        assert_eq!(from_numstat("garbage"), None);
    }

    #[test]
    fn a_security_path_adds_the_security_tag() {
        for path in [
            "crates/hq-agent/src/governance/owner_approval.rs",
            "crates/hq-web/src/auth.rs",
            "crates/hq-tools/src/harness_session/publish.rs",
            "crates/hq-host/src/sandbox/mod.rs",
            "crates/x/src/auth_token.rs",
        ] {
            let p = from_numstat(&format!("2\t1\t{path}\n")).unwrap();
            assert!(p.touches_security, "{path}");
            assert_eq!(p.tags().last().map(String::as_str), Some("security"));
        }
        // A name that only contains the word is not a security path.
        for path in [
            "crates/x/src/author.rs",
            "docs/authoring.md",
            "src/publisher.ts",
        ] {
            assert!(
                !from_numstat(&format!("2\t1\t{path}\n"))
                    .unwrap()
                    .touches_security,
                "{path}"
            );
        }
    }

    #[test]
    fn affinity_counts_the_first_stack_double_and_asks_nothing_of_a_lane_with_no_opinion() {
        let p = from_numstat("50\t0\ta.rs\n30\t0\tb.ts\n").unwrap();
        assert_eq!(affinity(&p, &[]), 0);
        assert_eq!(affinity(&p, &["rust".into()]), 6);
        assert_eq!(affinity(&p, &["TS".into()]), 3);
        assert_eq!(affinity(&p, &["rust".into(), "ts".into(), "sql".into()]), 9);
    }

    fn outcome(exit: Option<i32>, timed_out: bool, stdout: &str) -> ExecOutcome {
        serde_json::from_value(json!({
            "program": "git", "exit_code": exit, "timed_out": timed_out, "stdout": stdout,
        }))
        .unwrap()
    }

    #[test]
    fn the_diff_is_read_with_a_fixed_git_command_in_the_checkout() {
        let seen = std::cell::RefCell::new(None);
        let p = gather_with(
            |ask| {
                *seen.borrow_mut() = Some(ask.clone());
                Some(outcome(Some(0), false, "10\t2\tsrc/lib.rs\n"))
            },
            "/work/tree",
            "8b836d23d",
            "ca8d151f0",
        )
        .unwrap();
        assert_eq!(p.languages, vec!["rust"]);
        let ask = seen.into_inner().unwrap();
        assert_eq!(ask.cwd, "/work/tree");
        assert_eq!(
            ask.argv,
            [
                "git",
                "diff",
                "--numstat",
                "--no-renames",
                "--no-ext-diff",
                "8b836d23d..ca8d151f0",
                "--"
            ]
        );
        // A failed, timed-out or unreadable run is no profile, and a bad revision never runs.
        let run =
            |o: Option<ExecOutcome>| gather_with(|_| o.clone(), "/w", "8b836d23d", "ca8d151f0");
        assert_eq!(run(Some(outcome(Some(1), false, "1\t1\ta.rs\n"))), None);
        assert_eq!(run(Some(outcome(Some(0), true, "1\t1\ta.rs\n"))), None);
        assert_eq!(run(None), None);
        let ran = std::cell::Cell::new(false);
        assert_eq!(
            gather_with(
                |_| {
                    ran.set(true);
                    None
                },
                "/w",
                "--exec=x",
                "ca8d151f0"
            ),
            None
        );
        assert!(!ran.get());
    }

    #[test]
    fn only_a_plain_commit_id_reaches_git() {
        assert!(is_rev("8b836d23d"));
        assert!(!is_rev("--output=/tmp/x"));
        assert!(!is_rev("main"));
        assert!(!is_rev("abc"));
    }
}
