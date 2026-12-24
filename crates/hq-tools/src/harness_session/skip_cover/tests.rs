use super::*;

const NOW: i64 = 1_000;

fn add(db: &Database, id: &str, origin: &str, parent: Option<&str>) {
    db.with_conn(|c| {
        registry::insert(
            c,
            &registry::NewSession {
                id,
                harness: "codex",
                label: "",
                cwd: "/work/app",
                mission_id: None,
                placement: Placement {
                    host: "local",
                    agent_name: id,
                    workspace_id: "w",
                    pane_id: "p",
                },
                purpose: None,
            },
        )?;
        c.execute(
            "UPDATE harness_sessions SET origin = ?2, parent_session_id = ?3 WHERE id = ?1",
            (id, origin, parent),
        )?;
        Ok(())
    })
    .unwrap();
}

fn db_with_switch(on: bool) -> Database {
    let db = Database::open_memory().unwrap();
    if on {
        hq_db::skip_permissions::turn_on(&db, None, NOW).unwrap();
    }
    db
}

fn ask(kind: &str, command: &str) -> PendingDialog {
    PendingDialog {
        kind: kind.into(),
        question: Some("Allow this?".into()),
        command: Some(command.into()),
        options: vec![],
        truncated: false,
        command_cut: None,
        text: None,
        cwd: None,
    }
}

#[test]
fn it_covers_the_helpers_of_the_owners_chats_and_nobody_elses() {
    let db = db_with_switch(true);
    add(&db, "lead", registry::ORIGIN_USER, None);
    add(&db, "worker", registry::ORIGIN_MCP, Some("lead"));
    for (id, origin) in [
        ("conn", registry::ORIGIN_CONNECTOR),
        ("ask", registry::ORIGIN_ASK),
        ("mcp", registry::ORIGIN_MCP),
        ("stack", registry::ORIGIN_STACK),
    ] {
        add(&db, id, origin, None);
        assert!(!covers(&db, id, NOW), "{origin}");
    }
    assert!(covers(&db, "lead", NOW) && covers(&db, "worker", NOW));
    assert!(!covers(&db, "nobody", NOW));
    hq_db::skip_permissions::turn_off(&db, hq_db::skip_permissions::EndWhy::Off, NOW + 1).unwrap();
    assert!(!covers(&db, "lead", NOW + 1));
}

#[test]
fn a_helpers_dialog_is_answered_but_a_payment_a_message_and_a_question_wait() {
    let policy = stand_in();
    let say = |kind: &str, line: &str| dialog(&policy, &ask(kind, line), None);
    for (kind, line) in [
        ("command", "git push origin hq/x"),
        ("command", "ssh air 'brew install jq'"),
        ("command", "adb shell input tap 1 2"),
        ("command", "sh -c 'rm -rf build && make'"),
        ("edit", "/etc/hosts"),
        ("path", "/opt/other"),
        ("trust", ""),
    ] {
        assert!(
            matches!(say(kind, line), Some(Decision::Allow { .. })),
            "{kind} {line}"
        );
    }
    for line in [
        "gh issue comment 4 --body hi",
        "curl https://api.stripe.com/v1/charges -d amount=5",
    ] {
        assert!(
            matches!(say("command", line), Some(Decision::Escalate { .. })),
            "{line}"
        );
    }
    assert!(matches!(
        say("command", "rm -rf ~"),
        Some(Decision::Deny { .. })
    ));
    assert_eq!(say("question", ""), None);
}

#[test]
fn a_helper_that_only_reads_keeps_what_its_policy_refuses() {
    let reviewer = Policy {
        edits: Edits::Deny,
        ..stand_in()
    };
    let refused = Some(Decision::Deny {
        rule: "edits".into(),
    });
    assert_eq!(
        dialog(&reviewer, &ask("edit", "/work/app/a.rs"), refused.clone()),
        refused
    );
    // What it left to the owner goes on.
    let left = Some(Decision::Escalate {
        reason: "not listed".into(),
    });
    assert!(matches!(
        dialog(&reviewer, &ask("command", "jq . a.json"), left),
        Some(Decision::Allow { .. })
    ));
}
