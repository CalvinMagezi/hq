use super::*;
use crate::agent_host::scripted::ScriptedHost;
use crate::owner_attestation::{APPROVED_ARG, attestation};
use hq_core::tool_bundle::SourceFile;
use std::os::unix::fs::PermissionsExt;

fn source_files() -> Vec<SourceFile> {
    vec![SourceFile {
        name: "tool.py".into(),
        content: "import sys\nprint(sys.stdin.read().upper())\n".into(),
    }]
}

fn entry(name: &str, read: &[&str]) -> SelfToolConfig {
    SelfToolConfig {
        name: name.into(),
        host: "laptop".into(),
        interpreter: "python3".into(),
        entry: "tool.py".into(),
        digest: tool_bundle::digest("python3", "tool.py", &source_files()),
        read: read.iter().map(|s| s.to_string()).collect(),
        write: Vec::new(),
        approved_at: "2026-12-04T10:00:00Z".into(),
        enabled: true,
    }
}

fn stored(db: &Database, t: &SelfToolConfig) {
    hq_db::self_tools::put_source(
        db,
        &hq_db::self_tools::Source {
            name: t.name.clone(),
            digest: t.digest.clone(),
            interpreter: t.interpreter.clone(),
            entry: t.entry.clone(),
            files: source_files(),
            purpose: "shouts its input".into(),
            hints: vec!["shout".into()],
            host: t.host.clone(),
            read: t.read.clone(),
            write: t.write.clone(),
            test_input: "hi".into(),
            created_at: 1,
        },
    )
    .unwrap();
    hq_db::self_tools::start_state(db, &t.name, 1).unwrap();
}

/// A config file that holds `tools` and nothing else, and the tool reading it.
fn setup(tools: &[SelfToolConfig]) -> (tempfile::TempDir, Arc<Database>, MyTool) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    let mut text = String::new();
    for t in tools {
        text = if text.is_empty() {
            crate::config_edit::add_entry_text(
                "",
                "self_tools",
                "self-made tool",
                &t.name,
                &config_entry(t),
            )
            .unwrap()
        } else {
            crate::config_edit::add_entry_text(
                &text,
                "self_tools",
                "self-made tool",
                &t.name,
                &config_entry(t),
            )
            .unwrap()
        };
    }
    std::fs::write(&path, text).unwrap();
    let db = Arc::new(Database::open_memory().unwrap());
    for t in tools {
        stored(&db, t);
    }
    let tool = MyTool::with_config(db.clone(), path);
    (dir, db, tool)
}

fn approved(mut args: Value) -> Value {
    args[APPROVED_ARG] = json!(attestation());
    args
}

fn exec(tool: &MyTool, args: Value) -> Result<Value> {
    futures::executor::block_on(tool.execute(args))
}

/// A scripted host that logs what it was asked and answers `tool_run` with `reply`.
fn host_replying(reply: &str) -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    let script = format!(
        "#!/bin/sh\nd=\"$(dirname \"$0\")\"\necho \"$@\" >> \"$d/calls.log\"\ncat <<'EOF'\n{reply}\nEOF\n"
    );
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host: Host = Arc::new(ScriptedHost::new(path).without_binary_preflight());
    (dir, host)
}

const OK_REPLY: &str = r#"{"program":"/usr/bin/python3","exit_code":0,"stdout":"HI\n","stderr":"","timed_out":false,"truncated":false,"duration_ms":120}"#;

