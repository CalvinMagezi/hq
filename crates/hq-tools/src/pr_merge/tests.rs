use super::*;
use crate::agent_host::scripted::ScriptedHost;
use crate::owner_attestation::{APPROVED_ARG, attestation};
use std::os::unix::fs::PermissionsExt;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const NEW_SHA: &str = "fedcba9876543210fedcba9876543210fedcba98";

/// A scripted host that answers for any pull request number from `plan_<n>.json`: a read prints
/// it, a merge prints it as merged, and `error_<n>.json` makes the read fail. Every call is logged.
struct Fixture {
    dir: tempfile::TempDir,
    db: Database,
    repo: &'static str,
}

fn plan(repo: &str, n: u64, sha: &str) -> String {
    plan_between(repo, n, sha, "feat/", "main")
}

/// A plan for a pull request from `head` into `base`, in a repository whose default is `main`.
fn plan_between(repo: &str, n: u64, sha: &str, head: &str, base: &str) -> String {
    let head = if head.ends_with('/') {
        format!("{head}{n}")
    } else {
        head.to_string()
    };
    format!(
        r#"{{"repo":"{repo}","number":{n},"title":"Pull {n}","url":"https://example.com/{repo}/pull/{n}","head_sha":"{sha}","base":"{base}","default_branch":"main","head_ref":"{head}","checks":["ci","lint"],"merged":false}}"#
    )
}

fn fixture(repo: &'static str) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let script = "#!/bin/sh\nd=\"$(dirname \"$0\")\"\necho \"$@\" >> \"$d/calls.log\"\n\
        n=$(echo \"$*\" | grep -o '\"number\":[0-9]*' | head -1 | cut -d: -f2)\n\
        if echo \"$*\" | grep -q 'approved_sha\":null'; then\n\
          if [ -e \"$d/error_$n.json\" ]; then cat \"$d/error_$n.json\" >&2; exit 1; fi\n\
          cat \"$d/plan_$n.json\"; exit 0; fi\n\
        if [ -e \"$d/mergefail_$n\" ]; then echo '{\"error\":{\"code\":\"refused\",\"message\":\"head commit changed\"}}' >&2; exit 1; fi\n\
        sed 's/\"merged\":false/\"merged\":true/' \"$d/plan_$n.json\"\n";
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    Fixture {
        dir,
        db: Database::open_memory().unwrap(),
        repo,
    }
}

impl Fixture {
    fn set(&self, n: u64, sha: &str) {
        std::fs::write(
            self.dir.path().join(format!("plan_{n}.json")),
            plan(self.repo, n, sha),
        )
        .unwrap();
    }

    fn set_between(&self, n: u64, sha: &str, head: &str, base: &str) {
        std::fs::write(
            self.dir.path().join(format!("plan_{n}.json")),
            plan_between(self.repo, n, sha, head, base),
        )
        .unwrap();
    }

