use super::*;
use crate::harness_session::job_card::SCOPE_ARG;

const CHAT: &str = "web:t1";

fn db() -> Arc<Database> {
    Arc::new(Database::open_memory().unwrap())
}

fn start() -> Value {
    json!({
        "action": "start",
        "goal": "Build the launcher home screen",
        "done": ["tests pass", "PR open"],
        "folders": ["/work/app"],
        "repos": ["acme/app"],
        "tasks": ["HQ-1"],
        "expected": ["push hq/home-023 to acme/app", "cargo test in /work/app"],
        "time_limit_minutes": 600,
    })
}

fn turn(mut args: Value, chat: &str) -> Value {
    args[SCOPE_ARG] = json!(chat);
    args
}

fn approved(mut args: Value) -> Value {
    args[owner_attestation::APPROVED_ARG] = json!(owner_attestation::attestation());
    args
}

fn rows(db: &Database) -> i64 {
    db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM charters", [], |r| r.get(0))?))
        .unwrap()
}

#[tokio::test]
async fn no_charter_is_made_without_the_owners_approval_of_exactly_that_call() {
    let db = db();
    let tool = CharterTool::new(db.clone());
    let plain = tool.execute(turn(start(), CHAT)).await.unwrap_err();
    assert_eq!(plain.to_string(), owner_attestation::REFUSED);
    for guess in [
        json!({ owner_attestation::APPROVED_ARG: "guess" }),
        json!({ owner_attestation::APPROVED_ARG: true }),
        json!({ "approved": true }),
    ] {
        let mut args = turn(start(), CHAT);
        args.as_object_mut()
            .unwrap()
            .extend(guess.as_object().unwrap().clone());
        assert!(tool.execute(args).await.is_err());
    }
    assert_eq!(rows(&db), 0);
}

#[tokio::test]
async fn a_charter_lasts_across_turns_of_its_chat_and_no_other_chat_sees_it() {
    let db = db();
    let tool = CharterTool::new(db.clone());
    let made = tool.execute(approved(turn(start(), CHAT))).await.unwrap();
    assert_eq!(made["status"], "started");
    assert_eq!(made["charter"]["minutes_left"], 600);
    let seen = tool.execute(turn(json!({}), CHAT)).await.unwrap();
    assert_eq!(seen["status"], "in_force");
    assert_eq!(seen["charter"]["grants"], 0);
    let other = tool.execute(turn(json!({}), "web:t2")).await.unwrap();
    assert_eq!(other["status"], "none");
    // No chat, no charter: a call the runtime named no chat for makes nothing.
    assert!(tool.execute(approved(start())).await.is_err());
    // A model-written scope is replaced by governance; the tool trusts only the runtime's key.
    assert_eq!(rows(&db), 1);
}

#[tokio::test]
async fn end_ends_it_says_none_when_there_was_nothing_and_a_brief_reads_the_log() {
    let db = db();
    let tool = CharterTool::new(db.clone());
    let none = tool
        .execute(turn(json!({"action": "end"}), CHAT))
        .await
        .unwrap();
    assert_eq!(none["status"], "none");
    tool.execute(approved(turn(start(), CHAT))).await.unwrap();
    let now = chrono::Utc::now().timestamp();
    let id = hq_db::charters::latest_for_scope(&db, CHAT)
        .unwrap()
        .unwrap()
        .id;
    hq_db::charters::append(&db, &id, ("worktree_work", "bash", "", "covered", ""), now).unwrap();
    hq_db::charters::append(
        &db,
        &id,
        ("floor:merge", "pr_merge", "acme/app", "owner", "tap Merge"),
        now,
    )
    .unwrap();
    let brief = tool
        .execute(turn(json!({"action": "brief"}), CHAT))
        .await
        .unwrap();
    let text = brief["text"].as_str().unwrap();
    assert!(
        text.contains("1 calls ran without asking, 1 were left to you"),
        "{text}"
    );
    assert!(text.contains("worktree_work: 1"), "{text}");
    let ended = tool
        .execute(turn(json!({"action": "end"}), CHAT))
        .await
        .unwrap();
    assert_eq!(ended["status"], "ended");
    let after = tool.execute(turn(json!({}), CHAT)).await.unwrap();
    assert_eq!(after["status"], "none");
}