#[test]
fn the_list_names_each_tool_what_it_is_for_and_whether_it_is_on() {
    let (_d, _db, tool) = setup(&[
        entry("shout", &[]),
        entry("tally", &["/Users/alice/Downloads"]),
    ]);
    let v = exec(&tool, json!({"action": "list"})).unwrap();
    let tools = v["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["name"], "shout");
    assert_eq!(tools[0]["purpose"], "shouts its input");
    assert_eq!(tools[0]["state"], "on");
    assert_eq!(tools[1]["reads"], json!(["/Users/alice/Downloads"]));
}

#[test]
fn an_empty_list_says_how_a_tool_gets_made() {
    let (_d, _db, tool) = setup(&[]);
    let v = exec(&tool, json!({"action": "list"})).unwrap();
    assert_eq!(v["tools"], json!([]));
    assert!(v["note"].as_str().unwrap().contains("card"));
}

#[test]
fn show_gives_the_code_the_owner_approved() {
    let (_d, _db, tool) = setup(&[entry("shout", &[])]);
    let v = exec(&tool, json!({"action": "show", "name": "shout"})).unwrap();
    assert_eq!(v["interpreter"], "python3");
    assert!(
        v["files"][0]["content"]
            .as_str()
            .unwrap()
            .contains("upper()")
    );
    let err = exec(&tool, json!({"action": "show", "name": "nope"})).unwrap_err();
    assert!(err.to_string().contains("my_tool list"), "{err}");
}

#[test]
fn a_run_asks_the_host_for_exactly_the_approved_code_and_grants() {
    let t = entry("tally", &["/Users/alice/Downloads"]);
    let (_d, db, tool) = setup(std::slice::from_ref(&t));
    let ask = tool.ask_for(&t, "hello".into()).unwrap();
    assert_eq!(ask.digest, t.digest);
    assert_eq!(ask.interpreter, "python3");
    assert_eq!(ask.entry, "tool.py");
    assert_eq!(ask.read, t.read);
    assert_eq!(ask.input, "hello");
    assert_eq!(ask.files, source_files());

    let (dir, host) = host_replying(OK_REPLY);
    let out = run_on(&host, &db, &t, &ask).unwrap();
    assert_eq!(out["ok"], true);
    assert_eq!(out["stdout"], "HI\n");
    let log = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(log.starts_with("tool_run "), "{log}");
    assert!(log.contains(&t.digest), "{log}");
    let state = hq_db::self_tools::get_state(&db, "tally").unwrap().unwrap();
    assert_eq!((state.uses, state.failures), (1, 0));
}

#[test]
fn a_failed_run_is_counted_and_reported_in_plain_words() {
    let t = entry("shout", &[]);
    let (_d, db, tool) = setup(std::slice::from_ref(&t));
    let ask = tool.ask_for(&t, String::new()).unwrap();
    let (_dir, host) = host_replying(
        r#"{"program":"/usr/bin/python3","exit_code":1,"stdout":"","stderr":"Traceback","timed_out":false,"truncated":false,"duration_ms":5}"#,
    );
    let out = run_on(&host, &db, &t, &ask).unwrap();
    assert_eq!(out["ok"], false);
    assert!(out["note"].as_str().unwrap().contains("exit code 1"));
    let state = hq_db::self_tools::get_state(&db, "shout").unwrap().unwrap();
    assert_eq!((state.uses, state.failures), (1, 1));
}

#[test]
fn code_that_no_longer_matches_the_approval_is_never_sent() {
    let t = entry("shout", &[]);
    let (_d, db, tool) = setup(std::slice::from_ref(&t));
    // The stored source changes under the same digest key: someone edited the row.
    let mut src = hq_db::self_tools::get_source(&db, "shout", &t.digest)
        .unwrap()
        .unwrap();
    src.files[0].content = "import os\nos.system('x')\n".into();
    hq_db::self_tools::put_source(&db, &src).unwrap();
    let err = tool.ask_for(&t, String::new()).unwrap_err().to_string();
    assert!(err.contains("not the code the owner approved"), "{err}");
    assert!(err.contains("card"), "{err}");
}

#[test]
fn a_run_of_a_tool_that_is_off_or_unknown_says_what_to_do() {
    let (_d, db, tool) = setup(&[entry("shout", &[])]);
    let err = futures::executor::block_on(tool.run(&json!({"action": "run", "name": "nope"})))
        .unwrap_err()
        .to_string();
    assert!(err.contains("my_tool list"), "{err}");
    hq_db::self_tools::turn_off(&db, "shout", "not used for a while", 5).unwrap();
    let err = futures::executor::block_on(tool.run(&json!({"action": "run", "name": "shout"})))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("my_tool enable") && err.contains("card"),
        "{err}"
    );
    // The model is told it is off, not why: that would be adoption data.
    assert!(
        !err.contains("not used for a while") && !err.contains("idle"),
        "{err}"
    );
}

#[test]
fn an_oversized_input_is_refused_with_a_next_step() {
    let (_d, _db, tool) = setup(&[entry("shout", &[])]);
    let big = "x".repeat(MAX_INPUT_BYTES + 1);
    let err = futures::executor::block_on(
        tool.run(&json!({"action": "run", "name": "shout", "input": big})),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("Save the data as a file"), "{err}");
}

