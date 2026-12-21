//! Merging a helper's pull request, with the host's own `gh` login, only for the exact commit the
//! owner approved. The host re-reads the pull request every time, so a commit pushed or a check
//! turned red after the approval stops the merge. Squash only, never forced, never an admin
//! override, never a repository or branch the rules in `hq_core::merge_check` refuse.
//! `gh` runs from the HQ folder with `--repo`, so no repository configuration is read.

use crate::worktree::WorktreeError;
use hq_core::merge_check::{
    PrChecks, PrFacts, checks_from_view, facts_from_view, head_is_long_lived, judge_waiving,
};
use hq_core::publish_check::repo_slug_of_url;
use serde::Serialize;
use std::path::Path;
use std::process::{Command, Stdio};

const VIEW_FIELDS: &str = "number,title,url,state,isDraft,isCrossRepository,baseRefName,headRefName,headRefOid,mergeable,statusCheckRollup";
/// Git object names are 40 hex digits (SHA-1) or 64 (SHA-256).
const SHA_LENGTHS: [usize; 2] = [40, 64];

/// Which pull request, and the commit the owner approved. Without `approved_sha` nothing is
/// merged: the host only reports whether the pull request is ready.
pub struct Request<'a> {
    pub repo: &'a str,
    pub number: u64,
    pub approved_sha: Option<&'a str>,
    /// A `Co-authored-by` trailer the owner configured. With it the squash message is the pull
    /// request's title and description with the trailer last; without it GitHub's default stands.
    pub credit: Option<&'a str>,
    /// The owner is asked on a card that names both branches: the base may be any branch, and
    /// the head a long-lived one (see `hq_core::merge_check::judge_with`). A long-lived head is merged with a merge
    /// commit and kept; every other pull request is squashed and its branch deleted.
    pub any_branch: bool,
    /// The base branch the owner saw on the card. A pull request retargeted since is not merged:
    /// a retarget adds no commit, so the commit pin alone would not catch it.
    pub approved_base: Option<&'a str>,
    /// Rules the owner set aside on the card for this one pull request (`hq_core::merge_check::
    /// Waiver`): no checks, running or failed checks, a merge commit. Everything else still stops.
    pub waive: &'a [hq_core::merge_check::Waiver],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub head_sha: String,
    pub base: String,
    /// The repository's default branch, so the card can say plainly when the base is another.
    pub default_branch: String,
    pub head_ref: String,
    /// Names of the checks that passed.
    pub checks: Vec<String>,
    pub merged: bool,
    /// Names of the files the pull request changes, in a check-only read. `None` when they could
    /// not be listed or there are too many to be worth listing (`hq_core::merge_on_green`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    /// The rules the owner's waiver set aside, as the host saw them. Empty when nothing was
    /// broken, and left off the wire then, so an older HQ reads every other answer as before.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exceptions: Vec<hq_core::merge_check::Waived>,
}

fn refuse<T>(why: impl Into<String>) -> Result<T, WorktreeError> {
    Err(WorktreeError::Refused(why.into()))
}

/// [`checks_with`] with the host's own `gh`.
pub fn checks(root: &Path, repo: &str, number: u64) -> Result<PrChecks, WorktreeError> {
    checks_with(
        root,
        repo,
        number,
        hq_sandbox::trusted_program("gh").as_deref(),
    )
}

/// Reads the check status of `<repo>#<number>` using the host's own `gh` login.
pub fn checks_with(
    root: &Path,
    repo: &str,
    number: u64,
    gh: Option<&Path>,
) -> Result<PrChecks, WorktreeError> {
    check_repo_and_number(repo, number)?;
    let Some(gh) = gh else {
        return Err(WorktreeError::Step(
            "gh_missing",
            "the GitHub CLI (gh) is not installed on the host".into(),
        ));
    };
    let run = Gh { gh, root };
    run.require_login()?;
    let n = number.to_string();
    let view = run.output(&["pr", "view", &n, "--repo", repo, "--json", VIEW_FIELDS])?;
    checks_from_view(repo, &view).map_err(|e| WorktreeError::Step("gh_failed", e))
}