    /// A plan whose read set aside one rule the owner may accept.
    fn set_with_exception(&self, n: u64, sha: &str, rule: &str, detail: &str) {
        let plan = plan(self.repo, n, sha)
            .replace(r#""checks":["ci","lint"]"#, r#""checks":["ci"]"#)
            .replace(
                r#""merged":false"#,
                &format!(
                    r#""merged":false,"exceptions":[{{"rule":"{rule}","detail":"{detail}"}}]"#
                ),
            );
        std::fs::write(self.dir.path().join(format!("plan_{n}.json")), plan).unwrap();
    }

    fn fail_read(&self, n: u64, message: &str) {
        std::fs::write(
            self.dir.path().join(format!("error_{n}.json")),
            format!(r#"{{"error":{{"code":"refused","message":"{message}"}}}}"#),
        )
        .unwrap();
    }

    fn fail_merge(&self, n: u64) {
        std::fs::write(self.dir.path().join(format!("mergefail_{n}")), "").unwrap();
    }

    fn host(&self) -> Host {
        Arc::new(
            ScriptedHost::new(self.dir.path().join("scripted-host")).without_binary_preflight(),
        )
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("calls.log")).unwrap_or_default()
    }

    fn merges(&self) -> usize {
        self.calls().matches("approved_sha\":\"").count()
    }

    fn pr(&self, n: u64) -> String {
        format!("{}#{n}", self.repo)
    }

    async fn check(&self, cfg: &PublishConfig, ns: &[u64]) -> Value {
        let reqs: Vec<Req> = ns
            .iter()
            .map(|n| Req {
                repo: self.repo.into(),
                number: *n,
                sha: None,
                waive: Vec::new(),
            })
            .collect();
        let host = self.host();
        let open = move |_: Option<&str>| Ok(host.clone());
        let mut hosts = Hosts {
            open: &open,
            made: HashMap::new(),
        };
        check_with(&self.db, cfg, &reqs, None, &mut hosts)
            .await
            .unwrap()
    }

    async fn merge(&self, ns: &[(u64, &str)]) -> Value {
        self.merge_waiving(ns, &[]).await
    }

    async fn merge_waiving(&self, ns: &[(u64, &str)], waive: &[Waiver]) -> Value {
        let reqs: Vec<Req> = ns
            .iter()
            .map(|(n, sha)| Req {
                repo: self.repo.into(),
                number: *n,
                sha: Some(sha.to_string()),
                waive: waive.to_vec(),
            })
            .collect();
        let host = self.host();
        let open = move |_: Option<&str>| Ok(host.clone());
        let mut hosts = Hosts {
            open: &open,
            made: HashMap::new(),
        };
        merge_with(&reqs, &mut hosts).await.unwrap()
    }
}

fn merge_args(repo: &str, prs: &[(u64, &str)]) -> Value {
    json!({
        "action": "merge",
        "prs": prs.iter().map(|(n, sha)| json!({"pr": format!("{repo}#{n}"), "sha": sha})).collect::<Vec<_>>(),
    })
}

#[tokio::test]
async fn check_reports_ready_and_refused_and_merges_nothing() {
    let f = fixture("acme/check-reports");
    f.set(3, SHA);
    f.set(4, SHA);
    f.fail_read(4, "checks failed: lint");
    let said = f.check(&PublishConfig::default(), &[3, 4]).await;
    let ready = said["ready"].as_array().unwrap();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0]["sha"], SHA);
    assert_eq!(ready[0]["checks_passed"], json!(["ci", "lint"]));
    let refused = said["refused"].as_array().unwrap();
    assert_eq!(refused.len(), 1);
    let why = refused[0]["why"].as_str().unwrap();
    assert!(why.contains("checks failed: lint"), "{why}");
    assert_eq!(f.merges(), 0, "{}", f.calls());
}

#[tokio::test]
async fn a_repository_on_never_merge_is_refused_without_asking_the_host() {
    let f = fixture("acme/never-merge");
    f.set(1, SHA);
    let cfg = PublishConfig {
        never_merge: vec!["ACME/never-merge".into()],
        ..Default::default()
    };
    let said = f.check(&cfg, &[1]).await;
    assert!(said["ready"].as_array().unwrap().is_empty());
    let why = said["refused"][0]["why"].as_str().unwrap();
    assert!(why.contains("never merges"), "{why}");
    assert!(f.calls().is_empty(), "{}", f.calls());
}

impl Fixture {
    async fn read(&self, cfg: &PublishConfig, n: u64) -> Readiness {
        let host = self.host();
        let open = move |_: Option<&str>| Ok(host.clone());
        let mut hosts = Hosts {
            open: &open,
            made: HashMap::new(),
        };
        read_with(&self.db, cfg, self.repo, n, None, &mut hosts).await
    }
}

#[tokio::test]
async fn a_read_for_a_card_gives_the_facts_and_remembers_them_for_the_card() {
    use hq_core::merge_check::Block;
    let f = fixture("acme/read-for-card");
    f.set(3, SHA);
    let Readiness::Ready(o) = f.read(&PublishConfig::default(), 3).await else {
        panic!("not ready");
    };
    assert_eq!(o.head_sha, SHA);
    // The same read the card quotes: a merge call for it can be put to the owner.
    let args = merge_call("acme/read-for-card", 3, SHA);
    assert!(is_merge_of(&args, "ACME/read-for-card", 3, SHA));
    assert!(!is_merge_of(&args, "acme/read-for-card", 3, NEW_SHA));
    assert!(!is_merge_of(&args, "acme/read-for-card", 4, SHA));
    assert!(card_text(&args).unwrap().unwrap().contains("Pull 3"));

    // Each rule the host reports comes back as its kind, and the words stay with the host.
    for (reason, want) in [
        (
            "the pull request is a draft; mark it ready for review first",
            Block::Draft,
        ),
        (
            "the pull request is not mergeable (conflicting); resolve conflicts first",
            Block::Conflict,
        ),
        ("checks still running: lint", Block::NotGreen),
        ("the pull request is merged, not open", Block::NotOpen),
    ] {
        f.set(5, SHA);
        f.fail_read(5, reason);
        match f.read(&PublishConfig::default(), 5).await {
            Readiness::Blocked { block, .. } => assert_eq!(block, want, "{reason}"),
            other => panic!("{reason}: {other:?}"),
        }
    }
    assert_eq!(f.merges(), 0, "reading never merges: {}", f.calls());
}

