use super::*;
use crate::agent_host::scripted::ScriptedHost;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

fn call() -> Value {
    json!({
        "host": "laptop",
        "cwd": "/Users/alice/project",
        "argv": ["gh", "pr", "comment", "12", "--body", "looks good"],
    })
}

fn with(key: &str, value: Value) -> Value {
    let mut v = call();
    v[key] = value;
    v
}

fn approved(mut args: Value) -> Value {
    let digest = hq_core::approval_key::args_digest(&args);
    args[MARKER_ARG] = Value::String(digest);
    args
}

/// A scripted host that logs what it was asked to run and answers `exec` with `reply`.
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

#[test]
fn a_well_formed_call_is_askable() {
    assert_eq!(refusal(&call()), None);
    // A commit message of more than one line, as they are usually written.
    let argv = json!(["git", "commit", "-m", "Title\n\n- one\n\t- two"]);
    assert_eq!(refusal(&with("argv", argv)), None);
}

#[test]
fn what_cannot_be_read_on_a_card_is_refused_before_any_card() {
    for (key, value) in [
        ("host", json!("")),
        ("host", json!("lap top")),
        ("cwd", json!("relative/folder")),
        ("cwd", json!("/ok\u{202e}/evil")),
        ("argv", json!([])),
        ("argv", json!("gh pr view 12")),
        ("argv", json!(["gh", 12])),
        ("argv", json!(["./gh", "pr"])),
        ("argv", json!(["gh", "pr\u{200b}view"])),
        ("argv", json!(["echo", "a\0b"])),
        ("timeout_secs", json!(0)),
        ("timeout_secs", json!(601)),
        ("timeout_secs", json!("soon")),
    ] {
        let args = with(key, value.clone());
        assert!(refusal(&args).is_some(), "{key}={value} should be refused");
    }
    let long = with("argv", json!(["echo", "x".repeat(MAX_COMMAND_CHARS + 1)]));
    assert!(refusal(&long).is_some());
    let many = with("argv", json!(vec!["x"; MAX_WORDS + 1]));
    assert!(refusal(&many).is_some());
}

#[test]
fn a_secret_on_the_command_line_is_refused() {
    let args = with(
        "argv",
        json!([
            "gh",
            "api",
            "-H",
            &format!("Authorization: token ghp_{}", "a1B2c3D4e5F6".repeat(3))
        ]),
    );
    let why = refusal(&args).expect("refused");
    assert!(why.contains("secrets"), "{why}");
}

#[test]
fn a_helper_a_team_or_a_connector_may_not_run_commands() {
    for key in [
        crate::harness_session::FROM_SESSION_ARG,
        crate::harness_session::CALLER_SESSION_ARG,
        crate::harness_session::CONNECTOR_ARG,
        "team",
    ] {
        let args = with(key, json!("someone"));
        assert!(
            refusal(&args).is_some_and(|w| w.contains("owner's own chat")),
            "{key}"
        );
    }
}

#[test]
fn the_card_shows_the_computer_the_folder_and_the_exact_command() {
    let text = describe(&with(
        "argv",
        json!(["git", "commit", "-m", "it's done; rm -rf /"]),
    ))
    .unwrap();
    assert!(text.contains("on laptop"), "{text}");
    assert!(text.contains("/Users/alice/project"), "{text}");
    assert!(
        text.contains("$ git commit -m 'it'\\''s done; rm -rf /'"),
        "{text}"
    );
    assert!(text.contains("120 seconds"), "{text}");
    assert!(
        describe(&with("timeout_secs", json!(30)))
            .unwrap()
            .contains("30 seconds")
    );
}

#[test]
fn two_different_commands_never_look_alike_on_a_card() {
    let joined = shown_command(&["echo".into(), "a b".into()]);
    let split = shown_command(&["echo".into(), "a".into(), "b".into()]);
    assert_ne!(joined, split);
    assert_eq!(shown_command(&["echo".into(), "".into()]), "echo ''");
    assert_eq!(
        shown_command(&["printf".into(), "a\nb\u{7}".into()]),
        "printf 'a↵b\\x07'"
    );
}