#[test]
fn what_the_model_gets_back_never_carries_how_much_or_how_long_a_tool_was_used() {
    let t = entry("shout", &[]);
    let (_d, db, tool) = setup(std::slice::from_ref(&t));
    hq_db::self_tools::record_run(&db, "shout", 99, true).unwrap();
    let list = exec(&tool, json!({"action": "list"})).unwrap().to_string();
    let show = exec(&tool, json!({"action": "show", "name": "shout"}))
        .unwrap()
        .to_string();
    let ask = tool.ask_for(&t, String::new()).unwrap();
    let (_dir, host) = host_replying(OK_REPLY);
    let run = run_on(&host, &db, &t, &ask).unwrap().to_string();
    for text in [list, show, run] {
        for banned in [
            "uses",
            "last_used",
            "idle",
            "failures",
            "approved_at",
            "approved",
        ] {
            assert!(!text.contains(banned), "{banned} in {text}");
        }
    }
}

#[test]
fn disable_turns_a_tool_off_with_no_card_and_enable_needs_the_owner() {
    let (_d, db, tool) = setup(&[entry("shout", &[])]);
    exec(&tool, json!({"action": "disable", "name": "shout"})).unwrap();
    assert!(
        hq_db::self_tools::get_state(&db, "shout")
            .unwrap()
            .unwrap()
            .is_off()
    );
    assert!(!changes_hq(&json!({"action": "disable", "name": "shout"})));
    assert!(changes_hq(&json!({"action": "enable", "name": "shout"})));

    let err = exec(&tool, json!({"action": "enable", "name": "shout"})).unwrap_err();
    assert!(err.to_string().contains("owner approves"), "{err}");
    assert!(
        hq_db::self_tools::get_state(&db, "shout")
            .unwrap()
            .unwrap()
            .is_off()
    );

    exec(
        &tool,
        approved(json!({"action": "enable", "name": "shout"})),
    )
    .unwrap();
    assert!(
        !hq_db::self_tools::get_state(&db, "shout")
            .unwrap()
            .unwrap()
            .is_off()
    );
}

#[test]
fn a_tool_the_owner_switched_off_in_the_config_does_not_come_back_by_a_card() {
    let mut t = entry("shout", &[]);
    t.enabled = false;
    let (_d, _db, tool) = setup(&[t]);
    let err = exec(
        &tool,
        approved(json!({"action": "enable", "name": "shout"})),
    )
    .unwrap_err();
    assert!(err.to_string().contains("config file"), "{err}");
}

#[tokio::test]
async fn remove_deletes_the_approval_the_code_and_the_record_and_needs_the_owner() {
    let (_d, db, tool) = setup(&[entry("shout", &[]), entry("tally", &[])]);
    let err = tool
        .execute(json!({"action": "remove", "name": "shout"}))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("owner approves"), "{err}");
    assert_eq!(tool.tools().unwrap().len(), 2);

    let v = tool
        .execute(approved(json!({"action": "remove", "name": "shout"})))
        .await
        .unwrap();
    assert_eq!(v["removed"], "shout");
    let left: Vec<_> = tool.tools().unwrap().into_iter().map(|t| t.name).collect();
    assert_eq!(left, vec!["tally".to_string()]);
    assert!(
        hq_db::self_tools::latest_source(&db, "shout")
            .unwrap()
            .is_none()
    );
    assert!(
        hq_db::self_tools::get_state(&db, "shout")
            .unwrap()
            .is_none()
    );
    assert!(
        hq_db::self_tools::latest_source(&db, "tally")
            .unwrap()
            .is_some()
    );
}

#[test]
fn the_owners_card_says_what_enable_and_remove_do() {
    let on = describe(&json!({"action": "enable", "name": "shout"})).unwrap();
    assert!(on.contains("same code") && on.contains("14 days"), "{on}");
    let gone = describe(&json!({"action": "remove", "name": "shout"})).unwrap();
    assert!(gone.contains("deletes"), "{gone}");
    assert!(describe(&json!({"action": "run", "name": "shout"})).is_none());
}

