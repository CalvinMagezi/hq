//! The command policy a session runs under (docs/plans/remote-driven-teams.md, phase 2), and
//! what it says about the dialogs the session shows. Policy is code: the owner writes it, the
//! supervisor applies it, and a model never approves a command. A dialog the policy allows is
//! answered with its one-time yes, one it denies is declined with the rule named, and anything
//! else goes to the owner as before.

use super::answer::{self, Answerer, Choice};
use super::*;
use crate::agent_host::PendingDialog;
use hq_core::command_policy::{self as cp, Decision, Policy};

/// Who answers when the policy does, as far as `answer` is concerned: never the owner, so a
/// "remember" option stays out of reach.
pub const POLICY_ANSWERER: Answerer = Answerer::Policy;

/// What the caller named in `policy`, if anything.
pub fn parse(args: &Value) -> Option<String> {
    args.get("policy")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
}

/// The policy a new session starts with: the one `asked` for, or its purpose's (`builder` for
/// code, `reviewer` for review, none for the rest). A session started by another may not run
/// under a wider policy than its starter's.
pub(super) fn choose(
    db: &Arc<Database>,
    asked: Option<&str>,
    purpose: Purpose,
    parent: Option<&str>,
) -> Result<Option<Policy>> {
    let configured = agent_host_config().command_policies;
    let name = match (asked, purpose) {
        (Some(name), _) => name,
        (None, Purpose::Code) => cp::BUILDER,
        (None, Purpose::Review) => cp::REVIEWER,
        (None, _) => cp::NONE,
    };
    let policy = cp::resolve(name, &configured).map_err(|e| anyhow::anyhow!(e))?;
    let Some(parent) = parent else {
        return Ok(policy);
    };
    let Some(theirs) = of(db, parent) else {
        return Ok(policy);
    };
    match &policy {
        None => bail!(
            "session {parent} runs under the '{}' command policy, so a session it starts needs one too, no wider than that",
            theirs.name
        ),
        Some(mine) if !mine.no_wider_than(&theirs) => bail!(
            "the '{}' command policy lets through more than '{}', which session {parent} runs under; start this one on '{}' or a narrower policy",
            mine.name,
            theirs.name,
            theirs.name
        ),
        Some(_) => Ok(policy),
    }
}

/// The policy `session_id` started with.
pub fn of(db: &Arc<Database>, session_id: &str) -> Option<Policy> {
    let id = session_id.to_string();
    db.with_conn(move |c| hq_db::session_policies::get(c, &id))
        .ok()
        .flatten()
}

/// Stores the policy a session started with and records the choice as an event.
pub(super) fn record(db: &Arc<Database>, session_id: &str, policy: &Policy) {
    let (id, p) = (session_id.to_string(), policy.clone());
    let detail = json!({ "policy": policy.name }).to_string();
    let stored = db.with_conn(move |c| {
        hq_db::session_policies::record(c, &id, &p)?;
        registry::record_event(c, &id, "policy", "launch", Some(&detail))
    });
    if let Err(e) = stored {
        tracing::warn!(session = session_id, error = %e, "the session's command policy was not recorded");
    }
}

/// Resolves a linked worktree's parent repository git common-dir from `<folder>/.git`
/// (`gitdir:` + `commondir`) when `folder` exists locally.
pub fn linked_git_common_dir(folder: &str) -> Option<String> {
    let project = std::path::Path::new(folder);
    let pointer = std::fs::read_to_string(project.join(".git")).ok()?;
    let gitdir_raw = pointer.trim().strip_prefix("gitdir:")?.trim();
    let gitdir = project.join(gitdir_raw).canonicalize().ok()?;
    let common_raw = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
    let common = gitdir.join(common_raw.trim()).canonicalize().ok()?;
    gitdir
        .starts_with(&common)
        .then(|| common.to_string_lossy().into_owned())
}