#[tokio::test]
async fn a_read_for_a_card_in_a_never_merge_repository_or_without_a_computer_says_so() {
    let f = fixture("acme/read-never");
    f.set(1, SHA);
    let cfg = PublishConfig {
        never_merge: vec!["acme/read-never".into()],
        ..Default::default()
    };
    assert!(matches!(f.read(&cfg, 1).await, Readiness::NeverMerge));
    assert!(f.calls().is_empty(), "{}", f.calls());

    let open = |_: Option<&str>| -> Result<Host> { bail!("no computer is connected") };
    let mut hosts = Hosts {
        open: &open,
        made: HashMap::new(),
    };
    let read = read_with(
        &f.db,
        &PublishConfig::default(),
        "acme/read-never",
        2,
        None,
        &mut hosts,
    )
    .await;
    assert!(matches!(read, Readiness::NoHost(_)), "{read:?}");
}

#[tokio::test]
async fn the_config_gate_for_helpers_does_not_block_the_owners_chat() {
    // `merge.enabled` is off and no repository is listed: a check still reads the pull request.
    let f = fixture("acme/gate-off");
    f.set(5, SHA);
    let cfg = PublishConfig::default();
    assert!(!cfg.merge.enabled && cfg.repos.is_empty());
    let said = f.check(&cfg, &[5]).await;
    assert_eq!(said["ready"].as_array().unwrap().len(), 1);
}

#[test]
fn the_card_shows_what_was_read_and_not_what_the_model_says() {
    let repo = "acme/card-text";
    let o = |sha: &str| MergeOutcome {
        repo: repo.into(),
        number: 3,
        title: "Fix\nthe thing".into(),
        url: format!("https://example.com/{repo}/pull/3"),
        head_sha: sha.into(),
        base: "main".into(),
        default_branch: "main".into(),
        head_ref: "feat/x".into(),
        checks: vec!["ci".into(), "lint".into()],
        merged: false,
        files: None,
        exceptions: Vec::new(),
    };
    let args = merge_args(repo, &[(3, SHA)]);
    // Never checked: the owner is not asked.
    let err = card_text(&args).unwrap_err();
    assert!(err.downcast_ref::<Refusal>().is_some(), "{err}");
    assert!(err.to_string().contains("action check first"), "{err}");

    remember(&o(SHA), Some("laptop"));
    let text = card_text(&args).unwrap().unwrap();
    for want in [
        "acme/card-text#3",
        "Fix the thing",
        "feat/x",
        SHA,
        "ci, lint",
        "pull/3",
    ] {
        assert!(text.contains(want), "{want} in {text}");
    }
    assert_eq!(card_text(&args).unwrap().unwrap(), text, "stable text");

    // Checking the same commit again while the card waits must not change the card: the time of
    // the read is part of what the approval binds.
    std::thread::sleep(std::time::Duration::from_millis(5));
    remember(&o(SHA), Some("laptop"));
    assert_eq!(
        card_text(&args).unwrap().unwrap(),
        text,
        "same commit, same card"
    );

    // The model names a commit that was not read: refused, not asked.
    let other = card_text(&merge_args(repo, &[(3, NEW_SHA)])).unwrap_err();
    assert!(other.to_string().contains("check again"), "{other}");

    // A check reads nothing for the card.
    assert!(
        card_text(&json!({"action": "check", "prs": [format!("{repo}#3")]}))
            .unwrap()
            .is_none()
    );
}