#[test]
fn a_bad_charter_is_refused_before_any_card_is_made() {
    for (what, patch) in [
        ("no goal", json!({"goal": ""})),
        ("no scope", json!({"folders": [], "repos": [], "tasks": []})),
        ("shallow folder", json!({"folders": ["/work"]})),
        ("bad repo", json!({"repos": ["nope"]})),
        ("too long", json!({"time_limit_minutes": 99999})),
        ("big reserve", json!({"owner_reserve_percent": 90})),
        ("unknown class", json!({"classes": ["merge_it"]})),
    ] {
        let mut args = start();
        args.as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        let why = refusal(&args);
        assert!(why.is_some(), "{what}");
        assert!(
            why.unwrap().contains("The owner has not been asked"),
            "{what}"
        );
    }
    assert!(refusal(&start()).is_none());
    assert!(refusal(&json!({"action": "explode"})).is_some());
    let mut other = start();
    other["team"] = json!("a-team");
    assert!(refusal(&other).is_some(), "a helper cannot make a charter");
}

#[test]
fn the_card_shows_the_scope_the_limits_the_calls_and_what_still_asks() {
    let card = describe(&start()).unwrap();
    for must in [
        "Build the launcher home screen",
        "/work/app",
        "acme/app",
        "10 hours",
        "no dollar cap",
        "15% of every weekly or monthly window",
        "push hq/home-023 to acme/app",
        "merges anything",
        "you tap Merge",
        "sends anything under your name",
    ] {
        assert!(card.contains(must), "{must}\n{card}");
    }
    assert!(describe(&json!({"action": "status"})).is_none());
    // Without a pre-flight list the card says so rather than implying one yes covers the night.
    let mut bare = start();
    bare.as_object_mut().unwrap().remove("expected");
    assert!(describe(&bare).unwrap().contains("Nothing was listed"));
}

// ---- classify ----

fn work(c: Option<Classified>) -> (Class, Call) {
    match c {
        Some(Classified::Work(k, call)) => (k, call),
        other => panic!("not work: {other:?}"),
    }
}

#[test]
fn every_floor_tool_classifies_as_the_floor() {
    for (tool, floor) in [
        ("pr_merge", Floor::Merge),
        ("google_workspace", Floor::SendAsOwner),
        ("config_edit", Floor::HqSelf),
        ("model_switch", Floor::HqSelf),
        ("host_update", Floor::HqSelf),
        ("remote_mcp_add", Floor::HqSelf),
        ("helper_setup", Floor::Credentials),
        ("browser", Floor::Credentials),
        ("phone_adb", Floor::PhoneControl),
    ] {
        assert_eq!(
            classify(tool, &json!({"action": "x"}), None),
            Some(Classified::Floor(floor)),
            "{tool}"
        );
    }
    assert_eq!(classify("web_fetch", &json!({}), None), None);
    assert_eq!(classify("vault_note", &json!({}), None), None);
}

#[test]
fn files_shell_and_commits_are_the_first_row() {
    for tool in [
        "bash",
        "write_file",
        "edit_file",
        "file_edit_batch",
        "rollback_file",
    ] {
        let (class, call) = work(classify(tool, &json!({}), Some("/work/app")));
        assert_eq!((class, call.folder), (Class::WorktreeWork, None), "{tool}");
    }
    let (class, call) = work(classify(
        "git_commit",
        &json!({"message": "x"}),
        Some("/work/app"),
    ));
    assert_eq!(class, Class::WorktreeWork);
    assert_eq!(call.folder.as_deref(), Some("/work/app"));
}

#[test]
fn github_write_is_an_hq_branch_of_the_named_repository() {
    let (class, call) = work(classify(
        "github_write",
        &json!({"repo": "acme/app", "branch": "home-023", "message": "m"}),
        None,
    ));
    assert_eq!(class, Class::Publish);
    assert_eq!(call.repo.as_deref(), Some("acme/app"));
    assert_eq!(call.branch.as_deref(), Some("hq/home-023"));
    // A model that already wrote hq/ is not double prefixed, and cannot name main this way.
    let (_, call) = work(classify(
        "github_write",
        &json!({"repo": "acme/app", "branch": "hq/x"}),
        None,
    ));
    assert_eq!(call.branch.as_deref(), Some("hq/x"));
    let (_, call) = work(classify(
        "github_write",
        &json!({"repo": "acme/app", "branch": "main"}),
        None,
    ));
    assert_eq!(call.branch.as_deref(), Some("hq/main"));
    assert_eq!(
        classify("github_write", &json!({"repo": "acme/app"}), None),
        None
    );
}