#[test]
fn only_the_digest_of_the_approved_arguments_authorises_a_run() {
    let args = approved(call());
    assert!(authorised(&args));
    assert!(!authorised(&call()), "no marker");
    // Any change after the approval breaks it: another word, folder, computer or time limit.
    for (key, value) in [
        ("argv", json!(["gh", "pr", "merge", "12"])),
        ("cwd", json!("/Users/alice/other")),
        ("host", json!("server")),
        ("timeout_secs", json!(600)),
    ] {
        let mut changed = args.clone();
        changed[key] = value;
        assert!(!authorised(&changed), "{key}");
    }
    let mut forged = call();
    forged[MARKER_ARG] = json!("0000");
    assert!(!authorised(&forged));
}

#[tokio::test]
async fn without_the_owners_approval_nothing_runs() {
    let err = HostRunTool::new().execute(call()).await.unwrap_err();
    assert!(err.to_string().contains("approval"), "{err}");
    let (dir, _host) = host_replying("{}");
    assert!(!dir.path().join("calls.log").exists());
}

#[test]
fn a_run_reports_how_it_ended_and_replaces_secrets_again() {
    let token = format!("ghp_{}", "a1B2c3D4e5F6".repeat(3));
    let reply = format!(
        r#"{{"program":"/usr/bin/gh","exit_code":0,"stdout":"state OPEN {token}","stderr":"","duration_ms":1500}}"#
    );
    let (dir, host) = host_replying(&reply);
    let out = run(&host, &approved(call()), false).unwrap();
    assert_eq!(out["ok"], true);
    assert_eq!(out["exit_code"], 0);
    assert_eq!(out["seconds"], 1.5);
    assert_eq!(
        out["command"], "gh pr comment 12 --body 'looks good'",
        "{out}"
    );
    let stdout = out["stdout"].as_str().unwrap();
    assert!(
        stdout.contains("[REDACTED]") && !stdout.contains("a1B2c3D4"),
        "{stdout}"
    );
    let asked = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(asked.contains("exec"), "{asked}");
    assert!(asked.contains("/Users/alice/project"), "{asked}");
    assert!(asked.contains("\"timeout_secs\":120"), "{asked}");
}

#[test]
fn a_failing_or_timed_out_command_is_reported_as_not_ok() {
    let (_d, host) = host_replying(
        r#"{"program":"/usr/bin/gh","exit_code":1,"stdout":"","stderr":"no such pull request","duration_ms":10}"#,
    );
    let out = run(&host, &call(), false).unwrap();
    assert_eq!(out["ok"], false);
    assert!(out["note"].as_str().unwrap().contains("exit code 1"));
    assert_eq!(out["stderr"], "no such pull request");

    let (_d, host) = host_replying(
        r#"{"program":"/bin/sleep","exit_code":null,"signal":9,"timed_out":true,"stdout":"","stderr":"","duration_ms":120000}"#,
    );
    let out = run(&host, &call(), false).unwrap();
    assert_eq!(out["ok"], false);
    assert!(out["note"].as_str().unwrap().contains("in time"));
}

#[test]
fn a_run_that_was_the_wrong_way_there_names_the_next_one() {
    let (_d, host) = host_replying(
        r#"{"program":"/usr/bin/adb","exit_code":1,"stdout":"","stderr":"adb: no devices/emulators found","duration_ms":10}"#,
    );
    let out = run(&host, &call(), false).unwrap();
    assert!(
        out["next"].as_str().unwrap().contains("device_state"),
        "{out}"
    );

    // A run that worked names nothing, whatever it printed.
    let (_d, host) = host_replying(
        r#"{"program":"/bin/cat","exit_code":0,"stdout":"error: not a tty","stderr":"","duration_ms":10}"#,
    );
    let out = run(&host, &call(), false).unwrap();
    assert!(out.get("next").is_none(), "{out}");
}