#[test]
fn only_merge_changes_anything_and_names_every_commit() {
    assert!(!changes_repository(&json!({"action": "check", "prs": []})));
    assert!(changes_repository(&json!({"action": "merge"})));
    assert!(describe(&json!({"action": "check"})).is_none());
    let note = describe(&json!({"action": "merge"})).unwrap();
    assert!(note.contains("skipped, not merged") && note.contains("Nothing is forced"));

    // merge needs a commit for every pull request, and addresses must parse.
    let bare = json!({"action": "merge", "prs": ["acme/w#3"]});
    assert!(requests(&bare).unwrap_err().to_string().contains("commit"));
    let bad_sha = json!({"action": "merge", "prs": [{"pr": "acme/w#3", "sha": "main"}]});
    assert!(requests(&bad_sha).is_err());
    assert!(requests(&json!({"action": "check", "prs": ["nonsense"]})).is_err());
    assert!(requests(&json!({"action": "check", "prs": []})).is_err());
    let many: Vec<String> = (1..=11).map(|n| format!("acme/w#{n}")).collect();
    assert!(requests(&json!({"action": "check", "prs": many})).is_err());
    // Addresses, and the same pull request twice, are fine.
    let ok = requests(&json!({
        "action": "check",
        "prs": ["https://github.com/acme/w/pull/3", "acme/w#3", "acme/w#4"],
    }))
    .unwrap();
    assert_eq!(ok.len(), 2);
}

#[tokio::test]
async fn a_merge_only_happens_for_the_commit_that_was_read_and_approved() {
    let f = fixture("acme/merge-flow");
    f.set(3, SHA);
    f.set(4, SHA);
    f.check(&PublishConfig::default(), &[3, 4]).await;
    assert_eq!(f.merges(), 0);

    // #3 merges at the commit the owner saw; #4 is claimed at a commit nobody read.
    let done = f.merge(&[(3, SHA), (4, NEW_SHA)]).await;
    assert_eq!(done["merged"].as_array().unwrap().len(), 1);
    assert_eq!(done["merged"][0]["pr"], f.pr(3));
    let skipped = done["not_merged"].as_array().unwrap();
    assert_eq!(skipped.len(), 1);
    assert!(
        skipped[0]["why"]
            .as_str()
            .unwrap()
            .contains("different commit")
    );
    assert_eq!(f.merges(), 1, "{}", f.calls());
    assert!(
        f.calls().contains(&format!("\"approved_sha\":\"{SHA}\"")),
        "{}",
        f.calls()
    );

    // A merge spends what was read: asking again for #3 needs a new check.
    let again = f.merge(&[(3, SHA)]).await;
    assert!(again["merged"].as_array().unwrap().is_empty());
    assert!(
        again["not_merged"][0]["why"]
            .as_str()
            .unwrap()
            .contains("check first")
    );
    assert_eq!(f.merges(), 1);
}

#[tokio::test]
async fn a_pull_request_the_host_refuses_is_reported_and_the_rest_still_merge() {
    let f = fixture("acme/host-refuses");
    f.set(3, SHA);
    f.set(4, SHA);
    f.check(&PublishConfig::default(), &[3, 4]).await;
    f.fail_merge(3);
    let done = f.merge(&[(3, SHA), (4, SHA)]).await;
    assert_eq!(done["merged"].as_array().unwrap().len(), 1);
    assert_eq!(done["merged"][0]["pr"], f.pr(4));
    let why = done["not_merged"][0]["why"].as_str().unwrap();
    assert!(why.contains("head commit changed"), "{why}");
}

#[tokio::test]
async fn the_tool_refuses_to_merge_without_the_owners_secret() {
    let repo = "acme/no-secret";
    let tool = PrMergeTool::new(Arc::new(Database::open_memory().unwrap()));
    let args = merge_args(repo, &[(3, SHA)]);
    let said = tool.execute(args.clone()).await.unwrap_err().to_string();
    assert!(said.contains("only after the owner approves"), "{said}");

    // A guess at the secret is no better, and nothing in `prs` can carry one.
    let mut guessed = args.clone();
    guessed[APPROVED_ARG] = json!("guess");
    assert!(tool.execute(guessed).await.is_err());
    let mut smuggled = args;
    smuggled["prs"][0][APPROVED_ARG] = json!(attestation());
    let said = tool.execute(smuggled).await.unwrap_err().to_string();
    assert!(said.contains("only after the owner approves"), "{said}");
}