#[test]
fn host_run_is_a_build_only_for_workspace_kinds_and_never_a_cloud_command() {
    let build = json!({
        "host": "laptop", "cwd": "/work/app", "argv": ["cargo", "test"]
    });
    let (class, call) = work(classify("host_run", &build, None));
    assert_eq!(class, Class::HostBuild);
    assert_eq!(
        (call.host.as_deref(), call.folder.as_deref()),
        (Some("laptop"), Some("/work/app"))
    );
    for argv in [
        vec!["rm", "-rf", "x"],
        vec!["curl", "https://example.com"],
        vec!["gcloud", "compute", "instances", "list"],
        vec!["git", "push", "--force", "origin", "main"],
    ] {
        let args = json!({"host": "laptop", "cwd": "/work/app", "argv": argv});
        assert_eq!(classify("host_run", &args, None), None, "{argv:?}");
    }
}

#[test]
fn tasks_watches_and_messages_carry_what_the_gate_needs() {
    let (class, call) = work(classify("task_delete", &json!({"id": "HQ-1"}), None));
    assert_eq!(
        (class, call.task.as_deref()),
        (Class::TasksAndWatches, Some("HQ-1"))
    );
    let (_, call) = work(classify(
        "watch_create",
        &json!({"interval_minutes": 10, "prompt": "p", "duration_hours": 2}),
        None,
    ));
    assert_eq!(call.until_secs, Some(7200));
    let (_, call) = work(classify("watch_create", &json!({"prompt": "p"}), None));
    assert_eq!(
        call.until_secs,
        Some(720 * 3600),
        "a watch with no end is a long one"
    );
    let (class, call) = work(classify(
        "harness_session_send",
        &json!({"session_id": "s1"}),
        None,
    ));
    assert_eq!(
        (class, call.recipient.as_deref()),
        (Class::HelperMessages, Some("s1"))
    );
    let (_, call) = work(classify(
        "agent_send_message",
        &json!({"recipient": "pi"}),
        None,
    ));
    assert_eq!(call.recipient.as_deref(), Some("pi"));
}

#[test]
fn a_classified_call_becomes_the_act_the_charter_judges() {
    use hq_core::charter::{Charter, Fields, Scope};
    let c = Charter::from_fields(Fields {
        goal: "g",
        scope: Scope {
            folders: vec!["/work/app".into()],
            repos: vec!["acme/app".into()],
            ..Scope::default()
        },
        ..Fields::default()
    })
    .unwrap();
    let ok = classify(
        "github_write",
        &json!({"repo": "acme/app", "branch": "x"}),
        None,
    )
    .unwrap();
    assert!(c.covers(&ok.act(false), &State::default()).is_covered());
    let elsewhere = classify(
        "github_write",
        &json!({"repo": "acme/other", "branch": "x"}),
        None,
    )
    .unwrap();
    assert!(
        !c.covers(&elsewhere.act(false), &State::default())
            .is_covered()
    );
    let merge = classify("pr_merge", &json!({"action": "merge"}), None).unwrap();
    assert_eq!(merge.class_name(), "floor:merge");
    assert!(matches!(
        c.covers(&merge.act(false), &State::default()),
        hq_core::envelope::Cover::Owner(_)
    ));
    assert_eq!(subject_of(&ok), "acme/app@hq/x");
}

// ---- reading git's own files ----

fn repo_with(dir: &Path, head: &str, url: &str) {
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join(".git/HEAD"), head).unwrap();
    std::fs::write(
        dir.join(".git/config"),
        format!("[core]\n\tbare = false\n[remote \"origin\"]\n\turl = {url}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n[branch \"main\"]\n\tremote = origin\n"),
    )
    .unwrap();
}

