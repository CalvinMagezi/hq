use super::*;
use serde_json::json;

fn db() -> Arc<Database> {
    Arc::new(Database::open_memory().unwrap())
}

const CHAT: &str = "web:t1";

fn card(db: &Database, scope: &str, now: i64) -> CardRow {
    job_cards::create(
        db,
        scope,
        ("/work/app", "laptop", "acme/app", "hq/build"),
        (3600, 2),
        now,
    )
    .unwrap()
}

/// A spawn as the runtime hands it to the tool: the chat is the approval layer's word.
fn spawn(cwd: &str, scope: Option<&str>) -> Value {
    let mut args = json!({ "harness": "claude-code", "cwd": cwd, "job_card": true });
    if let Some(scope) = scope {
        args[SCOPE_ARG] = json!(scope);
    }
    args
}

fn session_row(db: &Database, id: &str, status: &str) {
    db.with_conn(|c| {
        registry::insert(
            c,
            &registry::NewSession {
                id,
                harness: "claude-code",
                label: "w",
                cwd: "/tmp",
                mission_id: None,
                placement: registry::Placement {
                    host: "nowhere",
                    agent_name: id,
                    workspace_id: "w",
                    pane_id: "p",
                },
                purpose: None,
            },
        )?;
        c.execute(
            "UPDATE harness_sessions SET status = ?2 WHERE id = ?1",
            rusqlite::params![id, status],
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_start_needs_the_chats_own_card_in_its_folder_on_its_computer() {
    let db = db();
    let now = 1000;
    assert!(
        admit(&db, &spawn("/work/app", Some(CHAT)), now).is_err(),
        "no card yet"
    );
    let c = card(&db, CHAT, now);
    let (row, branch) = admit(&db, &spawn("/work/app/sub", Some(CHAT)), now + 1).unwrap();
    assert_eq!(
        (row.id.as_str(), branch.as_str()),
        (c.id.as_str(), "hq/build")
    );
    assert!(
        admit(&db, &spawn("/work/other", Some(CHAT)), now + 1).is_err(),
        "outside the folder"
    );
    assert!(
        admit(&db, &spawn("/work/app", Some("web:t2")), now + 1).is_err(),
        "another chat"
    );
    assert!(
        admit(&db, &spawn("/work/app", None), now + 1).is_err(),
        "no chat"
    );
    assert!(
        admit(&db, &spawn("/work/app", Some("web:new")), now + 1).is_err(),
        "no thread yet"
    );
    assert!(
        admit(&db, &spawn("/work/app", Some(CHAT)), now + 3600).is_err(),
        "time is up"
    );
    let mut elsewhere = spawn("/work/app", Some(CHAT));
    elsewhere["host"] = json!("desktop");
    assert!(admit(&db, &elsewhere, now + 1).is_err(), "another computer");
    let mut named = spawn("/work/app", Some(CHAT));
    named["host"] = json!("laptop");
    assert!(admit(&db, &named, now + 1).is_ok());
}

/// Finding 1: the model cannot name another chat, and a turn's own session id is no chat at all.
#[test]
fn the_chat_is_the_runtimes_scope_and_nothing_the_model_or_the_turn_sends() {
    let db = db();
    card(&db, CHAT, 1000);
    let mut args = spawn("/work/app", None);
    args["scope"] = json!(CHAT);
    args["_hq_native_session"] = json!(CHAT);
    args["session"] = json!(CHAT);
    assert!(admit(&db, &args, 1001).is_err());
}

#[test]
fn a_helper_a_connector_or_a_wider_sandbox_never_gets_the_card() {
    let db = db();
    card(&db, CHAT, 1000);
    for extra in [
        json!({ "from_session": "h1" }),
        json!({ "_hq_connector": "c" }),
        json!({ "sandbox": "off" }),
        json!({ "sandbox": "none" }),
        json!({ "policy": "none" }),
    ] {
        let mut args = spawn("/work/app", Some(CHAT));
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(admit(&db, &args, 1001).is_err(), "{extra}");
    }
}

#[tokio::test]
async fn a_started_helper_is_held_strict_and_a_failed_start_gives_its_slot_back() {
    let db = db();
    let c = card(&db, CHAT, 1000);
    let now = chrono::Utc::now().timestamp();
    assert!(
        reserve(&db, "plain", now).unwrap().is_none(),
        "not under a card"
    );
    assert!(!is_job_session(&db, "plain"));
    let under = |id: String, session: &'static str| {
        let db = db.clone();
        async move { scoped(id, async { reserve(&db, session, 1001) }).await }
    };
    // A launch that failed, and a lane-fallback retry after it: neither uses a slot.
    for session in ["fail-1", "fail-2", "fail-3"] {
        let slot = under(c.id.clone(), session).await.unwrap().unwrap();
        drop(slot);
        assert!(!is_job_session(&db, session));
    }
    assert_eq!(job_cards::helpers_started(&db, &c.id).unwrap(), 0);
    // Two real starts fill the card; the cap holds, and a failed one frees nothing it did not take.
    for session in ["h0", "h1"] {
        under(c.id.clone(), session).await.unwrap().unwrap().keep();
    }
    assert!(is_job_session(&db, "h0"));
    let strict = db
        .with_conn(|c| hq_db::session_policies::is_held_strict(c, "h1"))
        .unwrap();
    assert!(strict, "held to the strict sandbox for every later launch");
    assert!(under(c.id.clone(), "h2").await.is_err(), "the cap holds");
    assert!(!is_job_session(&db, "h2"));
    assert_eq!(job_cards::helpers_started(&db, &c.id).unwrap(), 2);
}

#[tokio::test]
async fn a_slot_taken_while_a_start_is_under_way_counts_against_the_cap() {
    let db = db();
    let c = card(&db, CHAT, 1000);
    let first = scoped(c.id.clone(), async { reserve(&db, "a", 1001) })
        .await
        .unwrap()
        .unwrap();
    let second = scoped(c.id.clone(), async { reserve(&db, "b", 1001) })
        .await
        .unwrap()
        .unwrap();
    assert!(
        scoped(c.id.clone(), async { reserve(&db, "c", 1001) })
            .await
            .is_err(),
        "two starts under way fill a card of two"
    );
    drop(first);
    scoped(c.id.clone(), async { reserve(&db, "c", 1002) })
        .await
        .unwrap()
        .unwrap()
        .keep();
    second.keep();
}

#[test]
fn the_card_allows_its_one_repository_branch_and_computer_to_publish_and_nothing_else() {
    let db = db();
    let c = card(&db, CHAT, 1000);
    assert!(job_cards::link_session(&db, &c, "h1", 1001).unwrap());
    let ok = |host: &str, repo: &str, branch: &str| {
        allows_publish(&db, "h1", (host, repo, branch), 1002)
    };
    assert!(ok("laptop", "acme/app", "hq/build"));
    assert!(!ok("laptop", "acme/app", "main"));
    assert!(!ok("laptop", "acme/app", "hq/other"));
    assert!(!ok("laptop", "evil/app", "hq/build"));
    assert!(!ok("desktop", "acme/app", "hq/build"), "another computer");
    assert!(!allows_publish(
        &db,
        "unrelated",
        ("laptop", "acme/app", "hq/build"),
        1002
    ));
    assert!(
        !allows_publish(&db, "h1", ("laptop", "acme/app", "hq/build"), 1000 + 3600),
        "time is up"
    );
}

/// Finding 3: the card is over before any helper is stopped, so a helper that cannot be stopped
/// has nothing pre-approved, and `end` says so.
#[test]
fn ending_ends_the_card_first_and_reports_a_helper_it_could_not_stop() {
    let db = db();
    let c = card(&db, CHAT, 1000);
    session_row(&db, "h1", registry::STATUS_RUNNING);
    assert!(job_cards::link_session(&db, &c, "h1", 1001).unwrap());
    job_cards::confirm_session(&db, "h1").unwrap();
    let now = chrono::Utc::now().timestamp();
    let swept = end_for_scope(&db, CHAT, now)
        .unwrap()
        .expect("a card was in force");
    assert_eq!(swept.cards, 1);
    assert_eq!(
        swept.not_stopped.len(),
        1,
        "no computer answers for `nowhere`: {swept:?}"
    );
    assert_eq!(swept.not_stopped[0].0, "h1");
    assert!(
        job_cards::active_for_scope(&db, CHAT, now)
            .unwrap()
            .is_none()
    );
    assert!(!allows_publish(
        &db,
        "h1",
        ("laptop", "acme/app", "hq/build"),
        now
    ));
    assert!(
        end_for_scope(&db, CHAT, now).unwrap().is_none(),
        "a second end finds nothing"
    );
}

#[test]
fn an_expired_card_admits_and_pre_approves_nothing_before_the_sweep_runs() {
    let db = db();
    let c = card(&db, CHAT, 1000);
    assert!(job_cards::link_session(&db, &c, "h1", 1001).unwrap());
    let late = 1000 + 3600;
    assert!(admit(&db, &spawn("/work/app", Some(CHAT)), late).is_err());
    assert!(!allows_publish(
        &db,
        "h1",
        ("laptop", "acme/app", "hq/build"),
        late
    ));
    // The sweep ends it, and keeps trying a helper that would not stop.
    session_row(&db, "h1", registry::STATUS_RUNNING);
    job_cards::confirm_session(&db, "h1").unwrap();
    let first = sweep(&db, late);
    assert_eq!(first.cards, 1);
    assert_eq!(first.not_stopped.len(), 1);
    let again = sweep(&db, late + 60);
    assert_eq!(again.cards, 0);
    assert_eq!(again.not_stopped.len(), 1, "tried again on the next sweep");
}

#[test]
fn the_registries_are_package_hosts_on_443_only() {
    let r = registries();
    assert!(r.iter().any(|(h, _)| h == "registry.npmjs.org"));
    assert!(r.iter().all(|(_, p)| *p == 443));
    assert!(!r.iter().any(|(h, _)| h.contains("github")), "no code host");
}

/// Finding 4: a host that cannot leave the ignored files out refuses, and never copies them.
#[test]
fn a_host_that_cannot_make_a_sealed_worktree_refuses_the_request() {
    use crate::agent_host::scripted::ScriptedHost;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, "#!/bin/sh\nexit 1\n").unwrap();
    let host = ScriptedHost::new(path).without_binary_preflight();
    let base = crate::agent_host::WorktreeBase::Branch {
        name: "hq/build".into(),
        from: None,
    };
    use crate::agent_host::HostBackend;
    let err = host.worktree_add_with("/work/app", "hs-1", &base, false);
    assert!(err.is_err_and(|e| e.to_string().contains("without copying")));
}