#[test]
fn the_repository_of_a_helpers_worktree_names_the_host_that_has_its_login() {
    use hq_db::harness_sessions_registry as registry;
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        registry::insert(
            c,
            &registry::NewSession {
                id: "hs-site",
                harness: "claude-code",
                label: "",
                cwd: "/srv/hq/worktrees/Site.Example.io/hs-site",
                mission_id: None,
                placement: registry::Placement {
                    host: "laptop",
                    agent_name: "hs-site",
                    workspace_id: "w",
                    pane_id: "p",
                },
                purpose: None,
            },
        )
    })
    .unwrap();
    assert_eq!(
        host_of_repo(&db, "owner/site.example.io").as_deref(),
        Some("laptop")
    );
    assert_eq!(host_of_repo(&db, "owner/other"), None);
}

#[tokio::test]
async fn a_pull_request_into_staging_is_read_carded_and_merged_with_no_refusal_on_the_way() {
    // The dead end this fixes: raremark-platform#78 targets `staging`, and HQ told the owner to
    // merge it by hand on GitHub. Now the read says it is ready, the card names the base plainly,
    // and the owner's Allow merges it, pinned to the base they saw.
    let f = fixture("acme/into-staging");
    f.set_between(78, SHA, "feat/x", "staging");
    // Not on any helper list, and the helper merge gate is off.
    let said = f.check(&PublishConfig::default(), &[78]).await;
    assert_eq!(said["ready"].as_array().unwrap().len(), 1, "{said}");
    assert_eq!(said["ready"][0]["base"], "staging");
    assert_eq!(said["ready"][0]["default_branch"], "main");
    assert!(said["refused"].as_array().unwrap().is_empty());

    let text = card_text(&merge_args(f.repo, &[(78, SHA)]))
        .unwrap()
        .unwrap();
    assert!(text.contains("branch feat/x into staging"), "{text}");
    assert!(
        text.contains("merges into staging, not the repository's default branch (main)"),
        "{text}"
    );
    assert!(!text.contains("long-lived"), "{text}");

    let done = f.merge(&[(78, SHA)]).await;
    assert_eq!(done["merged"].as_array().unwrap().len(), 1, "{done}");
    let calls = f.calls();
    // Both calls tell the host the owner's card names the branches; the merge pins the base.
    assert_eq!(calls.matches("\"any_branch\":true").count(), 2, "{calls}");
    assert!(calls.contains("\"approved_base\":\"staging\""), "{calls}");
}

#[tokio::test]
async fn a_release_from_a_long_lived_branch_says_how_it_is_merged() {
    let f = fixture("acme/release-pr");
    f.set_between(80, SHA, "staging", "main");
    let said = f.check(&PublishConfig::default(), &[80]).await;
    assert_eq!(said["ready"].as_array().unwrap().len(), 1, "{said}");
    let text = card_text(&merge_args(f.repo, &[(80, SHA)]))
        .unwrap()
        .unwrap();
    assert!(text.contains("branch staging into main"), "{text}");
    assert!(text.contains("long-lived branch"), "{text}");
    assert!(
        text.contains("merge commit and the branch is kept"),
        "{text}"
    );
    assert!(
        !text.contains("not the repository's default branch"),
        "{text}"
    );
}

#[tokio::test]
async fn a_host_too_old_for_the_new_merge_is_named_not_left_as_a_protocol_error() {
    let f = fixture("acme/old-host");
    f.set_between(81, SHA, "feat/x", "staging");
    f.fail_read(
        81,
        "invalid params: unknown field `any_branch`, expected one of `repo`",
    );
    let said = f.check(&PublishConfig::default(), &[81]).await;
    let why = said["refused"][0]["why"].as_str().unwrap();
    assert!(
        why.contains("host is older") && why.contains("host_update"),
        "{why}"
    );
    assert!(!why.contains("unknown field"), "{why}");
}