/// [`merge_with`] with the host's own `gh`.
pub fn merge(root: &Path, req: &Request) -> Result<Report, WorktreeError> {
    merge_with(root, req, hq_sandbox::trusted_program("gh").as_deref())
}

pub fn merge_with(root: &Path, req: &Request, gh: Option<&Path>) -> Result<Report, WorktreeError> {
    check_request(req)?;
    let Some(gh) = gh else {
        return Err(WorktreeError::Step(
            "gh_missing",
            "the GitHub CLI (gh) is not installed on the host".into(),
        ));
    };
    let run = Gh { gh, root };
    run.require_login()?;
    let facts = read_facts(&run, req)?;
    let exceptions =
        judge_waiving(&facts, req.any_branch, req.waive).map_err(WorktreeError::Refused)?;
    let mut report = report_of(&facts);
    report.exceptions = exceptions;
    let Some(approved) = req.approved_sha else {
        report.files = changed_files(&run, req);
        return Ok(report);
    };
    if !approved.eq_ignore_ascii_case(&facts.head_sha) {
        return refuse(format!(
            "the pull request moved to {} after the owner approved {}; the owner is asked again",
            short(&facts.head_sha),
            short(approved)
        ));
    }
    if req.approved_base.is_some_and(|b| b != facts.base) {
        return refuse(format!(
            "the pull request now targets {}, not {} as the owner approved; the owner is asked again",
            facts.base,
            req.approved_base.unwrap_or_default()
        ));
    }
    run.merge(
        req,
        &facts.head_sha,
        &report.title,
        req.any_branch && head_is_long_lived(&facts),
    )?;
    report.merged = true;
    Ok(report)
}

fn check_repo_and_number(repo: &str, number: u64) -> Result<(), WorktreeError> {
    let plain = repo_slug_of_url(repo).is_some_and(|s| s.eq_ignore_ascii_case(repo));
    if !plain || number == 0 {
        return refuse("the pull request must be named as <owner>/<repo> and a number");
    }
    Ok(())
}

fn check_request(req: &Request) -> Result<(), WorktreeError> {
    check_repo_and_number(req.repo, req.number)?;
    if req
        .credit
        .is_some_and(|c| !hq_core::contributor::is_credit_line(c))
    {
        return refuse(
            "the contributor line is not a Co-authored-by trailer with a GitHub noreply address",
        );
    }
    let bad_sha = req.approved_sha.is_some_and(|s| {
        !SHA_LENGTHS.contains(&s.len()) || !s.chars().all(|c| c.is_ascii_hexdigit())
    });
    if bad_sha {
        return refuse("the approved commit is not a full commit id");
    }
    Ok(())
}

fn short(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}

fn report_of(f: &PrFacts) -> Report {
    Report {
        repo: f.repo.clone(),
        number: f.number,
        title: f.title.clone(),
        url: f.url.clone(),
        head_sha: f.head_sha.clone(),
        base: f.base.clone(),
        default_branch: f.default_branch.clone(),
        head_ref: f.head_ref.clone(),
        checks: f.passing(),
        merged: false,
        files: None,
        exceptions: Vec::new(),
    }
}

/// The names of the files the pull request changes, for the rule that keeps some paths with the
/// owner. `None` when GitHub would not say or there are more than the rule reads: the caller then
/// treats the change as unknown, never as empty.
fn changed_files(run: &Gh, req: &Request) -> Option<Vec<String>> {
    let listed = run
        .output(&[
            "api",
            &format!("repos/{}/pulls/{}/files", req.repo, req.number),
            "--paginate",
            "--jq",
            ".[].filename",
        ])
        .ok()?;
    let names: Vec<String> = listed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    (names.len() <= hq_core::merge_on_green::MAX_FILES).then_some(names)
}