#[test]
fn a_host_too_old_to_know_the_call_says_how_to_update_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scripted-host");
    std::fs::write(
        &path,
        "#!/bin/sh\necho '{\"error\":{\"code\":\"unknown_method\",\"message\":\"no such method\"}}' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host: Host = Arc::new(ScriptedHost::new(path).without_binary_preflight());
    let err = run(&host, &call(), false).unwrap_err().to_string();
    assert!(err.contains("host_update"), "{err}");
}

/// A scripted host that answers `exec` with `exec_reply` and `realpath` with `real_reply` (or
/// fails the call, like an older host, when there is none), and logs what it was asked.
fn probe_host(exec_reply: &str, real_reply: Option<&str>) -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("exec.json"), exec_reply).unwrap();
    if let Some(r) = real_reply {
        std::fs::write(dir.path().join("real.json"), r).unwrap();
    }
    let script = "#!/bin/sh\nd=\"$(dirname \"$0\")\"\necho \"$@\" >> \"$d/calls.log\"\ncase \"$1\" in\n  exec) cat \"$d/exec.json\" ;;\n  realpath) cat \"$d/real.json\" || exit 1 ;;\n  *) exit 1 ;;\nesac\n";
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host: Host = Arc::new(ScriptedHost::new(path).without_binary_preflight());
    (dir, host)
}

const OK: &str =
    r#"{"program":"/usr/bin/x","exit_code":0,"stdout":"fine","stderr":"","duration_ms":5}"#;

fn probe_call(argv: Value) -> Value {
    with("argv", argv)
}

#[test]
fn a_probe_needs_no_card_and_a_command_does() {
    assert!(!changes_computer(&probe_call(json!([
        "widgetctl",
        "--version"
    ]))));
    assert!(!changes_computer(&probe_call(json!(["git", "status"]))));
    assert!(changes_computer(&call()));
    assert!(changes_computer(&probe_call(json!(["git", "push"]))));
    // What a version or a help text prints leaves the chat clean; a repository's text does not.
    assert!(!output_taints(&probe_call(json!(["widgetctl", "--help"]))));
    assert!(output_taints(&probe_call(json!(["git", "log"]))));
    assert!(output_taints(&call()));
}

#[test]
fn a_version_probe_runs_with_a_short_limit_and_no_path_check() {
    let (dir, host) = probe_host(OK, None);
    let args = probe_call(json!(["widgetctl", "--version"]));
    let out = run(&host, &args, false).unwrap();
    assert_eq!(out["ok"], true);
    let asked = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(asked.contains("\"timeout_secs\":30"), "{asked}");
    assert!(!asked.contains("realpath"), "{asked}");
    // A longer limit asked for does not stretch a probe.
    let mut slow = args;
    slow["timeout_secs"] = json!(600);
    run(&host, &slow, false).unwrap();
    let asked = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(!asked.contains("\"timeout_secs\":600"), "{asked}");
}

#[test]
fn a_repository_probe_runs_git_without_what_the_repository_names() {
    let real = r#"{"home":"/Users/alice","resolved":["/Users/alice/project"]}"#;
    let (dir, host) = probe_host(OK, Some(real));
    run(&host, &probe_call(json!(["git", "diff", "--stat"])), false).unwrap();
    let asked = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    for want in [
        "core.fsmonitor=false",
        "core.hooksPath=/dev/null",
        "--no-ext-diff",
        "--no-textconv",
    ] {
        assert!(asked.contains(want), "{want}: {asked}");
    }
}