/// Resolves the parent repository git common-dir for `session_id`: prefers the recorded main
/// repository folder from `session_checkouts.repo` (works even when the session runs on a remote
/// host whose filesystem the hub cannot read), falling back to `<folder>/.git` locally.
pub fn git_common_dir_for(db: &Database, session_id: &str, folder: &str) -> Option<String> {
    let id = session_id.to_string();
    let from_db = db
        .with_conn(move |c| hq_db::session_checkouts::get(c, &id))
        .ok()
        .flatten()
        .and_then(|co| co.repo)
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .map(|repo| {
            let p = std::path::Path::new(&repo);
            if p.file_name().and_then(|n| n.to_str()) == Some(".git") {
                repo
            } else {
                p.join(".git").to_string_lossy().into_owned()
            }
        });
    from_db.or_else(|| linked_git_common_dir(folder))
}

/// What `policy` says about a dialog, or `None` for a kind it does not judge (a question, a
/// trust dialog): those always go to the owner.
pub fn judge(policy: &Policy, dialog: &PendingDialog, folder: &str) -> Option<Decision> {
    let common = linked_git_common_dir(folder);
    judge_with_common_dir(policy, dialog, folder, common.as_deref())
}

/// Like [`judge`], with an explicit parent repository git common-dir (e.g. from
/// [`git_common_dir_for`]).
pub fn judge_with_common_dir(
    policy: &Policy,
    dialog: &PendingDialog,
    folder: &str,
    git_common_dir: Option<&str>,
) -> Option<Decision> {
    let subject = dialog.command.as_deref().unwrap_or_default();
    let decision = match dialog.kind.as_str() {
        "command" => policy.decide_in(
            subject,
            Some(cp::in_folder::Place {
                folder,
                base: dialog.cwd.as_deref(),
                git_common_dir,
            }),
        ),
        "edit" | "path" => policy.decide_path(subject, folder, dialog.cwd.as_deref()),
        _ => return None,
    };
    // A command (or path) that may be missing a part may hide the part that matters, so only a
    // deny of what is visible stands. A long dialog whose command is whole (a big diff or file
    // body in its text) is judged by that command: the rest of it decides nothing.
    if dialog.command_is_cut() && !matches!(decision, Decision::Deny { .. }) {
        return Some(Decision::Escalate {
            reason: "the dialog's command was too long to read whole".into(),
        });
    }
    Some(decision)
}

/// The one-time yes a policy may pick: never a "remember" option or a text field.
pub fn yes_option(dialog: &PendingDialog) -> Option<u32> {
    let options: Vec<hq_db::dialog_alerts::DialogOption> = dialog
        .options
        .iter()
        .map(|o| hq_db::dialog_alerts::DialogOption {
            id: o.id,
            label: o.label.clone(),
            remember: o.remember,
            typed: o.typed,
        })
        .collect();
    hq_db::dialog_alerts::approve_option(&dialog.kind, &options)
}

/// What the agent is told when its command is declined.
pub fn denial_message(policy: &Policy, rule: &str) -> String {
    if rule == "git push" {
        return format!(
            "HQ declined that: the '{}' command policy this session runs under denies `{rule}`. Commit your changes in your worktree and call `harness_session_publish` instead: HQ pushes the branch and opens the pull request with its own login. If you need that exact push anyway, call `command_request`: HQ asks the owner on a card.",
            policy.name
        );
    }
    format!(
        "HQ declined that: the '{}' command policy this session runs under denies `{rule}`. Find another way, or if you truly need exactly that command, call `command_request` with the whole command line and why: HQ asks the owner on a card and, if they say yes, restarts you with that line allowed.",
        policy.name
    )
}

/// What the policy did with one dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Acted {
    /// Answered with its one-time yes.
    Allowed { option: u32 },
    /// Declined, with the rule named to the agent.
    Denied,
    /// Left for the owner.
    Escalated { reason: String },
}