#[test]
fn a_helper_stopped_by_the_base_branch_is_pointed_at_the_owners_card() {
    use crate::harness_session::merge::with_owner_route;
    let base = with_owner_route("the pull request targets staging, not the default branch main");
    assert!(
        base.contains("ask HQ's main chat") && base.contains("both branches"),
        "{base}"
    );
    let head = with_owner_route(
        "staging is a protected branch and is never merged from; ask the owner to merge it by hand",
    );
    assert!(head.contains("ask HQ's main chat"), "{head}");
    // A red check can be accepted by the owner on the card; a running check is only waited for.
    let red = with_owner_route("checks failed: lint");
    assert!(
        red.starts_with("checks failed: lint") && red.contains("approving"),
        "{red}"
    );
    let running = with_owner_route("checks still running: ci");
    assert_eq!(running, "checks still running: ci");
    let draft = with_owner_route("the pull request is a draft; mark it ready for review first");
    assert!(!draft.contains("main chat"), "{draft}");
}

#[tokio::test]
async fn a_red_check_the_owner_accepts_is_checked_carded_and_merged_with_the_exception_named() {
    // The dead end this fixes: a pull request with a failed check (or no CI at all) was refused
    // and the owner told to merge it on GitHub. Now the refusal says the owner can accept it, and
    // the card names exactly what they accept.
    let f = fixture("acme/red-check");
    f.fail_read(90, "checks failed: lint");
    let said = f.check(&PublishConfig::default(), &[90]).await;
    assert_eq!(said["refused"][0]["owner_can_accept"], "failed_checks");
    assert!(
        said["next"]
            .as_str()
            .unwrap()
            .contains("accepts that exception")
    );

    // A read made with the waiver passes and remembers the exception.
    std::fs::remove_file(f.dir.path().join("error_90.json")).unwrap();
    f.set_with_exception(90, SHA, "failed_checks", "checks failed: lint");
    let reqs = vec![Req {
        repo: f.repo.into(),
        number: 90,
        sha: None,
        waive: vec![Waiver::FailedChecks],
    }];
    let host = f.host();
    let open = move |_: Option<&str>| Ok(host.clone());
    let mut hosts = Hosts {
        open: &open,
        made: HashMap::new(),
    };
    let said = check_with(&f.db, &PublishConfig::default(), &reqs, None, &mut hosts)
        .await
        .unwrap();
    assert_eq!(
        said["ready"][0]["exceptions"][0]["rule"], "failed_checks",
        "{said}"
    );
    assert!(f.calls().contains("\"waive\":[\"failed_checks\"]"));

    // A merge call that does not name the rule is not carded: the owner is never asked about
    // an exception the call did not spell out.
    let err = card_text(&merge_args(f.repo, &[(90, SHA)])).unwrap_err();
    assert!(err.downcast_ref::<Refusal>().is_some(), "{err}");
    assert!(err.to_string().contains("waive"), "{err}");

    let args = json!({"action": "merge", "prs": [{"pr": f.pr(90), "sha": SHA, "waive": ["failed_checks"]}]});
    let text = card_text(&args).unwrap().unwrap();
    assert!(
        text.contains("You are approving an exception: a check has failed"),
        "{text}"
    );
    assert!(text.contains("lint"), "{text}");
    assert!(text.contains("checks passed: ci"), "{text}");

    // The merge hands the host exactly the rule the read found and the call named.
    let done = f
        .merge_waiving(&[(90, SHA)], &[Waiver::FailedChecks, Waiver::NoChecks])
        .await;
    assert_eq!(done["merged"].as_array().unwrap().len(), 1, "{done}");
    let calls = f.calls();
    let last = calls.lines().last().unwrap();
    assert!(last.contains("\"waive\":[\"failed_checks\"]"), "{last}");
    assert!(!last.contains("no_checks"), "{last}");
}

#[test]
fn an_unknown_waiver_word_is_an_error_and_a_draft_has_no_waiver() {
    let args = json!({"action": "check", "prs": [{"pr": "acme/w#1", "waive": ["failed_check"]}]});
    assert!(
        requests(&args)
            .unwrap_err()
            .to_string()
            .contains("not a rule the owner can set aside")
    );
    let args = json!({"action": "check", "prs": [{"pr": "acme/w#1", "waive": ["draft"]}]});
    assert!(requests(&args).is_err());
    let args = json!({"action": "check", "prs": [{"pr": "acme/w#1", "waive": "failed_checks"}]});
    assert!(requests(&args).is_err());
}