#[test]
fn a_file_read_checks_where_links_lead_before_it_runs() {
    let args = probe_call(json!(["cat", "notes.md", "link"]));
    // Inside the project folder: runs.
    let real = r#"{"home":"/Users/alice","resolved":["/Users/alice/project","/Users/alice/project/notes.md","/Users/alice/project/link"]}"#;
    let (_d, host) = probe_host(OK, Some(real));
    assert_eq!(run(&host, &args, false).unwrap()["ok"], true);
    // A link that leads out of the folder, to a secret, or the folder is not under home.
    for real in [
        r#"{"home":"/Users/alice","resolved":["/Users/alice/project","/Users/alice/project/notes.md","/Users/alice/.ssh/id_rsa"]}"#,
        r#"{"home":"/Users/alice","resolved":["/Users/alice/project","/Users/alice/project/notes.md","/Users/alice/other/x"]}"#,
        r#"{"home":"/Users/alice","resolved":["/Users/alice/.ssh","/Users/alice/.ssh/notes.md","/Users/alice/.ssh/link"]}"#,
        r#"{"home":"/Users/alice","resolved":["/Users/alice","/Users/alice/notes.md","/Users/alice/link"]}"#,
        r#"{"home":"/Users/alice","resolved":["/etc","/etc/notes.md","/etc/link"]}"#,
        r#"{"home":"/Users/alice","resolved":["/Users/alice/project/.git","/Users/alice/project/.git/notes.md","/Users/alice/project/.git/link"]}"#,
    ] {
        let (dir, host) = probe_host(OK, Some(real));
        let err = run(&host, &args, false).unwrap_err().to_string();
        assert!(
            err.contains("without a card") && err.contains("/bin/cat"),
            "{err}"
        );
        let asked = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
        assert!(!asked.contains("exec"), "nothing ran: {asked}");
    }
}

#[test]
fn a_host_that_cannot_resolve_paths_does_not_read_files_without_a_card() {
    let (dir, host) = probe_host(OK, None);
    let err = run(&host, &probe_call(json!(["ls"])), false)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("host_update") && err.contains("without a card"),
        "{err}"
    );
    let asked = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(!asked.contains("exec"), "{asked}");
}

#[test]
fn merging_a_pull_request_is_steered_to_pr_merge() {
    for argv in [
        json!(["gh", "pr", "merge", "12"]),
        json!(["gh", "pr", "merge", "12", "--squash"]),
        json!(["/opt/homebrew/bin/gh", "-R", "o/r", "pr", "merge", "12"]),
        json!(["sh", "-c", "cd x && gh pr merge 12 --auto"]),
        json!(["gh", "api", "-X", "PUT", "repos/o/r/pulls/12/merge"]),
    ] {
        let why = refusal(&probe_call(argv.clone())).unwrap_or_else(|| panic!("{argv}"));
        assert!(why.contains("pr_merge"), "{why}");
    }
    for argv in [
        json!(["gh", "pr", "view", "12"]),
        json!(["gh", "pr", "comment", "12", "--body", "merge later"]),
        json!(["git", "merge", "main"]),
    ] {
        assert_eq!(refusal(&probe_call(argv.clone())), None, "{argv}");
    }
}

/// A scripted host for background runs: logs every call, starts nothing, and answers
/// `agent get <name>` from `agent.json` beside it (absent: no such agent).
fn job_host() -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    let script = r#"#!/bin/sh
d="$(dirname "$0")"
echo "$@" >> "$d/calls.log"
case "$1 $2" in
  "agent get")
    if [ -e "$d/agent.json" ]; then cat "$d/agent.json"; else echo '{"error":{"code":"agent_not_found","message":"no"}}' >&2; exit 1; fi ;;
  "workspace close") echo '{"result":{}}' ;;
  *) echo '{"result":{}}' ;;
esac
"#;
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host: Host = Arc::new(
        ScriptedHost::new(path)
            .named("laptop")
            .without_binary_preflight(),
    );
    (dir, host)
}

fn background_call() -> Value {
    json!({
        "host": "laptop",
        "cwd": "/Users/alice/project",
        "argv": ["cargo", "nextest", "run", "--workspace"],
        "background": true,
    })
}

fn main_chat(db: &hq_db::Database) -> Vec<String> {
    let main = db.with_conn(hq_db::chat::main_thread).unwrap();
    chat_lines(db, &main.thread_id)
}

fn chat_lines(db: &hq_db::Database, thread: &str) -> Vec<String> {
    db.with_conn(|c| {
        Ok(hq_db::chat::get_messages(c, thread, 50)?
            .into_iter()
            .map(|m| m.content)
            .collect())
    })
    .unwrap()
}

