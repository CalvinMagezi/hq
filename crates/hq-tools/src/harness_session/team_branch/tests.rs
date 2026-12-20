use super::*;
use crate::harness_session::tests::fake_host;
use hq_db::harness_sessions_registry::{NewSession, Placement};
use hq_db::session_checkouts::NewCheckout;

const INTEGRATION: &str = r#"{"id":"x","result":{"path":"/h/HQ/worktrees/app/team-t1","repo":"/t","branch":"hq/team-t1","head":"aaa","created":false}}"#;

fn status(changed: usize, ahead: u32) -> String {
    format!(
        r#"{{"id":"x","result":{{"branch":"hq/a","head":"bbb","changed":{changed},"ahead":{ahead},"behind":0}}}}"#
    )
}

fn outcome(body: &str) -> String {
    format!(r#"{{"id":"x","result":{body}}}"#)
}

/// A root, a member on branch `hq/a` in a worktree, and a team that folds into `hq/team-t1`.
fn team() -> (Arc<Database>, HarnessSessionRow) {
    let db = Arc::new(Database::open_memory().unwrap());
    let member = db
        .with_conn(|c| {
            for id in ["hs-root", "hs-member"] {
                registry::insert(
                    c,
                    &NewSession {
                        id,
                        harness: "claude-code",
                        label: id,
                        cwd: "/t",
                        mission_id: None,
                        placement: Placement {
                            host: "local",
                            agent_name: id,
                            workspace_id: "w1",
                            pane_id: "w1:p1",
                        },
                        purpose: Some("code"),
                    },
                )?;
            }
            let team = teams::ensure_for_root(c, "hs-root", 1)?;
            teams::assign_session(c, "hs-member", &team)?;
            teams::set_integration_branch(c, &team, "hq/team-t1")?;
            c.execute("UPDATE teams SET id = 'team-t1'", [])?;
            c.execute("UPDATE harness_sessions SET team_id = 'team-t1'", [])?;
            session_checkouts::record(
                c,
                &NewCheckout {
                    session_id: "hs-member",
                    folder: "/t",
                    worktree: Some("/h/HQ/worktrees/app/hs-member"),
                    repo: Some("/t"),
                    branch: Some("hq/a"),
                    detached: None,
                    owns: &[],
                    head: None,
                },
            )?;
            Ok(registry::get(c, "hs-member")?.unwrap())
        })
        .unwrap();
    (db, member)
}

fn fold(replies: &[(&str, String, Option<&str>)]) -> (Fold, Arc<Database>) {
    let (db, member) = team();
    let (_dir, host) = fake_host(replies);
    let result = fold_member_on(&db, &host, &member, "team-t1", "hq/team-t1");
    (result, db)
}

fn events(db: &Database, kind: &str) -> i64 {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM harness_session_events WHERE session_id = 'hs-member' AND kind = ?1",
            [kind],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

#[test]
fn finished_work_is_folded_in_and_the_report_says_where() {
    let merged =
        outcome(r#"{"result":"merged","commit":"0123456789abcdef","files":3,"commits":2}"#);
    let (result, db) = fold(&[
        ("worktree status", status(0, 2), None),
        ("worktree add", INTEGRATION.into(), None),
        ("worktree integrate", merged, None),
    ]);
    let Fold::Folded { line, detail } = result else {
        panic!("{result:?}");
    };
    assert!(
        line.contains("Folded into hq/team-t1 as 0123456789 (2 commit(s), 3 file(s))"),
        "{line}"
    );
    assert_eq!(detail["integration"]["result"], "merged");
    assert_eq!(events(&db, "integrated"), 1);
}

#[test]
fn a_conflict_holds_the_report_and_names_the_files_and_the_way_out() {
    let (result, db) = fold(&[
        ("worktree status", status(0, 1), None),
        ("worktree add", INTEGRATION.into(), None),
        (
            "worktree integrate",
            outcome(r#"{"result":"conflict","files":["src/lib.rs","src/b.rs"]}"#),
            None,
        ),
    ]);
    let Fold::Held(answer) = result else {
        panic!("{result:?}");
    };
    assert_eq!(answer["recorded"], "not_done");
    assert_eq!(answer["conflicting_files"][0], "src/lib.rs");
    let next = answer["next"].as_str().unwrap();
    assert!(
        next.contains("git rebase hq/team-t1") && next.contains("report_done again"),
        "{next}"
    );
    assert_eq!(events(&db, "integration_conflict"), 1);
}

#[test]
fn uncommitted_work_holds_the_report_and_nothing_is_asked_of_the_host_beyond_a_look() {
    let (db, member) = team();
    let (dir, host) = fake_host(&[("worktree status", status(3, 1), None)]);
    let Fold::Held(answer) = fold_member_on(&db, &host, &member, "team-t1", "hq/team-t1") else {
        panic!("a dirty worktree is not folded");
    };
    assert!(answer["why"].as_str().unwrap().contains("3 path(s)"));
    let calls = crate::harness_session::tests::calls(&dir);
    assert!(
        !calls.contains("integrate") && !calls.contains("worktree add"),
        "{calls}"
    );
}

#[test]
fn a_member_with_no_commits_of_its_own_has_nothing_to_fold() {
    let (result, _db) = fold(&[("worktree status", status(0, 0), None)]);
    assert!(
        matches!(result, Fold::Folded { ref line, .. } if line.contains("No commits")),
        "{result:?}"
    );
}

#[test]
fn a_host_that_cannot_fold_does_not_strand_the_member() {
    let refused = r#"{"error":{"code":"unknown_method","message":"no such method"},"id":"x"}"#;
    let (result, db) = fold(&[
        ("worktree status", status(0, 1), None),
        ("worktree add", INTEGRATION.into(), None),
        ("worktree integrate", refused.into(), None),
    ]);
    let Fold::Folded { line, detail } = result else {
        panic!("{result:?}");
    };
    assert!(line.starts_with("NOT folded into hq/team-t1"), "{line}");
    assert_eq!(detail["integration"]["result"], "not_folded");
    assert_eq!(events(&db, "integration_skipped"), 1);
}

#[test]
fn only_members_of_a_team_that_folds_are_touched() {
    let (db, member) = team();
    let (_dir, host) = fake_host(&[]);
    // The root leads; it publishes, it is not folded.
    let root = db
        .with_conn(|c| Ok(registry::get(c, "hs-root")?.unwrap()))
        .unwrap();
    assert!(integrating_team(&db, &root.id).is_none());
    assert!(integrating_team(&db, &member.id).is_some());
    // No branch of its own: nothing to fold, and the host is never asked.
    db.with_conn(|c| Ok(c.execute("DELETE FROM session_checkouts", [])?))
        .unwrap();
    assert_eq!(
        fold_member_on(&db, &host, &member, "team-t1", "hq/team-t1"),
        Fold::NotApplicable
    );
}

#[test]
fn members_start_from_the_integration_branch_and_a_detached_checkout_is_refused() {
    let from = |b: WorktreeBase| match b {
        WorktreeBase::Branch { name, from } => (name, from),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        from(member_base("hq/team-t1", None, "hq/fr-3".into()).unwrap()),
        ("hq/fr-3".into(), Some("hq/team-t1".into()))
    );
    assert_eq!(
        from(
            member_base(
                "hq/team-t1",
                Some(WorktreeBase::Branch {
                    name: "hq/mine".into(),
                    from: Some("main".into())
                }),
                "hq/fr-3".into()
            )
            .unwrap()
        ),
        ("hq/mine".into(), Some("hq/team-t1".into()))
    );
    assert!(
        member_base(
            "hq/team-t1",
            Some(WorktreeBase::Detached("abc".into())),
            "x".into()
        )
        .is_err()
    );
}

#[test]
fn a_member_cannot_publish_a_branch_of_its_own_and_only_the_lead_publishes_the_team() {
    let (db, member) = team();
    let err = refuse_member_publish(&db, &member.id)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("hq/team-t1") && err.contains("lead publishes"),
        "{err}"
    );
    assert!(refuse_member_publish(&db, "hs-root").is_ok());

    let (row, team_id, branch) = lead_of(&db, "hs-root").unwrap();
    assert_eq!(
        (team_id.as_str(), branch.as_str()),
        ("team-t1", "hq/team-t1")
    );
    assert!(row.id == "hs-root");
    let err = lead_of(&db, "hs-member").unwrap_err().to_string();
    assert!(err.contains("only the lead"), "{err}");

    let (_dir, host) = fake_host(&[("worktree add", INTEGRATION.into(), None)]);
    let t = target(&row, &team_id, &branch, &host).unwrap();
    assert_eq!(
        (t.path.as_str(), t.branch.as_str(), t.host.as_str()),
        ("/h/HQ/worktrees/app/team-t1", "hq/team-t1", "local")
    );
}

#[test]
fn preparing_names_the_branch_once_and_asks_the_host_for_its_worktree() {
    let db = Arc::new(Database::open_memory().unwrap());
    db.with_conn(|c| {
        registry::insert(
            c,
            &NewSession {
                id: "hs-root",
                harness: "claude-code",
                label: "",
                cwd: "/t",
                mission_id: None,
                placement: Placement {
                    host: "local",
                    agent_name: "hs-root",
                    workspace_id: "w",
                    pane_id: "w:p",
                },
                purpose: None,
            },
        )?;
        teams::ensure_for_root(c, "hs-root", 1)?;
        Ok(())
    })
    .unwrap();
    let team_id = db
        .with_conn(|c| Ok(teams::of_session(c, "hs-root")?.unwrap()))
        .unwrap();
    let (dir, host) = fake_host(&[("worktree add", INTEGRATION.into(), None)]);
    let branch = prepare(&db, &host, &team_id, "/t").unwrap();
    assert_eq!(branch, format!("hq/{team_id}"));
    let calls = crate::harness_session::tests::calls(&dir);
    assert!(
        calls.contains(&format!("--session {team_id}"))
            && calls.contains(&format!("--branch {branch}")),
        "{calls}"
    );
    assert_eq!(prepare(&db, &host, &team_id, "/t").unwrap(), branch);
}