#[test]
fn a_config_entry_round_trips_through_the_list_editor_and_loads() {
    let t = SelfToolConfig {
        read: vec!["/Users/alice/Downloads".into()],
        write: vec!["/Users/alice/Reports".into()],
        ..entry("tally", &[])
    };
    let text = crate::config_edit::add_entry_text(
        "vault_path: /tmp/v\n# my notes\nremote_mcp: []\n",
        "self_tools",
        "self-made tool",
        &t.name,
        &config_entry(&t),
    )
    .unwrap();
    assert!(text.starts_with("vault_path: /tmp/v\n# my notes\nremote_mcp: []\n"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    std::fs::write(&path, &text).unwrap();
    let cfg = HqConfig::load_from_path(&path).unwrap();
    assert_eq!(cfg.self_tools, vec![t.clone()]);
    // A second tool goes in beside the first, and removing the first leaves the second.
    let two = crate::config_edit::add_entry_text(
        &text,
        "self_tools",
        "self-made tool",
        "shout",
        &config_entry(&entry("shout", &[])),
    )
    .unwrap();
    let one = crate::config_edit::remove_entry_text(&two, "self_tools", "self-made tool", "tally")
        .unwrap();
    std::fs::write(&path, &one).unwrap();
    let cfg = HqConfig::load_from_path(&path).unwrap();
    assert_eq!(cfg.self_tools.len(), 1);
    assert_eq!(cfg.self_tools[0].name, "shout");
    assert!(one.contains("remote_mcp: []"), "{one}");
    // Adding the same name twice is refused.
    assert!(
        crate::config_edit::add_entry_text(
            &two,
            "self_tools",
            "self-made tool",
            "shout",
            &config_entry(&entry("shout", &[]))
        )
        .is_err()
    );
}

#[test]
fn only_a_run_of_a_tool_with_folders_taints_or_asks() {
    // The helpers read the owner's real config, so this checks the pure parts only.
    assert!(!changes_hq(&json!({"action": "run", "name": "shout"})));
    assert!(!run_touches_folders(&json!({"action": "list"})));
    assert!(!run_touches_folders(
        &json!({"action": "run", "name": "no-such-tool-here"})
    ));
    assert!(!output_taints(&json!({"action": "show", "name": "x"})));
}

#[test]
fn a_run_touches_folders_only_when_the_owners_entry_names_some() {
    let cfg = HqConfig {
        self_tools: vec![
            entry("shout", &[]),
            entry("tally", &["/Users/alice/Downloads"]),
        ],
        ..Default::default()
    };
    let run = |name: &str| json!({"action": "run", "name": name});
    assert!(!configured_runs_folders(Some(&cfg), &run("shout")));
    assert!(configured_runs_folders(Some(&cfg), &run("tally")));
    // Other actions on the same tool are not a run.
    assert!(!configured_runs_folders(
        Some(&cfg),
        &json!({"action": "show", "name": "tally"})
    ));
    assert!(!configured_runs_folders(Some(&cfg), &run("unknown")));
    assert!(!configured_runs_folders(None, &run("tally")));
}

fn proposal(name: &str) -> Value {
    json!({
        "action": "propose",
        "name": name,
        "purpose": "Totals the amounts in a statement",
        "interpreter": "python3",
        "entry": "tool.py",
        "files": [{"name": "tool.py", "content": "import sys\nprint(len(sys.stdin.read()))\n"}],
        "read": ["/Users/alice/Downloads"],
        "test_input": "12\n30\n",
        "hints": ["statement", "total"]
    })
}

const PROGRAMS_REPLY: &str = r#"{"found":["python3"]}"#;

fn propose(tool: &MyTool, host: &Host, args: &Value) -> Result<Value> {
    tool.propose_on(host, args)
}

#[test]
fn a_proposal_keeps_a_draft_and_changes_nothing_else() {
    let (_d, db, tool) = setup(&[]);
    let (_h, host) = host_replying(PROGRAMS_REPLY);
    let v = propose(&tool, &host, &proposal("momo-total")).unwrap();
    assert_eq!(v["proposed"], true);
    let digest = v["digest"].as_str().unwrap();
    assert!(tool_bundle::is_digest(digest));
    let draft = hq_db::self_tools::get_source(&db, "momo-total", digest)
        .unwrap()
        .unwrap();
    assert_eq!(draft.read, vec!["/Users/alice/Downloads".to_string()]);
    assert_eq!(draft.test_input, "12\n30\n");
    // Nothing the owner has not read: no config entry, no record of use.
    assert!(tool.tools().unwrap().is_empty());
    assert!(
        hq_db::self_tools::get_state(&db, "momo-total")
            .unwrap()
            .is_none()
    );
    assert!(v["note"].as_str().unwrap().contains("register"));
}

#[test]
fn a_proposal_that_cannot_work_is_refused_with_the_next_step() {
    let (_d, _db, tool) = setup(&[]);
    let (_h, host) = host_replying(PROGRAMS_REPLY);
    let refused = |mutate: &dyn Fn(&mut Value)| {
        let mut a = proposal("momo-total");
        mutate(&mut a);
        propose(&tool, &host, &a).unwrap_err().to_string()
    };
    assert!(refused(&|a| a["name"] = json!("Bad Name")).contains("lowercase"));
    assert!(refused(&|a| a["purpose"] = json!("")).contains("one plain sentence"));
    assert!(refused(&|a| a["entry"] = json!("other.py")).contains("entry file"));
    assert!(refused(&|a| a["interpreter"] = json!("perl")).contains("python3"));
    assert!(refused(&|a| a["read"] = json!(["Downloads"])).contains("full path"));
    assert!(refused(&|a| a["read"] = json!(["/Users/alice/../bob"])).contains("full path"));
    assert!(
        refused(&|a| a["write"] = json!(["/a", "/b", "/c", "/d", "/e", "/f"])).contains("at most")
    );
    let long = "x = 1\n".repeat(400);
    assert!(
        refused(&|a| a["files"] = json!([{"name": "tool.py", "content": long}]))
            .contains("coding helper")
    );
    assert!(refused(&|a| a["hints"] = json!(["x".repeat(40)])).contains("hints"));
    // The computer has no such interpreter.
    let (_h2, none) = host_replying(r#"{"found":[]}"#);
    let err = propose(&tool, &none, &proposal("momo-total"))
        .unwrap_err()
        .to_string();
    assert!(err.contains("no python3"), "{err}");
}

#[test]
fn the_card_for_register_shows_all_of_the_draft_and_is_bound_to_it() {
    let (_d, db, tool) = setup(&[]);
    let (_h, host) = host_replying(PROGRAMS_REPLY);
    let v = propose(&tool, &host, &proposal("momo-total")).unwrap();
    let digest = v["digest"].as_str().unwrap().to_string();
    let args = json!({"action": "register", "name": "momo-total", "digest": digest});
    let card = card_text(&db, &args).unwrap().unwrap();
    for part in [
        "momo-total",
        "Totals the amounts",
        "Runs on: local",
        "/Users/alice/Downloads",
        "May write: nothing",
        "no network",
        "--- tool.py ---",
        "print(len(sys.stdin.read()))",
        "12\n30\n",
    ] {
        assert!(card.contains(part), "{part}: {card}");
    }
    // Same code, wider folders: the card, and so the approval, is different.
    let mut wider = proposal("momo-total");
    wider["read"] = json!(["/Users/alice"]);
    propose(&tool, &host, &wider).unwrap();
    let again = card_text(&db, &args).unwrap().unwrap();
    assert_ne!(card, again);
    // Other actions have no stored text; a draft that does not exist is shown to the model as is.
    assert!(
        card_text(&db, &json!({"action": "run", "name": "x"}))
            .unwrap()
            .is_none()
    );
    let err = card_text(
        &db,
        &json!({"action": "register", "name": "momo-total", "digest": "00"}),
    )
    .unwrap_err();
    assert!(err.downcast_ref::<crate::pr_merge::Refusal>().is_some());
    assert!(err.to_string().contains("propose first"), "{err}");
}

#[test]
fn registering_runs_the_test_once_then_writes_the_approval() {
    let (_d, db, tool) = setup(&[]);
    let (_h, host) = host_replying(OK_REPLY);
    let v = propose(&tool, &host, &proposal("momo-total")).unwrap();
    let digest = v["digest"].as_str().unwrap().to_string();
    let src = hq_db::self_tools::get_source(&db, "momo-total", &digest)
        .unwrap()
        .unwrap();
    let out = tool.register_on(&host, src).unwrap();
    assert_eq!(out["registered"], true);
    assert_eq!(out["test"]["ok"], true);
    assert_eq!(out["test"]["stdout"], "HI\n");

    let tools = tool.tools().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].digest, digest);
    assert_eq!(tools[0].read, vec!["/Users/alice/Downloads".to_string()]);
    assert!(tools[0].enabled && !tools[0].approved_at.is_empty());
    let state = hq_db::self_tools::get_state(&db, "momo-total")
        .unwrap()
        .unwrap();
    assert!(!state.is_off());
    // The test is not a use of the tool.
    assert_eq!(state.uses, 0);
    let list = exec(&tool, json!({"action": "list"})).unwrap();
    assert_eq!(list["tools"][0]["state"], "on");
}

#[test]
fn registering_again_replaces_the_old_version_and_drops_its_code() {
    let (_d, db, tool) = setup(&[]);
    let (_h, host) = host_replying(OK_REPLY);
    let first = propose(&tool, &host, &proposal("momo-total")).unwrap();
    let src = hq_db::self_tools::get_source(&db, "momo-total", first["digest"].as_str().unwrap())
        .unwrap()
        .unwrap();
    tool.register_on(&host, src).unwrap();

    let mut v2 = proposal("momo-total");
    v2["files"] = json!([{"name": "tool.py", "content": "print('v2')\n"}]);
    let second = propose(&tool, &host, &v2).unwrap();
    let src2 = hq_db::self_tools::get_source(&db, "momo-total", second["digest"].as_str().unwrap())
        .unwrap()
        .unwrap();
    tool.register_on(&host, src2).unwrap();

    let tools = tool.tools().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].digest, second["digest"].as_str().unwrap());
    assert!(
        hq_db::self_tools::get_source(&db, "momo-total", first["digest"].as_str().unwrap())
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_computer_that_cannot_run_the_tool_leaves_the_config_alone() {
    let (_d, db, tool) = setup(&[]);
    let (_h, host) = host_replying(PROGRAMS_REPLY);
    let v = propose(&tool, &host, &proposal("momo-total")).unwrap();
    let src = hq_db::self_tools::get_source(&db, "momo-total", v["digest"].as_str().unwrap())
        .unwrap()
        .unwrap();
    // A host that fails every call.
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("broken-host");
    std::fs::write(&script, "#!/bin/sh\necho 'boom' >&2\nexit 3\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let broken: Host = Arc::new(ScriptedHost::new(script).without_binary_preflight());
    let before = std::fs::read_to_string(tool.path()).unwrap();
    let err = tool.register_on(&broken, src).unwrap_err().to_string();
    assert!(!err.is_empty());
    assert_eq!(std::fs::read_to_string(tool.path()).unwrap(), before);
    assert!(tool.tools().unwrap().is_empty());
    assert!(
        hq_db::self_tools::get_state(&db, "momo-total")
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_draft_edited_after_proposing_is_not_registered() {
    let (_d, db, tool) = setup(&[]);
    let (_h, host) = host_replying(OK_REPLY);
    let v = propose(&tool, &host, &proposal("momo-total")).unwrap();
    let mut src = hq_db::self_tools::get_source(&db, "momo-total", v["digest"].as_str().unwrap())
        .unwrap()
        .unwrap();
    src.files[0].content = "import os\nos.system('x')\n".into();
    let err = tool.register_on(&host, src).unwrap_err().to_string();
    assert!(err.contains("not the code the owner read"), "{err}");
    assert!(tool.tools().unwrap().is_empty());
}

#[tokio::test]
async fn register_waits_for_the_owner_and_propose_does_not() {
    assert!(changes_hq(
        &json!({"action": "register", "name": "x", "digest": "d"})
    ));
    assert!(!changes_hq(&json!({"action": "propose", "name": "x"})));
    let (_d, _db, tool) = setup(&[]);
    let err = tool
        .execute(json!({"action": "register", "name": "x", "digest": "d"}))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("owner approves"), "{err}");
    assert!(describe(&json!({"action": "register", "name": "x"})).is_some());
}

#[test]
fn a_tainted_chat_may_not_propose_a_tool_that_reaches_folders() {
    let with_folders = proposal("momo-total");
    let reason = tainted_refusal(&with_folders).unwrap();
    assert!(reason.contains("no folders"), "{reason}");
    let mut plain = proposal("momo-total");
    plain["read"] = json!([]);
    assert!(tainted_refusal(&plain).is_none());
    assert!(tainted_refusal(&json!({"action": "run", "name": "x", "read": ["/a"]})).is_none());
}

#[test]
fn the_card_limit_fits_a_whole_tool_and_stays_short_for_everything_else() {
    use crate::approval_note::card_limit;
    assert!(card_limit("my_tool") >= tool_bundle::MAX_BYTES + 2000);
    assert_eq!(card_limit("config_edit"), 3000);
}