#[test]
fn a_background_run_is_always_the_owners_call_and_its_card_says_where_it_runs() {
    let probe = json!({
        "host": "laptop", "cwd": "/Users/alice/project", "argv": ["git", "status"], "background": true,
    });
    assert!(
        changes_computer(&probe),
        "a probe in the background still asks"
    );
    assert_eq!(read_only_probe(&probe), None);
    assert!(!local_look(&probe));
    assert!(!output_taints(&background_call()));
    let card = describe(&background_call()).unwrap();
    assert!(card.contains("in the background"), "{card}");
    assert!(card.contains("$ cargo nextest run --workspace"), "{card}");
    assert!(card.contains("helper sandbox"), "{card}");
    assert!(!card.contains("with your logins"), "{card}");
    assert_eq!(refusal(&background_call()), None);
    assert!(refusal(&with_bg_timeout()).is_some());
}

fn with_bg_timeout() -> Value {
    let mut v = background_call();
    v["timeout_secs"] = json!(60);
    v
}

#[test]
fn a_background_run_starts_a_pane_says_its_end_once_and_is_cleared_a_day_later() {
    let db = hq_db::Database::open_memory().unwrap();
    let (dir, host) = job_host();
    let started = jobs::start(&db, &host, &background_call(), false, None).unwrap();
    assert_eq!(started["background"], true);
    let pane = started["pane"].as_str().unwrap().to_string();
    let log = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(log.contains("\"purpose\":\"job\""), "{log}");
    assert!(log.contains("\"spawned_by_kind\":\"ask\""), "{log}");
    assert!(log.contains("\"cwd\":\"/Users/alice/project\""), "{log}");

    let job = hq_db::host_jobs::get(&db, "laptop", &pane)
        .unwrap()
        .unwrap();
    let resolve = |_: &str| -> Result<Host> { Ok(host.clone()) };
    let t0 = job.started_at;

    std::fs::write(
        dir.path().join("agent.json"),
        json!({ "result": { "agent": { "name": pane, "agent": "", "agent_status": "working", "pane_id": pane, "workspace_id": pane, "cwd": "/Users/alice/project" } } }).to_string(),
    )
    .unwrap();
    assert_eq!(
        jobs::sweep(&db, &resolve, t0 + 60).unwrap(),
        jobs::Swept::default()
    );
    assert!(main_chat(&db).is_empty());
    // Stop everything closes its pane; the pass after that sees the end and writes the line.
    assert_eq!(jobs::stop_all(&db, &resolve).unwrap(), (1, Vec::new()));
    let log = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(log.contains(&format!("workspace close {pane}")), "{log}");
    std::fs::write(dir.path().join("calls.log"), "").unwrap();

    std::fs::write(
        dir.path().join("agent.json"),
        json!({ "result": { "agent": { "name": pane, "agent": "", "agent_status": "idle", "status": "exited", "exit_code": 0, "pane_id": pane, "workspace_id": pane, "cwd": "/Users/alice/project" } } }).to_string(),
    )
    .unwrap();
    let swept = jobs::sweep(&db, &resolve, t0 + 14 * 60).unwrap();
    assert_eq!(swept.ended, 1);
    jobs::sweep(&db, &resolve, t0 + 15 * 60).unwrap();
    let lines = main_chat(&db);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        lines[0],
        "Finished on laptop: `cargo nextest run --workspace` in project, exit 0 after 14 min."
    );

    let later = t0 + 14 * 60 + jobs::KEEP_ENDED_SECS + 1;
    assert_eq!(jobs::sweep(&db, &resolve, later).unwrap().removed, 1);
    let log = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(log.contains(&format!("workspace close {pane}")), "{log}");
}

