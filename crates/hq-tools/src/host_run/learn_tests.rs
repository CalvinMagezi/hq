//! The learn-a-tool loop from end to end against a scripted computer, with `gh` as the example:
//! find it, read its version and help with no card, write the skill a model would write from what
//! it printed, save it, and see that a phone hub does not call it broken, does not carry it in the
//! prompt, and that a helper can be given it.
//!
//! What this does not show: a real host, a real `gh`, a real approval card, or a model choosing
//! the commands. Those need the Mac.

use super::*;
use crate::agent_host::scripted::ScriptedHost;
use crate::skill_manage_tool::SkillManageTool;
use crate::skill_model::validate::Severity;
use crate::skill_model::validate::host_bin_issues;
use crate::skill_model::validate::validate_skill;
use crate::skill_model::validate::validate_skills;
use crate::skills::SkillHintIndex;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

/// A computer that has `gh`: it answers `exec` by the words asked, `programs` with what is
/// installed, `realpath` with a project under home, and refuses anything it was not scripted for.
fn laptop(installed: &str) -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    let answer = |stdout: &str| {
        serde_json::json!({
            "program": "/opt/homebrew/bin/gh", "exit_code": 0, "stdout": stdout,
            "stderr": "", "duration_ms": 12
        })
        .to_string()
    };
    for (file, stdout) in [
        ("which.json", "/opt/homebrew/bin/gh\n"),
        ("version.json", "gh version 2.65.0 (2026-01-01)\n"),
        (
            "help.json",
            "Work with pull requests.\n\nUSAGE\n  gh pr <command> [flags]\n\nCOMMANDS\n  checks, diff, list, status, view\n",
        ),
    ] {
        std::fs::write(dir.path().join(file), answer(&stdout.replace("\\n", "\n"))).unwrap();
    }
    std::fs::write(
        dir.path().join("programs.json"),
        format!(r#"{{"found":{installed}}}"#),
    )
    .unwrap();
    let script = r#"#!/bin/sh
d="$(dirname "$0")"
echo "$@" >> "$d/calls.log"
case "$1" in
  exec)
    case "$2" in
      *'"argv":["which","gh"]'*) cat "$d/which.json" ;;
      *'"--version"'*) cat "$d/version.json" ;;
      *'"pr","--help"'*) cat "$d/help.json" ;;
      *) echo '{"error":{"code":"unexpected","message":"not scripted"}}' >&2; exit 1 ;;
    esac ;;
  programs) cat "$d/programs.json" ;;
  realpath) echo '{"home":"/Users/alice","resolved":["/Users/alice/project"]}' ;;
  *) exit 1 ;;
esac
"#;
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host: Host = Arc::new(ScriptedHost::new(path).without_binary_preflight());
    (dir, host)
}

fn look(argv: &[&str]) -> Value {
    json!({ "host": "laptop", "cwd": "/Users/alice/project", "argv": argv })
}