fn read_facts(run: &Gh, req: &Request) -> Result<PrFacts, WorktreeError> {
    let number = req.number.to_string();
    let default = run.output(&[
        "repo",
        "view",
        req.repo,
        "--json",
        "defaultBranchRef",
        "--jq",
        ".defaultBranchRef.name",
    ])?;
    let view = run.output(&[
        "pr",
        "view",
        &number,
        "--repo",
        req.repo,
        "--json",
        VIEW_FIELDS,
    ])?;
    let parents = run.output(&[
        "api",
        &format!("repos/{}/pulls/{number}/commits", req.repo),
        "--paginate",
        "--jq",
        ".[].parents | length",
    ])?;
    let merge_commits = parents
        .lines()
        .filter(|l| l.trim().parse::<usize>().is_ok_and(|n| n > 1))
        .count();
    facts_from_view(req.repo, &view, default.trim(), merge_commits)
        .map_err(|e| WorktreeError::Step("gh_failed", e))
}

struct Gh<'a> {
    gh: &'a Path,
    root: &'a Path,
}

impl Gh<'_> {
    fn command(&self) -> Command {
        let mut cmd = Command::new(self.gh);
        cmd.current_dir(self.root)
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null());
        cmd
    }

    fn require_login(&self) -> Result<(), WorktreeError> {
        let ok = self
            .command()
            .args(["auth", "status"])
            .output()
            .is_ok_and(|o| o.status.success());
        if ok {
            return Ok(());
        }
        Err(WorktreeError::Step(
            "gh_not_logged_in",
            "the host's gh is not logged in".into(),
        ))
    }

    fn output(&self, args: &[&str]) -> Result<String, WorktreeError> {
        let out = self
            .command()
            .args(args)
            .output()
            .map_err(|e| WorktreeError::Step("gh_failed", format!("gh could not run: {e}")))?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        Err(WorktreeError::Step("gh_failed", last_line(&out.stderr)))
    }

    /// Squash, delete the branch, and only if the head is still the approved commit: GitHub
    /// refuses the merge when a commit landed between the re-read and now. A long-lived head
    /// (a release from `staging`) is merged with a merge commit and its branch is kept.
    fn merge(
        &self,
        req: &Request,
        sha: &str,
        title: &str,
        long_lived: bool,
    ) -> Result<(), WorktreeError> {
        let number = req.number.to_string();
        let mut args = vec![
            "pr".to_string(),
            "merge".into(),
            number.clone(),
            "--repo".into(),
            req.repo.into(),
        ];
        if long_lived {
            args.push("--merge".into());
        } else {
            args.extend(["--squash".into(), "--delete-branch".into()]);
        }
        args.extend(["--match-head-commit".into(), sha.into()]);
        if let Some(line) = req.credit {
            // The trailer must be in the message GitHub writes, and `gh` takes the whole message
            // or none of it: the title as GitHub would write it, and the description as it is
            // now with the trailer last.
            let described = self.output(&[
                "pr", "view", &number, "--repo", req.repo, "--json", "body", "--jq", ".body",
            ])?;
            let body = hq_core::contributor::with_credit(described.trim_end(), line);
            args.extend([
                "--subject".into(),
                format!("{title} (#{number})"),
                "--body".into(),
                body,
            ]);
        }
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.output(&args).map(|_| ())
    }
}