#[test]
fn git_facts_come_from_the_files_and_a_detached_head_gives_nothing() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("app");
    repo_with(
        &dir,
        "ref: refs/heads/hq/home-023\n",
        "https://github.com/acme/app.git",
    );
    assert_eq!(
        git_facts(&dir),
        Some(GitFacts {
            repo: "acme/app".into(),
            branch: "hq/home-023".into()
        })
    );
    repo_with(&dir, "3f2a9c0d1e\n", "https://github.com/acme/app.git");
    assert_eq!(git_facts(&dir), None);
    repo_with(&dir, "ref: refs/heads/hq/x\n", "ssh://nowhere");
    assert_eq!(git_facts(&dir), None);
    assert_eq!(git_facts(&t.path().join("none")), None);
}

#[test]
fn a_worktree_reads_its_own_head_and_the_main_repositorys_remote() {
    let t = tempfile::tempdir().unwrap();
    let main = t.path().join("main");
    repo_with(
        &main,
        "ref: refs/heads/main\n",
        "git@github.com:acme/app.git",
    );
    let wt_git = main.join(".git/worktrees/w1");
    std::fs::create_dir_all(&wt_git).unwrap();
    std::fs::write(wt_git.join("HEAD"), "ref: refs/heads/hq/w1\n").unwrap();
    std::fs::write(wt_git.join("commondir"), "../..\n").unwrap();
    let wt = t.path().join("wt");
    std::fs::create_dir_all(&wt).unwrap();
    std::fs::write(wt.join(".git"), format!("gitdir: {}\n", wt_git.display())).unwrap();
    assert_eq!(
        git_facts(&wt),
        Some(GitFacts {
            repo: "acme/app".into(),
            branch: "hq/w1".into()
        })
    );
}

#[test]
fn git_pr_is_judged_by_the_branch_that_is_checked_out_never_by_an_argument() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("app");
    repo_with(
        &dir,
        "ref: refs/heads/main\n",
        "https://github.com/acme/app",
    );
    let cwd = dir.to_string_lossy().to_string();
    let args = json!({"title": "x", "base": "hq/safe", "branch": "hq/safe"});
    let (class, call) = work(classify("git_pr", &args, Some(&cwd)));
    assert_eq!(class, Class::Publish);
    assert_eq!(call.branch.as_deref(), Some("main"));
    assert_eq!(call.repo.as_deref(), Some("acme/app"));
    // No repository facts: nothing to cover it with, so it asks.
    let (_, none) = work(classify("git_pr", &args, Some("/nowhere/at/all")));
    assert_eq!((none.repo, none.branch), (None, None));
}

#[test]
fn git_tools_follow_their_folder_argument_not_the_process_folder() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("app");
    repo_with(
        &dir,
        "ref: refs/heads/hq/home-1\n",
        "https://github.com/acme/app",
    );
    // The gate reads the folder the tool will run in: resolved, so it is the same text.
    let folder = std::fs::canonicalize(&dir)
        .unwrap()
        .to_string_lossy()
        .to_string();
    let args = json!({"title": "x", "message": "m", "folder": folder});
    let (class, call) = work(classify("git_commit", &args, Some("/somewhere/else")));
    assert_eq!(class, Class::WorktreeWork);
    assert_eq!(call.folder.as_deref(), Some(folder.as_str()));
    let (class, call) = work(classify("git_pr", &args, Some("/somewhere/else")));
    assert_eq!(class, Class::Publish);
    assert_eq!(call.folder.as_deref(), Some(folder.as_str()));
    assert_eq!(call.repo.as_deref(), Some("acme/app"));
    assert_eq!(call.branch.as_deref(), Some("hq/home-1"));
    // A link that leaves the charter's folder is judged by where it leads.
    #[cfg(unix)]
    {
        let link = t.path().join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        let (_, via) = work(classify(
            "git_commit",
            &json!({"message": "m", "folder": link.to_string_lossy()}),
            None,
        ));
        assert_eq!(via.folder.as_deref(), Some(folder.as_str()));
    }
    // No folder argument: the session's own folder, as before.
    let (_, own) = work(classify(
        "git_commit",
        &json!({"message": "m"}),
        Some("/work/app"),
    ));
    assert_eq!(own.folder.as_deref(), Some("/work/app"));
}
