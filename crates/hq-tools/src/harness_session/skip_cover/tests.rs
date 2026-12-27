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

#[test]
fn an_opened_computer_covers_only_the_owners_own_helpers_on_it() {
    let db = db_with_switch(false);
    add(&db, "lead", registry::ORIGIN_USER, None);
    add(&db, "conn", registry::ORIGIN_CONNECTOR, None);
    db.with_conn(|c| Ok(c.execute("UPDATE harness_sessions SET host = 'box'", [])?))
        .unwrap();
    let cfg = AgentHostConfig {
        open_hosts: vec!["box".into()],
        ..Default::default()
    };
    assert!(on_opened_computer(&db, "lead", &cfg));
    assert!(!on_opened_computer(&db, "conn", &cfg));
    assert!(!on_opened_computer(&db, "nobody", &cfg));
    assert!(!on_opened_computer(
        &db,
        "lead",
        &AgentHostConfig::default()
    ));
}

#[test]
fn on_an_opened_computer_setting_up_goes_on_and_what_cannot_be_undone_waits() {
    let left = || Some(Decision::Escalate { reason: "x".into() });
    let said = |command: &str, was| opened_dialog(&ask("command", command), was);
    for command in [
        "apt-get install -y ripgrep",
        "npm i -g opencode-ai",
        "bash setup.sh",
    ] {
        assert!(
            matches!(said(command, left()), Some(Decision::Allow { .. })),
            "{command}"
        );
    }
    for command in [
        "rm -rf /etc/apt",
        "git push --force origin main",
        "cat ~/.hq/phone/pin",
        "adb shell input tap 1 2",
    ] {
        assert!(
            matches!(said(command, left()), Some(Decision::Escalate { .. })),
            "{command}"
        );
    }
    // What the policy already decided stands, except a tap on the phone.
    let yes = Some(Decision::Allow {
        rule: "folder".into(),
    });
    assert_eq!(said("rm -rf target", yes.clone()), yes);
    assert!(matches!(
        said("adb shell input tap 1 2", yes),
        Some(Decision::Escalate { .. })
    ));
    let no = Some(Decision::Deny {
        rule: "never".into(),
    });
    assert_eq!(said("ls", no.clone()), no);
    // A question is still the owner's.
    assert_eq!(
        opened_dialog(&ask("question", "which one?"), left()),
        left()
    );
}