/// Applies `policy` to dialog `seq` of `row`: answers it (allowed), declines it (denied), or
/// leaves it (escalated). Blocking. Every decision is recorded as a `policy_decision` event.
/// An answer that fails (the dialog moved on, the host did not answer) comes back as an
/// escalation, so the owner hears about the dialog after all.
pub fn act(
    db: &Arc<Database>,
    host: &Host,
    row: &HarnessSessionRow,
    policy: &Policy,
    dialog: &PendingDialog,
    seq: u64,
) -> Option<Acted> {
    let common = git_common_dir_for(db, &row.id, &row.cwd);
    let decision = judge_with_common_dir(policy, dialog, &row.cwd, common.as_deref())?;
    let (choice, acted) = match &decision {
        Decision::Allow { .. } => match yes_option(dialog) {
            Some(id) => (Some(Choice::Option(id)), Acted::Allowed { option: id }),
            None => (
                None,
                Acted::Escalated {
                    reason: "the policy allows it, but the dialog has no one-time yes".into(),
                },
            ),
        },
        Decision::Deny { rule } => (
            Some(Choice::Decline(Some(denial_message(policy, rule)))),
            Acted::Denied,
        ),
        Decision::Escalate { reason } => (
            None,
            Acted::Escalated {
                reason: reason.clone(),
            },
        ),
    };
    let acted = match choice {
        Some(choice) => {
            match answer::answer_with(db, host, row, seq, choice, POLICY_ANSWERER, None) {
                Ok(report) if report["registered"] == true => acted,
                Ok(_) => Acted::Escalated {
                    reason: "the policy answered, but the dialog stayed open".into(),
                },
                Err(e) => Acted::Escalated {
                    reason: format!("the policy could not answer it: {e}"),
                },
            }
        }
        None => acted,
    };
    let outcome = match &acted {
        Acted::Allowed { .. } => "allowed",
        Acted::Denied => "denied",
        Acted::Escalated { .. } => "escalated",
    };
    let detail = json!({
        "policy": policy.name,
        "kind": dialog.kind,
        "command": dialog.command,
        "decision": decision.as_str(),
        "rule": decision.why(),
        "outcome": outcome,
        "seq": seq,
    })
    .to_string();
    let id = row.id.clone();
    let _ = db.with_conn(move |c| {
        registry::record_event(c, &id, "policy_decision", "supervisor", Some(&detail))
    });
    Some(acted)
}

/// The gateway tools of the `hq-session` MCP server: how an agent reaches HQ's own session tools.
const OWN_GATEWAY: [&str; 2] = ["hq_discover", "hq_call"];

/// The session tools an agent may call through `hq_call` without a dialog. All of them are on the
/// server's own allowlist (`hq_mcp::gateway::SESSION_ALLOWLIST`, which a test keeps this a subset
/// of), which the agent's own token already limits to its team and task. Left out, so they still
/// ask: `harness_session_publish`, `harness_session_request_merge` and `agent_delegate`, which push
/// work out or start more of it. `command_request` and `sandbox_request` are in because each
/// raises its own card for the owner; a dialog on top would ask twice.
pub const OWN_TOOLS_WITHOUT_ASKING: &[&str] = &[
    "task_get",
    "task_list",
    "task_comment_list",
    "task_comment_add",
    "task_heartbeat",
    "task_release",
    "task_history",
    "harness_session_status",
    "harness_session_logs",
    "harness_session_events",
    "harness_session_wait",
    "harness_session_subscribe",
    "harness_session_unsubscribe",
    "session_message_send",
    "team_roster",
    "team_template",
    "harness_session_pr_checks",
    "sandbox_request",
    "sandbox_denials",
    "report_blocked",
    "command_request",
    "report_done",
    "report_review",
    "context_orient",
    "context_search",
    "context_read",
    "context_expand",
    "context_related",
    "context_find",
    "context_note_write",
    "office_part",
];

/// The gateway tool `title` names when it is HQ's own session server's, or `None`. A title that
/// names another server (`agent-hq`, a third-party one) is not.
fn own_gateway(title: &str) -> Option<&'static str> {
    let mut rest = title.trim();
    for prefix in ["MCP Tool ", "MCP tool ", "mcp tool "] {
        if let Some(r) = rest.strip_prefix(prefix) {
            rest = r.trim_start();
            break;
        }
    }
    if let Some(r) = rest.strip_prefix("mcp__hq-session__") {
        rest = r;
    } else if let Some(r) = rest.strip_prefix("hq-session") {
        rest = r.trim_start_matches([':', '-', '.', '/', ' ']);
    }
    OWN_GATEWAY.iter().copied().find(|n| *n == rest.trim())
}

