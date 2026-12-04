use super::*;
use crate::agent_host::scripted::ScriptedHost;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

fn call() -> Value {
    json!({
        "host": "laptop",
        "cwd": "/Users/owner/project",
        "argv": ["gh", "pr", "view", "12", "--json", "state"],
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
    assert!(text.contains("/Users/owner/project"), "{text}");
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
        "printf 'a\\nb\\x07'"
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
        ("cwd", json!("/Users/owner/other")),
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
    let out = run(&host, &approved(call())).unwrap();
    assert_eq!(out["ok"], true);
    assert_eq!(out["exit_code"], 0);
    assert_eq!(out["seconds"], 1.5);
    assert_eq!(out["command"], "gh pr view 12 --json state", "{out}");
    let stdout = out["stdout"].as_str().unwrap();
    assert!(
        stdout.contains("[REDACTED]") && !stdout.contains("a1B2c3D4"),
        "{stdout}"
    );
    let asked = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(asked.contains("exec"), "{asked}");
    assert!(asked.contains("/Users/owner/project"), "{asked}");
    assert!(asked.contains("\"timeout_secs\":120"), "{asked}");
}

#[test]
fn a_failing_or_timed_out_command_is_reported_as_not_ok() {
    let (_d, host) = host_replying(
        r#"{"program":"/usr/bin/gh","exit_code":1,"stdout":"","stderr":"no such pull request","duration_ms":10}"#,
    );
    let out = run(&host, &call()).unwrap();
    assert_eq!(out["ok"], false);
    assert!(out["note"].as_str().unwrap().contains("exit code 1"));
    assert_eq!(out["stderr"], "no such pull request");

    let (_d, host) = host_replying(
        r#"{"program":"/bin/sleep","exit_code":null,"signal":9,"timed_out":true,"stdout":"","stderr":"","duration_ms":120000}"#,
    );
    let out = run(&host, &call()).unwrap();
    assert_eq!(out["ok"], false);
    assert!(out["note"].as_str().unwrap().contains("in time"));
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
    let err = run(&host, &call()).unwrap_err().to_string();
    assert!(err.contains("host_update"), "{err}");
}