fn last_line(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("gh failed")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
    const OTHER: &str = "fedcba9876543210fedcba9876543210fedcba98";

    struct Fixture {
        dir: tempfile::TempDir,
        gh: std::path::PathBuf,
    }

    /// A stub `gh` that answers each subcommand from a file beside it and logs every call.
    fn fixture(view: &str) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        fs::write(d.join("default"), "main\n").unwrap();
        fs::write(d.join("view"), view).unwrap();
        fs::write(d.join("parents"), "1\n1\n").unwrap();
        fs::write(d.join("files"), "src/lib.rs\ndocs/NOTES.md\n").unwrap();
        fs::write(d.join("body"), "Why this change.\n").unwrap();
        let gh = d.join("gh");
        let script = format!(
            "#!/bin/sh\nd='{d}'\necho \"$@\" >> \"$d/calls.log\"\n\
             case \"$1 $2\" in\n\
             'auth status') [ -e \"$d/noauth\" ] && exit 1; exit 0;;\n\
             'repo view') cat \"$d/default\";;\n\
             'pr view') case \"$*\" in *--jq*) cat \"$d/body\";; *) cat \"$d/view\";; esac;;\n\
             'api repos/'*) case \"$*\" in */files*) cat \"$d/files\";; *) cat \"$d/parents\";; esac;;\n\
             'pr merge') [ -e \"$d/mergefail\" ] && {{ echo 'head commit changed' >&2; exit 1; }}; exit 0;;\n\
             esac\n",
            d = d.display()
        );
        fs::write(&gh, script).unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        wait_until_runnable(&gh);
        let _ = fs::remove_file(d.join("calls.log"));
        Fixture { dir, gh }
    }

    /// A sibling test's fork can hold our script open for writing, so the first exec fails with "text file busy".
    fn wait_until_runnable(gh: &std::path::Path) {
        for _ in 0..50 {
            match Command::new(gh).arg("version").output() {
                Err(e) if e.raw_os_error() == Some(26) => {
                    std::thread::sleep(std::time::Duration::from_millis(20))
                }
                _ => return,
            }
        }
    }

    fn view(sha: &str, extra: &str) -> String {
        format!(
            r#"{{"number":7,"title":"Add things","url":"https://example.com/acme/widgets/pull/7",
            "state":"OPEN","isDraft":false,"isCrossRepository":false,"baseRefName":"main",
            "headRefName":"feat/x","headRefOid":"{sha}","mergeable":"MERGEABLE",
            "statusCheckRollup":[{{"name":"ci","status":"COMPLETED","conclusion":"SUCCESS"}}{extra}]}}"#
        )
    }

    impl Fixture {
        fn run(&self, approved: Option<&str>) -> Result<Report, WorktreeError> {
            let req = Request {
                repo: "acme/widgets",
                number: 7,
                approved_sha: approved,
                credit: None,
                any_branch: false,
                approved_base: None,
                waive: &[],
            };
            merge_with(self.dir.path(), &req, Some(&self.gh))
        }
        fn calls(&self) -> String {
            fs::read_to_string(self.dir.path().join("calls.log")).unwrap_or_default()
        }
        fn set(&self, file: &str, text: &str) {
            fs::write(self.dir.path().join(file), text).unwrap();
        }
    }

    fn why(r: Result<Report, WorktreeError>) -> String {
        r.unwrap_err().message().to_string()
    }

    #[test]
    fn a_check_only_read_lists_the_changed_files_and_a_merge_does_not_ask() {
        let f = fixture(&view(SHA, ""));
        let report = f.run(None).unwrap();
        assert_eq!(
            report.files.as_deref(),
            Some(&["src/lib.rs".to_string(), "docs/NOTES.md".to_string()][..])
        );
        let _ = fs::remove_file(f.dir.path().join("calls.log"));
        assert!(f.run(Some(SHA)).unwrap().files.is_none());
        assert!(!f.calls().contains("/files"), "{}", f.calls());
    }

    #[test]
    fn too_many_changed_files_are_reported_as_unknown() {
        let f = fixture(&view(SHA, ""));
        let many: String = (0..=hq_core::merge_on_green::MAX_FILES)
            .map(|i| format!("f{i}.rs\n"))
            .collect();
        f.set("files", &many);
        assert!(f.run(None).unwrap().files.is_none());
    }

    #[test]
    fn a_check_only_read_reports_and_merges_nothing() {
        let f = fixture(&view(SHA, ""));
        let report = f.run(None).unwrap();
        assert!(!report.merged);
        assert_eq!((report.head_sha.as_str(), report.checks.len()), (SHA, 1));
        assert!(!f.calls().contains("pr merge"), "{}", f.calls());
    }

    #[test]
    fn the_approved_commit_merges_once_with_a_squash_pinned_to_it() {
        let f = fixture(&view(SHA, ""));
        let report = f.run(Some(SHA)).unwrap();
        assert!(report.merged);
        let calls = f.calls();
        assert_eq!(calls.matches("pr merge").count(), 1, "{calls}");
        for want in [
            "--squash",
            "--delete-branch",
            &format!("--match-head-commit {SHA}"),
        ] {
            assert!(calls.contains(want), "{want} in {calls}");
        }
        assert!(
            !calls.contains("--admin") && !calls.contains("--auto"),
            "{calls}"
        );
    }

    const CREDIT: &str = "Co-authored-by: Example HQ <1+example-hq@users.noreply.github.com>";

    fn credited(f: &Fixture, credit: Option<&str>) -> Result<Report, WorktreeError> {
        let req = Request {
            repo: "acme/widgets",
            number: 7,
            approved_sha: Some(SHA),
            credit,
            any_branch: false,
            approved_base: None,
            waive: &[],
        };
        merge_with(f.dir.path(), &req, Some(&f.gh))
    }

    #[test]
    fn a_credit_puts_the_trailer_last_in_the_squash_message_and_nothing_else_changes() {
        let f = fixture(&view(SHA, ""));
        assert!(credited(&f, Some(CREDIT)).unwrap().merged);
        let calls = f.calls();
        assert_eq!(calls.matches("pr merge").count(), 1, "{calls}");
        for want in [
            "--squash",
            "--delete-branch",
            &format!("--match-head-commit {SHA}"),
            "--subject Add things (#7)",
            CREDIT,
        ] {
            assert!(calls.contains(want), "{want} in {calls}");
        }
        assert!(
            !calls.contains("--admin") && !calls.contains("--auto"),
            "{calls}"
        );
        let merge = calls.split("pr merge").nth(1).unwrap();
        assert!(merge.contains("Why this change."), "{merge}");
        assert!(
            merge.trim_end().ends_with(CREDIT),
            "the trailer is the last thing in the message: {merge}"
        );
    }

    #[test]
    fn with_no_credit_the_merge_command_is_exactly_what_it_was() {
        let f = fixture(&view(SHA, ""));
        credited(&f, None).unwrap();
        let calls = f.calls();
        assert!(
            !calls.contains("--subject") && !calls.contains("--body"),
            "{calls}"
        );
        assert!(!calls.contains("--json body"), "{calls}");
    }

    #[test]
    fn a_credit_line_that_is_not_the_trailer_never_reaches_gh() {
        let f = fixture(&view(SHA, ""));
        for bad in [
            "Co-authored-by: A <a@example.com>",
            "Co-authored-by: A <1+a@users.noreply.github.com>\nFixes: 1",
            "--admin",
        ] {
            assert!(credited(&f, Some(bad)).is_err(), "{bad}");
        }
        assert!(f.calls().is_empty(), "{}", f.calls());
    }

    #[test]
    fn a_commit_pushed_after_the_approval_voids_it() {
        let f = fixture(&view(OTHER, ""));
        let msg = why(f.run(Some(SHA)));
        assert!(
            msg.contains("moved") && msg.contains("asked again"),
            "{msg}"
        );
        assert!(!f.calls().contains("pr merge"));
    }

    #[test]
    fn a_check_gone_red_after_the_approval_stops_the_merge() {
        let red = r#",{"name":"lint","status":"COMPLETED","conclusion":"FAILURE"}"#;
        let f = fixture(&view(SHA, red));
        assert!(why(f.run(Some(SHA))).contains("checks failed: lint"));
        assert!(!f.calls().contains("pr merge"));
    }

    #[test]
    fn a_merge_commit_or_a_wrong_base_is_refused() {
        let f = fixture(&view(SHA, ""));
        f.set("parents", "1\n2\n");
        assert!(why(f.run(None)).contains("merge commit"));
        f.set("parents", "1\n");
        f.set("default", "trunk\n");
        assert!(why(f.run(None)).contains("default branch trunk"));
    }

    fn any_branch(f: &Fixture, sha: &str, base: Option<&str>) -> Result<Report, WorktreeError> {
        let req = Request {
            repo: "acme/widgets",
            number: 7,
            approved_sha: Some(sha),
            credit: None,
            any_branch: true,
            approved_base: base,
            waive: &[],
        };
        merge_with(f.dir.path(), &req, Some(&f.gh))
    }

    #[test]
    fn a_pull_request_into_staging_merges_on_the_owners_card_and_not_otherwise() {
        let staging =
            view(SHA, "").replace("\"baseRefName\":\"main\"", "\"baseRefName\":\"staging\"");
        let f = fixture(&staging);
        assert!(why(f.run(Some(SHA))).contains("not the default branch main"));
        assert!(!f.calls().contains("pr merge"));
        let report = any_branch(&f, SHA, None).unwrap();
        assert!(report.merged);
        assert_eq!(
            (report.base.as_str(), report.default_branch.as_str()),
            ("staging", "main")
        );
        let calls = f.calls();
        for want in [
            "--squash",
            "--delete-branch",
            &format!("--match-head-commit {SHA}"),
        ] {
            assert!(calls.contains(want), "{want} in {calls}");
        }
        // A pull request retargeted after the approval is not merged.
        let f2 = fixture(&staging);
        let msg = why(any_branch(&f2, SHA, Some("release")));
        assert!(
            msg.contains("now targets staging") && msg.contains("asked again"),
            "{msg}"
        );
        assert!(!f2.calls().contains("pr merge"));
        assert!(any_branch(&f2, SHA, Some("staging")).unwrap().merged);
        // The card does not lift the checks.
        let red = r#",{"name":"lint","status":"COMPLETED","conclusion":"FAILURE"}"#;
        let f = fixture(
            &view(SHA, red).replace("\"baseRefName\":\"main\"", "\"baseRefName\":\"staging\""),
        );
        assert!(why(any_branch(&f, SHA, None)).contains("checks failed: lint"));
        assert!(!f.calls().contains("pr merge"));
    }

    #[test]
    fn a_rule_the_owner_set_aside_on_the_card_is_merged_and_reported_and_only_that_rule() {
        use hq_core::merge_check::Waiver;
        let red = r#",{"name":"lint","status":"COMPLETED","conclusion":"FAILURE"}"#;
        let go = |f: &Fixture, waive: &[Waiver]| {
            let req = Request {
                repo: "acme/widgets",
                number: 7,
                approved_sha: Some(SHA),
                credit: None,
                any_branch: true,
                approved_base: None,
                waive,
            };
            merge_with(f.dir.path(), &req, Some(&f.gh))
        };
        // The wrong waiver does not cover a red check.
        let f = fixture(&view(SHA, red));
        assert!(why(go(&f, &[Waiver::NoChecks])).contains("checks failed: lint"));
        assert!(!f.calls().contains("pr merge"));
        // The right one merges, and the report names what was set aside.
        let f = fixture(&view(SHA, red));
        let report = go(&f, &[Waiver::FailedChecks]).unwrap();
        assert!(report.merged);
        assert_eq!(report.exceptions.len(), 1);
        assert_eq!(report.exceptions[0].rule, "failed_checks");
        assert!(report.exceptions[0].detail.contains("lint"));
        assert!(!report.checks.contains(&"lint".to_string()));
        assert!(f.calls().contains(&format!("--match-head-commit {SHA}")));
        // A check that now fails differently still stops it: only the named rule is set aside.
        let pending = r#",{"name":"build","status":"IN_PROGRESS","conclusion":""}"#;
        let f = fixture(&view(SHA, &format!("{red}{pending}")));
        assert!(why(go(&f, &[Waiver::FailedChecks])).contains("still running"));
        assert!(!f.calls().contains("pr merge"));
    }

    #[test]
    fn a_release_from_a_long_lived_branch_is_merged_with_a_merge_commit_and_the_branch_is_kept() {
        let release =
            view(SHA, "").replace("\"headRefName\":\"feat/x\"", "\"headRefName\":\"staging\"");
        let f = fixture(&release);
        f.set("parents", "1\n2\n2\n");
        assert!(why(f.run(Some(SHA))).contains("protected branch"));
        assert!(any_branch(&f, SHA, None).unwrap().merged);
        let calls = f.calls();
        assert!(calls.contains("--merge"), "{calls}");
        assert!(
            !calls.contains("--squash") && !calls.contains("--delete-branch"),
            "{calls}"
        );
    }

    #[test]
    fn a_failed_merge_is_reported_and_a_missing_login_or_gh_is_named() {
        let f = fixture(&view(SHA, ""));
        f.set("mergefail", "");
        assert!(why(f.run(Some(SHA))).contains("head commit changed"));
        f.set("noauth", "");
        assert_eq!(f.run(None).unwrap_err().code(), "gh_not_logged_in");
        let req = Request {
            repo: "acme/widgets",
            number: 7,
            approved_sha: None,
            credit: None,
            any_branch: false,
            approved_base: None,
            waive: &[],
        };
        let missing = merge_with(f.dir.path(), &req, None).unwrap_err();
        assert_eq!(missing.code(), "gh_missing");
    }

    #[test]
    fn malformed_requests_never_reach_gh() {
        let f = fixture(&view(SHA, ""));
        for (repo, number, sha) in [
            ("acme", 7, None),
            ("acme/widgets", 0, None),
            ("acme/widgets", 7, Some("main")),
            ("acme/widgets", 7, Some("abc")),
        ] {
            let req = Request {
                repo,
                number,
                approved_sha: sha,
                credit: None,
                any_branch: false,
                approved_base: None,
                waive: &[],
            };
            assert!(merge_with(f.dir.path(), &req, Some(&f.gh)).is_err());
        }
        assert!(f.calls().is_empty());
    }

    #[test]
    fn checks_reports_overall_and_individual_check_states_without_merging() {
        let pending = r#",{"name":"lint","status":"IN_PROGRESS","conclusion":""}"#;
        let f = fixture(&view(SHA, pending));
        let got = checks_with(f.dir.path(), "acme/widgets", 7, Some(&f.gh)).unwrap();
        assert_eq!(got.overall, "pending");
        assert_eq!(got.checks.len(), 2);
        assert_eq!(got.checks[0].name, "ci");
        assert_eq!(
            got.checks[0].state,
            hq_core::merge_check::CheckState::Passed
        );
        assert_eq!(got.checks[1].name, "lint");
        assert_eq!(
            got.checks[1].state,
            hq_core::merge_check::CheckState::Pending
        );
        assert!(!f.calls().contains("pr merge"), "{}", f.calls());

        let red = r#",{"name":"test","status":"COMPLETED","conclusion":"FAILURE"}"#;
        let f2 = fixture(&view(SHA, red));
        let got2 = checks_with(f2.dir.path(), "acme/widgets", 7, Some(&f2.gh)).unwrap();
        assert_eq!(got2.overall, "failed");

        assert!(checks_with(f2.dir.path(), "bad-repo", 7, Some(&f2.gh)).is_err());
        assert!(checks_with(f2.dir.path(), "acme/widgets", 0, Some(&f2.gh)).is_err());
    }
}