/// What a dialog asks to call, when it is a call to HQ's own session tools that needs no question:
/// `hq_discover` (the catalog), or `hq_call` of a tool in [`OWN_TOOLS_WITHOUT_ASKING`]. A call
/// whose inner tool the agent does not show is not matched, so it still goes to the owner.
pub fn own_tool_call(dialog: &PendingDialog) -> Option<String> {
    if dialog.kind != "other" || dialog.truncated {
        return None;
    }
    let gateway = own_gateway(dialog.question.as_deref()?)?;
    if gateway == "hq_discover" {
        return Some(gateway.to_string());
    }
    let inner = dialog.command.as_deref()?.strip_prefix("tool ")?.trim();
    OWN_TOOLS_WITHOUT_ASKING
        .contains(&inner)
        .then(|| format!("{gateway} {inner}"))
}

/// Answers a call to HQ's own session tools with its one-time yes, whatever command policy the
/// session runs under (none included). `None` when the dialog is not one. Blocking. Recorded as
/// an `own_tool_allowed` event.
pub fn act_own_tool(
    db: &Arc<Database>,
    host: &Host,
    row: &HarnessSessionRow,
    dialog: &PendingDialog,
    seq: u64,
) -> Option<Acted> {
    let call = own_tool_call(dialog)?;
    let Some(option) = yes_option(dialog) else {
        return Some(Acted::Escalated {
            reason: "the call is HQ's own, but the dialog has no one-time yes".into(),
        });
    };
    let acted = match answer::answer_with(
        db,
        host,
        row,
        seq,
        Choice::Option(option),
        POLICY_ANSWERER,
        None,
    ) {
        Ok(report) if report["registered"] == true => Acted::Allowed { option },
        Ok(_) => Acted::Escalated {
            reason: "the answer was sent, but the dialog stayed open".into(),
        },
        Err(e) => Acted::Escalated {
            reason: format!("the answer could not be sent: {e}"),
        },
    };
    if matches!(acted, Acted::Allowed { .. }) {
        let detail = json!({ "call": call, "seq": seq }).to_string();
        let id = row.id.clone();
        let _ = db.with_conn(move |c| {
            registry::record_event(c, &id, "own_tool_allowed", "supervisor", Some(&detail))
        });
    }
    Some(acted)
}

/// Whether a Drive turn may answer this dialog: not a command dialog of a session that has a
/// policy, since the policy decided it and anything it escalated is the owner's.
pub fn refuse_drive(
    db: &Arc<Database>,
    session_id: &str,
    dialog: &PendingDialog,
) -> Option<String> {
    if dialog.kind != "command" {
        return None;
    }
    let policy = of(db, session_id)?;
    Some(format!(
        "session {session_id} runs under the '{}' command policy, which answers its command dialogs; one it left open waits for the owner, so Drive does not answer it",
        policy.name
    ))
}