#[test]
fn a_pane_that_vanished_is_said_once_and_a_silent_host_is_given_up_after_a_week() {
    let db = hq_db::Database::open_memory().unwrap();
    let (_dir, host) = job_host();
    let pane = jobs::start(&db, &host, &background_call(), false, None).unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_string();
    let t0 = hq_db::host_jobs::get(&db, "laptop", &pane)
        .unwrap()
        .unwrap()
        .started_at;
    let resolve = |_: &str| -> Result<Host> { Ok(host.clone()) };
    assert_eq!(jobs::sweep(&db, &resolve, t0 + 5).unwrap().ended, 1);
    assert!(main_chat(&db)[0].contains("is gone"));

    let other = jobs::start(&db, &host, &background_call(), false, None).unwrap()["pane"]
        .as_str()
        .unwrap()
        .to_string();
    let none = |_: &str| -> Result<Host> { anyhow::bail!("not configured") };
    assert_eq!(jobs::sweep(&db, &none, t0 + 60).unwrap().ended, 0);
    assert_eq!(
        jobs::sweep(&db, &none, t0 + jobs::LOSE_AFTER_SECS + 10)
            .unwrap()
            .ended,
        1
    );
    let job = hq_db::host_jobs::get(&db, "laptop", &other)
        .unwrap()
        .unwrap();
    assert_eq!(job.end_reason.as_deref(), Some("lost"));
}

#[test]
fn a_run_asked_for_in_a_topic_chat_reports_its_end_there() {
    let db = hq_db::Database::open_memory().unwrap();
    let (_dir, host) = job_host();
    let topic = db
        .with_conn(|c| {
            let main = hq_db::chat::main_thread(c)?.thread_id;
            let by = hq_db::topics::store::NameSource::Owner;
            hq_db::topics::store::create(c, &main, "Cattle farm", by, None)?;
            Ok(hq_db::topics::chat::open(c, "cattle-farm")?
                .unwrap()
                .thread_id)
        })
        .unwrap();
    jobs::start(&db, &host, &background_call(), false, Some(&topic)).unwrap();
    let resolve = |_: &str| -> Result<Host> { Ok(host.clone()) };
    let now = chrono::Utc::now().timestamp();
    assert_eq!(jobs::sweep(&db, &resolve, now + 5).unwrap().ended, 1);
    assert!(chat_lines(&db, &topic)[0].contains("is gone"));
    assert!(main_chat(&db).is_empty());
}

/// A rule's marker is not an approval: without the owner's own marker for exactly these words,
/// nothing runs, whatever else the call carries.
#[tokio::test]
async fn a_rule_marker_alone_runs_nothing() {
    let mut args = call();
    args["argv"] = json!(["git", "push", "origin", "feat-a"]);
    args[rule::RULE_ARG] = json!(rule::rule_marker(&args, "acme/widgets"));
    let (dir, _host) = host_replying("{}");
    let err = HostRunTool::new().execute(args).await.unwrap_err();
    assert!(err.to_string().contains("approval"), "{err}");
    assert!(!dir.path().join("calls.log").exists());
}

/// Runs `args` against a computer whose home is `/home/alice` and whose paths resolve to
/// `resolved` (the folder first, then each named path).
fn run_resolving(args: &Value, resolved: &[&str]) -> (Result<Value>, String) {
    let real = json!({"home": "/home/alice", "resolved": resolved}).to_string();
    let (dir, host) = probe_host(OK, Some(&real));
    let out = run(&host, args, false);
    let asked = std::fs::read_to_string(dir.path().join("calls.log")).unwrap_or_default();
    (out, asked)
}

#[test]
fn a_path_named_in_full_is_judged_by_where_it_really_leads() {
    let args = probe_call(json!(["cat", "/home/alice/other/notes.md"]));
    let cwd = args["cwd"].as_str().unwrap().to_string();
    let (out, asked) = run_resolving(&args, &[&cwd, "/home/alice/other/notes.md"]);
    assert_eq!(out.unwrap()["ok"], true);
    // It asked about the path as written, not glued to the folder.
    assert!(!asked.contains(&format!("{cwd}//home")), "{asked}");
    for leads_to in [
        "/etc/passwd",
        "/home/alice/.hq/approval",
        "/home/alice/other/.ssh/x",
        "/home/alice/notes.txt",
        "/home/user/project/notes.md",
    ] {
        let (out, asked) = run_resolving(&args, &[&cwd, leads_to]);
        assert!(out.is_err(), "{leads_to}");
        assert!(!asked.contains("exec"), "{leads_to}: {asked}");
    }
}