#[tokio::test]
async fn learning_gh_on_a_laptop_from_a_phone_hub() {
    let (dir, host) = laptop(r#"["gh"]"#);

    // 1 to 3: is it there, which version, what does it do. No card for any of them.
    let mut printed = Vec::new();
    for argv in [
        &["which", "gh"][..],
        &["gh", "--version"],
        &["gh", "pr", "--help"],
    ] {
        let args = look(argv);
        assert!(!changes_computer(&args), "{argv:?} needs no card");
        assert!(refusal(&args).is_none(), "{argv:?}");
        let out = run(&host, &args, false).unwrap();
        assert_eq!(out["ok"], true, "{out}");
        printed.push(out["stdout"].as_str().unwrap().to_string());
    }
    assert!(printed[0].contains("/gh"));
    let version = printed[1]
        .split_whitespace()
        .nth(2)
        .expect("gh version <x>")
        .to_string();
    assert_eq!(version, "2.65.0");
    assert!(printed[2].contains("checks, diff, list, status, view"));

    // The next thing a model would try, to see what a pull request looks like, is also a look;
    // merging it is not, and is sent to the tool with the facts.
    assert!(!changes_computer(&look(&["gh", "pr", "view", "12"])));
    assert!(changes_computer(&look(&[
        "gh", "pr", "comment", "12", "--body", "x"
    ])));
    assert!(refusal(&look(&["gh", "pr", "merge", "12"])).is_some_and(|w| w.contains("pr_merge")));

    // 4 and 5: the skill, written from what was printed, saved through skill_manage.
    let skills = tempfile::tempdir().unwrap();
    let text = format!(
        "---\nname: gh-on-laptop\ndescription: \"Read pull requests and issues with gh on the laptop.\"\nhints: [gh pr, pull request]\nrequires:\n  host: laptop\n  bins: [gh]\n---\n\
         # gh on the laptop\n\nRead pull requests and issues with the laptop's own login.\n\n\
         Commands that worked (host_run argv, in the project folder):\n- [\"gh\", \"pr\", \"view\", \"<n>\", \"--json\", \"state,title\"]\n- [\"gh\", \"pr\", \"checks\", \"<n>\"]\n\n\
         Verified: 2026-12-04, laptop, gh {version}\n\n\
         Do not: merge (use pr_merge), close, delete, log in or out, install extensions.\n\
         Anything that changes a pull request is a card.\n"
    );
    let saved = SkillManageTool::new(skills.path().to_path_buf(), false)
        .execute(json!({"action": "create", "name": "gh-on-laptop", "content": text}))
        .await
        .unwrap();
    assert_eq!(saved["status"], "created", "{saved}");

    // G2: the phone hub holding the skill does not need `gh`, so saving and validating pass.
    assert!(
        validate_skill(skills.path(), "gh-on-laptop")
            .iter()
            .all(|i| i.severity != Severity::Error)
    );
    assert!(
        validate_skills(skills.path())
            .iter()
            .all(|i| i.severity != Severity::Error)
    );
    // ...and the laptop is the one asked about `gh`.
    let asked_host = |installed_on: &Host| {
        host_bin_issues(skills.path(), "laptop", |_, bins| {
            installed_on.installed_programs(bins)
        })
    };
    assert!(asked_host(&host).is_empty(), "gh is installed there");
    let (_gone, without_gh) = laptop("[]");
    let issues = asked_host(&without_gh);
    assert!(
        issues.len() == 1
            && issues[0].severity == Severity::Warning
            && issues[0].message.contains("not installed on laptop"),
        "{issues:?}"
    );

    // G4: no laptop connected, no catalog line; connected, there is one.
    let phone = SkillHintIndex::build_for_hosts(skills.path(), &[]);
    assert!(!phone.catalog_block().contains("gh-on-laptop"));
    let connected = SkillHintIndex::build_for_hosts(skills.path(), &["laptop".to_string()]);
    assert!(connected.catalog_block().contains("gh-on-laptop"));

    // G3: a helper started to do the work is given the skill in its first prompt.
    let brief =
        crate::skill_model::helper_brief::block(skills.path(), &["gh-on-laptop".into()]).unwrap();
    assert!(
        brief.contains("Verified: 2026-12-04, laptop, gh 2.65.0"),
        "{brief}"
    );
    assert!(brief.contains("Do not: merge"), "{brief}");

    // The scripted laptop was only asked what it was scripted for: three looks, nothing else.
    let log = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert_eq!(log.matches("exec").count(), 3, "{log}");
    assert!(log.contains("\"timeout_secs\":30"), "{log}");
}

#[test]
fn the_loop_itself_is_a_skill_that_costs_no_catalog_line() {
    let skills = tempfile::tempdir().unwrap();
    let _active = crate::skill_model::shipped::set_active_for_this_thread(Some(&["learn-a-tool"]));
    let skill =
        crate::skill_model::parse::parse_skill(skills.path(), "learn-a-tool").expect("shipped");
    assert!(skill.bundle_only);
    for step in [
        "host_list",
        "which",
        "--version",
        "--help",
        "skill_manage",
        "requires:\n  host:",
        "Verified:",
        "Do not:",
    ] {
        assert!(skill.content.contains(step), "{step}");
    }
    let index = SkillHintIndex::build(skills.path());
    assert!(!index.catalog_block().contains("learn-a-tool"));
    assert!(
        crate::skill_model::parse::list_skills(skills.path())
            .iter()
            .all(|s| s.name != "learn-a-tool")
    );
    // It is what the tool's own description points at, so a model finds it without a catalog line.
    assert!(HostRunTool::new().description().contains("learn-a-tool"));
}