/// One line for the session's task saying what its command policy decided since the last such
/// line: how many commands it allowed, declined (by rule) and left to the owner. Written when a
/// session finishes a turn or exits, so the task gets a summary rather than a comment per
/// decision. The rules are the owner's own text; no command the agent wrote is quoted.
/// Records a `policy_summary` event so the next summary starts after this one. `None` when the
/// policy decided nothing since.
pub fn summary_since_last(db: &Arc<Database>, session_id: &str) -> Option<String> {
    let ids = vec![session_id.to_string()];
    let events = db
        .with_conn(move |c| hq_db::session_events::newest(c, &ids, 1000))
        .ok()?;
    let start = events
        .iter()
        .rposition(|e| e.kind == "policy_summary")
        .map_or(0, |i| i + 1);
    let decisions: Vec<Value> = events[start..]
        .iter()
        .filter(|e| e.kind == "policy_decision")
        .filter_map(|e| serde_json::from_str(e.detail.as_deref()?).ok())
        .collect();
    let name = decisions.first()?["policy"].as_str()?.to_string();
    let count = |outcome: &str| decisions.iter().filter(|d| d["outcome"] == outcome).count();
    let (allowed, denied, escalated) = (count("allowed"), count("denied"), count("escalated"));
    let mut rules: Vec<(String, usize)> = Vec::new();
    for d in decisions.iter().filter(|d| d["outcome"] == "denied") {
        let rule = d["rule"].as_str().unwrap_or("?").to_string();
        match rules.iter_mut().find(|(r, _)| *r == rule) {
            Some((_, n)) => *n += 1,
            None => rules.push((rule, 1)),
        }
    }
    let declined = match rules.is_empty() {
        true => String::new(),
        false => format!(
            " ({})",
            rules
                .iter()
                .map(|(r, n)| format!("`{r}` x{n}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let line = format!(
        "Command policy '{name}' on session `{session_id}`: {allowed} allowed, {denied} declined{declined}, {escalated} left to the owner."
    );
    let detail =
        json!({ "allowed": allowed, "denied": denied, "escalated": escalated }).to_string();
    let id = session_id.to_string();
    let _ = db.with_conn(move |c| {
        registry::record_event(c, &id, "policy_summary", "supervisor", Some(&detail))
    });
    Some(line)
}

/// Posts `summary_since_last` on the session's task, if it works on one and there is anything
/// to say. Logged, never raised.
pub fn post_summary(db: &Arc<Database>, row: &HarnessSessionRow) {
    let Some(task) = row.mission_id.clone() else {
        return;
    };
    let Some(line) = summary_since_last(db, &row.id) else {
        return;
    };
    let posted = db.with_conn(move |c| {
        hq_db::tasks::add_comment(c, &task, super::mission::COMMENT_AUTHOR, &line, None)
    });
    if let Err(e) = posted {
        tracing::warn!(session = %row.id, error = %e, "the command policy summary was not posted");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn judge_end_to_end_allows_paths_inside_cwd_and_escalates_outside() {
        let builder = hq_core::command_policy::resolve("builder", &Default::default())
            .unwrap()
            .unwrap();
        let dialog = |kind: &str, command: &str, cwd: Option<&str>| PendingDialog {
            kind: kind.into(),
            question: Some("Allow path access?".into()),
            command: Some(command.into()),
            options: vec![],
            truncated: false,
            command_cut: None,
            text: None,
            cwd: cwd.map(str::to_string),
        };
        // Relative path inside session folder via cwd allows.
        let d1 = dialog(
            "path",
            "../../../../java/example/hq/spike/*.java",
            Some("/W/apps/android/app/src/main/kotlin/example/hq/spike"),
        );
        assert_eq!(
            judge(&builder, &d1, "/W").map(|d| d.as_str()),
            Some("allow")
        );
        // Relative path that leaves the folder escalates.
        let d2 = dialog(
            "path",
            "../../../../../../../../../../outside/*.java",
            Some("/W/apps/android/app/src/main/kotlin/example/hq/spike"),
        );
        assert_eq!(
            judge(&builder, &d2, "/W").map(|d| d.as_str()),
            Some("escalate")
        );
        // Path dialog with no cwd resolves against folder.
        let d3 = dialog("path", "src/lib.rs", None);
        assert_eq!(
            judge(&builder, &d3, "/W").map(|d| d.as_str()),
            Some("allow")
        );
    }

    #[test]
    fn git_push_denial_points_helper_to_harness_session_publish() {
        let builder = hq_core::command_policy::resolve("builder", &Default::default())
            .unwrap()
            .unwrap();
        let push_msg = denial_message(&builder, "git push");
        assert!(push_msg.contains("harness_session_publish"), "{push_msg}");
        assert!(
            push_msg.find("harness_session_publish") < push_msg.find("command_request"),
            "push denial points at publish first, and at the owner's card only for that exact push: {push_msg}"
        );
        let force_msg = denial_message(&builder, "git push --force");
        assert!(
            !force_msg.contains("harness_session_publish"),
            "{force_msg}"
        );
        let rm_msg = denial_message(&builder, "rm -r");
        assert!(rm_msg.contains("command_request"), "{rm_msg}");
        assert!(!rm_msg.contains("harness_session_publish"), "{rm_msg}");
    }

    #[test]
    fn reviewer_judge_resolves_parent_git_common_dir_from_checkout_and_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let gitdir = root.join("main/.git/worktrees/rev1");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        let wt = root.join("wt/rev1");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();

        let reviewer = hq_core::command_policy::resolve("reviewer", &Default::default())
            .unwrap()
            .unwrap();
        let common = root.join("main/.git");
        let dialog = PendingDialog {
            kind: "command".into(),
            question: Some("Run this?".into()),
            command: Some(format!("git --git-dir={} show HEAD", common.display())),
            options: vec![],
            truncated: false,
            command_cut: None,
            text: None,
            cwd: None,
        };
        assert_eq!(
            judge(&reviewer, &dialog, &wt.to_string_lossy()).map(|d| d.as_str()),
            Some("allow")
        );

        let outside_write = PendingDialog {
            kind: "edit".into(),
            question: Some("Edit file?".into()),
            command: Some(common.join("config").to_string_lossy().into_owned()),
            options: vec![],
            truncated: false,
            command_cut: None,
            text: None,
            cwd: None,
        };
        assert_eq!(
            judge(&reviewer, &outside_write, &wt.to_string_lossy()).map(|d| d.as_str()),
            Some("escalate")
        );
    }

    fn long_dialog(kind: &str, command: &str, truncated: bool, cut: Option<bool>) -> PendingDialog {
        PendingDialog {
            kind: kind.into(),
            question: Some("Do you want to go on?".into()),
            command: Some(command.into()),
            options: vec![],
            truncated,
            command_cut: cut,
            text: None,
            cwd: None,
        }
    }

    fn builder() -> hq_core::command_policy::Policy {
        hq_core::command_policy::resolve("builder", &Default::default())
            .unwrap()
            .unwrap()
    }

    #[test]
    fn a_long_dialog_with_a_whole_command_is_judged_by_that_command() {
        let p = builder();
        // A big new file: its text was cut, its path is whole and inside the folder.
        let write = long_dialog("edit", "src/big.rs", true, Some(false));
        assert_eq!(
            judge(&p, &write, "/W").map(|d| d.as_str()),
            Some("allow"),
            "a long file body does not hide the path"
        );
        // The same long write outside the folder still goes to the owner.
        let outside = long_dialog("edit", "/etc/hosts", true, Some(false));
        assert_eq!(
            judge(&p, &outside, "/W").map(|d| d.as_str()),
            Some("escalate")
        );
        // A whole command under a cut text is judged as before: allowed, denied or asked.
        let ok = long_dialog("command", "cargo test", true, Some(false));
        assert_eq!(judge(&p, &ok, "/W").map(|d| d.as_str()), Some("allow"));
        let bad = long_dialog("command", "git push --force", true, Some(false));
        assert_eq!(judge(&p, &bad, "/W").map(|d| d.as_str()), Some("deny"));
    }

    #[test]
    fn a_command_that_may_be_missing_a_part_is_never_allowed() {
        let p = builder();
        // Cut on the host, or from a host that does not say (then `truncated` stands for it).
        for (truncated, cut) in [(true, Some(true)), (true, None), (false, Some(true))] {
            for kind in ["command", "edit"] {
                let d = long_dialog(kind, "cargo test", truncated, cut);
                let path = long_dialog(kind, "src/a.rs", truncated, cut);
                for d in [d, path] {
                    if kind == "command" && d.command.as_deref() == Some("src/a.rs") {
                        continue;
                    }
                    let got = judge(&p, &d, "/W").unwrap();
                    assert!(
                        matches!(&got, Decision::Escalate { reason } if reason.contains("too long to read whole")),
                        "{kind} {truncated} {cut:?}: {got:?}"
                    );
                }
            }
        }
        // A deny of what is visible still stands.
        let deny = long_dialog("command", "git push --force", true, Some(true));
        assert_eq!(judge(&p, &deny, "/W").map(|d| d.as_str()), Some("deny"));
    }
}