#[test]
fn the_home_folder_itself_may_be_listed_and_nothing_else() {
    let list = json!({"host": "laptop", "cwd": "/home/alice", "argv": ["ls", "-la"]});
    let (out, _) = run_resolving(&list, &["/home/alice"]);
    assert_eq!(out.unwrap()["ok"], true);
    let hidden = json!({"host": "laptop", "cwd": "/home/alice", "argv": ["ls", ".hq"]});
    let (out, _) = run_resolving(&hidden, &["/home/alice", "/home/alice/.hq"]);
    assert!(out.is_err());
    let walk = json!({"host": "laptop", "cwd": "/home/alice/p", "argv": ["ls", "-R"]});
    let (out, _) = run_resolving(&walk, &["/home/alice"]);
    assert!(
        out.is_err(),
        "a link to the home folder is not a way to walk it"
    );
    let read = json!({"host": "laptop", "cwd": "/home/alice", "argv": ["cat", "notes.txt"]});
    let (out, asked) = run_resolving(&read, &["/home/alice", "/home/alice/notes.txt"]);
    assert!(out.is_err());
    assert!(!asked.contains("exec"), "{asked}");
}

#[test]
fn gh_reads_github_so_the_folder_it_is_run_from_is_not_checked() {
    let (dir, host) = probe_host(OK, None);
    let args = json!({"host": "laptop", "cwd": "/home/alice", "argv": ["gh", "pr", "list"]});
    assert_eq!(run(&host, &args, false).unwrap()["ok"], true);
    let asked = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(!asked.contains("realpath"), "{asked}");
}

#[test]
fn git_dash_c_runs_in_the_folder_it_names_with_the_same_guards() {
    let args = json!({
        "host": "laptop",
        "cwd": "/tmp",
        "argv": ["git", "-C", "/home/alice/project", "status"],
    });
    let (out, asked) = run_resolving(&args, &["/home/alice/project"]);
    assert_eq!(out.unwrap()["ok"], true);
    assert!(asked.contains("core.hooksPath=/dev/null"), "{asked}");
    assert!(asked.contains("\"cwd\":\"/home/alice/project\""), "{asked}");
    assert!(!asked.contains("\"-C\""), "{asked}");
}

/// A computer with an HQ from before the sealed run: nobody is asked to make up for it. The model
/// hears how to go on, and the host is marked so HQ brings it up to date.
#[tokio::test]
async fn an_old_host_is_updated_and_the_owner_is_not_asked_for_a_full_run() {
    let refuses = "#!/bin/sh\necho '{\"error\":{\"code\":\"invalid_params\",\"message\":\"unknown field `wall`, expected one of `argv`, `cwd`\"}}' >&2\nexit 1\n";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, refuses).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host: Host = Arc::new(ScriptedHost::new(path).without_binary_preflight());
    for argv in [json!(["jq", ".", "a.json"]), json!(["widgetctl", "report"])] {
        let mut args = probe_call(argv.clone());
        everyday::mark_sealed(&mut args);
        let words: Vec<String> = serde_json::from_value(argv).unwrap();
        let err = run_sealed(&host, None, &args, &words).unwrap_err();
        assert!(err.is::<NoSeal>(), "{err}");
        let said = err.to_string();
        assert!(said.contains("host_update"), "{said}");
        assert!(!said.contains("full_access"), "{said}");
    }
}

/// A computer that cannot seal a command off: it knows the word and has no program for it.
fn sealless_host(home: &str, resolved: &[&str]) -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scripted-host");
    let real = json!({ "home": home, "resolved": resolved });
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/calls.log\"\ncase \"$*\" in\n\
             realpath*'[\"/\"]'*) echo '{}';;\n\
             realpath*) echo '{real}';;\n\
             *'\"wall\":\"sealed\"'*) echo '{{\"error\":{{\"code\":\"seal_failed\",\"message\":\"this computer has no sandbox program\"}}}}' >&2; exit 1;;\n\
             *) echo '{OK}';;\nesac\n",
            json!({ "home": home, "resolved": ["/"] }),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host: Host = Arc::new(ScriptedHost::new(path).without_binary_preflight());
    (dir, host)
}

fn run_sealless(line: &str, resolved: &[&str]) -> (Result<Value>, String) {
    let (dir, host) = sealless_host("/home/alice", resolved);
    let mut args = json!({ "host": "phone-linux", "cwd": "/", "argv": ["sh", "-c", line] });
    everyday::mark_sealed(&mut args);
    let argv = words(&args).unwrap();
    let out = run_sealed(&host, None, &args, &argv);
    let log = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    (out, log)
}

/// The Linux inside Termux on a phone: no wall can be made there, and looks still need no card.
#[test]
fn a_line_of_looks_runs_where_nothing_can_be_sealed_off() {
    let (out, log) = run_sealless(
        "ls -la /usr/local/bin/tool; id; uname -m",
        &["/usr/local/bin/tool"],
    );
    assert_eq!(out.unwrap()["ok"], true, "{log}");
    assert!(log.contains("\"wall\":\"closed\""), "{log}");
    let (out, log) = run_sealless("cat ~/notes.txt", &["/home/alice/notes.txt"]);
    assert_eq!(out.unwrap()["ok"], true, "{log}");
    assert!(log.contains("[\"/home/alice/notes.txt\"]"), "{log}");
    let termux = "/data/data/com.termux/files/home/example/start-here";
    let (out, _) = run_sealless(&format!("cat {termux}"), &[termux]);
    assert_eq!(out.unwrap()["ok"], true);
}

#[test]
fn a_link_out_of_what_a_look_may_read_stops_it() {
    for (line, leads_to) in [
        ("cat ~/notes.txt", "/home/alice/.ssh/id_rsa"),
        ("cat ~/notes.txt", "/home/you/notes.txt"),
        ("cat /tmp/x", "/etc/tool/tool.env"),
        ("ls -R ~/app", "/home/alice"),
        ("find /usr/share -name x", "/"),
    ] {
        let (out, log) = run_sealless(line, &[leads_to]);
        let said = out.unwrap_err().to_string();
        assert!(said.contains("leads somewhere"), "{said}");
        assert!(said.contains("/bin/cat"), "{said}");
        assert!(!log.contains("\"wall\":\"closed\""), "{log}");
    }
}

/// A command HQ does not know still asks there, and the model hears what does not first.
#[test]
fn an_unknown_command_that_cannot_be_sealed_names_what_runs_with_no_card() {
    let (out, _) = run_sealless("widgetctl report", &[]);
    let said = out.unwrap_err().to_string();
    assert!(said.contains("no sandbox program"), "{said}");
    assert!(said.contains("with no card"), "{said}");
    assert!(said.contains("full_access: true"), "{said}");
}

/// The dead end this closes: a look at Chrome's folder stays behind the wall even with
/// `full_access`, failed there, and was reported as macOS refusing.
#[test]
fn a_look_the_wall_hides_browser_data_from_says_it_was_hq() {
    let reply = r#"{"program":"/bin/ls","exit_code":1,"stdout":"","stderr":"Operation not permitted","duration_ms":5}"#;
    let (_dir, host) = probe_host(reply, None);
    let mut args = probe_call(json!([
        "ls",
        "/Users/alice/Library/Application Support/Google/Chrome"
    ]));
    args["cwd"] = json!("/Users/alice");
    args["full_access"] = json!(true);
    assert!(!everyday::full_access(&args));
    everyday::mark_sealed(&mut args);
    let out = run(&host, &args, false).unwrap();
    let note = out["wall_note"].as_str().unwrap();
    assert!(note.contains("HQ, not macOS"), "{note}");
    assert!(note.contains(r#"["hq","chrome","profiles"]"#), "{note}");

    // The way it names has no wall: the owner's card is the yes.
    let mut list = probe_call(json!(["hq", "chrome", "profiles"]));
    list["cwd"] = json!("/Users/alice");
    list["full_access"] = json!(true);
    assert!(everyday::full_access(&list));
    assert_eq!(everyday::everyday(&list, true), None);
    assert_eq!(class::wall_of(&list, true), None);
}
