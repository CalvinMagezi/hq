//! Background runs of `host_run` (`background: true`): a long command the owner approved (a full
//! test run, a release build) starts in a pane of that computer's host and the call returns at
//! once, instead of holding the chat turn and being stopped after ten minutes.
//!
//! The approval is the same card and digest as any `host_run` (the `background` flag is one of the
//! approved arguments, so a yes to a foreground run never starts a pane). The pane belongs to no
//! agent kind and runs inside the host's usual helper sandbox, so the owner's logins and HQ's own
//! files are hidden from it: a command that needs a login (`gh`) is a plain `host_run`. The host is
//! told it came from HQ's chat (`meta`), which is how the desktop app lists it under "Started from
//! HQ chat" with a live view.
//!
//! One row per job (`hq_db::host_jobs`) lets the daemon's pass ([`sweep`]) notice the end, post
//! one line in the main chat with how it ended and for how long (never what it printed: the screen
//! is read with `host_read` when the owner asks, which taints like any outside text), and remove
//! the pane a day later.

use anyhow::Result;
use hq_db::Database;
use hq_db::host_jobs::{self, HostJob};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::agent_host::{AgentHostError, CommandRun, Host};
use hq_tool_api::util::arg_str;

/// The end reason of a run that was stopped after its computer had not answered at first.
pub const STOPPED_LATE: &str = "stopped_late";
/// How long an ended job's pane stays on the host for its screen to be read.
pub const KEEP_ENDED_SECS: i64 = 24 * 60 * 60;
/// A job whose host has not answered for this long is given up on.
pub const LOSE_AFTER_SECS: i64 = 7 * 24 * 60 * 60;
/// The notice kind of the main chat's line about a job.
pub const NOTICE_KIND: &str = "host_job";
/// Longest command shown in the chat line.
const LINE_COMMAND_CHARS: usize = 120;

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// Whether the call asks for a background run.
pub fn background(args: &Value) -> bool {
    args.get("background").and_then(Value::as_bool) == Some(true)
}

/// Why the background part of a call cannot be asked about, or `None`.
pub fn refusal(args: &Value) -> Option<String> {
    match args.get("background") {
        None | Some(Value::Null) | Some(Value::Bool(_)) => {}
        Some(_) => return Some("background is true or false.".into()),
    }
    if background(args) && args.get("timeout_secs").is_some_and(|v| !v.is_null()) {
        return Some(
            "A background run has no time limit: leave out timeout_secs (stop it with host_send keys [\"ctrl+c\"])."
                .into(),
        );
    }
    None
}

/// The card's text for a background run, from the arguments alone.
pub fn describe(host: &str, cwd: &str, command: &str) -> String {
    format!(
        "This starts one command on {host}, in the folder {cwd}, in the background:\n\n    $ {command}\n\n\
         It runs exactly as written, with no shell around it, in a terminal pane of that \
         computer's host, inside HQ's helper sandbox (your logins and HQ's own files are hidden \
         from it), and keeps running after this reply with no time limit. You can watch it, or \
         stop it, in the desktop app's sidebar under \"Started from HQ chat\". When it ends this \
         chat gets one line saying how it ended; HQ reads its screen only when asked. This \
         approval is for this one run: another command, folder or computer needs its own."
    )
}

/// A pane name the host accepts (`[a-z][a-z0-9_-]{0,31}`), unique enough among live panes.
fn pane_name(now_millis: i64) -> String {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(
        "job-{}-{n}",
        base36(now_millis.unsigned_abs() % 36u64.pow(8))
    )
}

fn base36(mut v: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    loop {
        out.push(DIGITS[(v % 36) as usize]);
        v /= 36;
        if v == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// Starts the approved command in a pane on `host` and records it. Returns at once. `free`: the
/// owner's Skip permissions let it through, so the pane sees the owner's logins (never HQ's own
/// files).
pub fn start(
    db: &Database,
    host: &Host,
    args: &Value,
    free: bool,
    chat: Option<&str>,
) -> Result<Value> {
    let argv = super::words(args).unwrap_or_default();
    let cwd = arg_str(args, "cwd");
    let command = super::shown_command(&argv);
    let now = chrono::Utc::now();
    let name = pane_name(now.timestamp_millis());
    let run = CommandRun {
        name: name.clone(),
        argv,
        env: Vec::new(),
        cwd: Some(cwd.clone()),
        logins: free,
        confine: None,
        max_life: None,
        meta: vec![
            ("spawned_by_kind".into(), "ask".into()),
            ("purpose".into(), "job".into()),
            ("label".into(), command.chars().take(80).collect()),
        ],
    };
    host.run_command(&run).map_err(|e| match &e {
        AgentHostError::Api { code, .. } if code == "unsupported" || code == "unknown_method" => {
            anyhow::anyhow!(
                "{} cannot run a command in the background. Nothing was started; run it without background (up to 10 minutes) or start a helper for it.",
                host.name()
            )
        }
        AgentHostError::Api { code, message } => {
            anyhow::anyhow!("{} did not start it ({code}): {message}", host.name())
        }
        other => anyhow::anyhow!("{} did not answer: {other}", host.name()),
    })?;
    let at = now.timestamp();
    host_jobs::start(db, host.name(), &name, &cwd, &command, chat, at)?;
    Ok(json!({
        "ok": true,
        "background": true,
        "host": host.name(),
        "pane": name,
        "cwd": cwd,
        "command": command,
        "note": format!(
            "It is running in the background in pane {name} on {host}. Tell the owner in a sentence that it started and that they can watch it in the desktop app's sidebar; this chat gets a line when it ends, so do not wait for it. Read its screen with host_read (host {host}, target {name}) and stop it with host_send keys [\"ctrl+c\"].",
            host = host.name()
        ),
    }))
}

/// How long, as the owner reads it.
pub fn took(secs: i64) -> String {
    match secs.max(0) {
        0..=59 => "under a minute".to_string(),
        s @ 60..=3599 => format!("{} min", s / 60),
        s => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

fn folder_name(cwd: &str) -> &str {
    cwd.trim_end_matches('/').rsplit('/').next().unwrap_or(cwd)
}

/// The main chat's line about a job that ended at `now`. Built from the row alone: the command
/// as the owner approved it, never anything the job printed.
pub fn chat_line(job: &HostJob, exit_code: Option<i64>, reason: &str, now: i64) -> String {
    let command: String = job.command.chars().take(LINE_COMMAND_CHARS).collect();
    let cut = if job.command.chars().count() > LINE_COMMAND_CHARS {
        "…"
    } else {
        ""
    };
    let in_folder = folder_name(&job.cwd);
    let after = took(now - job.started_at);
    match (reason, exit_code) {
        ("exited", Some(0)) => format!(
            "Finished on {}: `{command}{cut}` in {in_folder}, exit 0 after {after}.",
            job.host
        ),
        ("exited", Some(code)) => format!(
            "Failed on {}: `{command}{cut}` in {in_folder}, exit {code} after {after}. Ask me and I will read what it printed.",
            job.host
        ),
        ("exited", None) => format!(
            "Ended on {}: `{command}{cut}` in {in_folder} stopped after {after} without an exit code.",
            job.host
        ),
        (STOPPED_LATE, _) => format!(
            "{} answered again, so `{command}{cut}` in {in_folder} is now stopped, as you asked with Stop everything.",
            job.host
        ),
        ("lost", _) => format!(
            "{} has not answered for a week, so I cannot say how `{command}{cut}` in {in_folder} ended.",
            job.host
        ),
        _ => format!(
            "The background run `{command}{cut}` on {} in {in_folder} is gone: its pane closed before I saw how it ended.",
            job.host
        ),
    }
}

fn post_line(db: &Database, job: &HostJob, line: &str) -> Result<()> {
    // A work pass was approved once for many commands; a line for each would bury the chat.
    if crate::work_pass::pane_ends_at(&job.pane).is_some()
        || crate::full_pass_state::pane_pass(&job.pane).is_some()
    {
        return Ok(());
    }
    let subject = format!("{}/{}", job.host, job.pane);
    db.with_conn(|c| {
        let thread = hq_db::topics::chat::report_thread(c, job.owner_thread.as_deref())?;
        if hq_db::chat::notice_exists(c, &thread, NOTICE_KIND, &subject)? {
            return Ok(());
        }
        let notice =
            json!({ "kind": NOTICE_KIND, "subject": subject, "host": job.host, "pane": job.pane });
        hq_db::chat::add_notice(c, &thread, line, &notice)?;
        Ok(())
    })
}

/// What one pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub ended: usize,
    pub removed: usize,
}

/// Finds a host by name for the pass.
pub type Resolve<'a> = &'a dyn Fn(&str) -> Result<Host>;

/// One pass over the jobs: marks the ones that ended (posting their line once), gives up on those
/// whose host has not answered for a week, and removes panes that ended more than a day ago.
/// Costs nothing when no job is open.
pub fn sweep(db: &Database, resolve: Resolve<'_>, now: i64) -> Result<Swept> {
    let mut swept = Swept::default();
    for mut job in host_jobs::running(db)? {
        // A full pass's command lives on HQ's word: renewed while its pass runs, stopped when it
        // does not.
        if job.stop_asked_at.is_none()
            && let Some(id) = crate::full_pass_state::pane_pass(&job.pane)
        {
            match crate::full_pass_state::running_pass(db, id, now)? {
                Some(pass) => {
                    let secs = crate::full_pass_state::lease(&pass, now);
                    if let Err(e) = resolve(&job.host).and_then(|h| Ok(h.keep(&job.pane, secs)?)) {
                        tracing::debug!(error = %e, pane = %job.pane, "host-jobs: a pass's command not renewed");
                    }
                }
                None => {
                    host_jobs::owe_stop(db, &job.host, &job.pane, now)?;
                    job.stop_asked_at = Some(now);
                }
            }
        }
        // Stop everything could not reach it then: try again, and never give up on it.
        if job.stop_asked_at.is_some() {
            match resolve(&job.host).and_then(|h| close(&h, &job.pane)) {
                Ok(()) => {
                    if host_jobs::end(db, &job.host, &job.pane, None, STOPPED_LATE, now)? {
                        swept.ended += 1;
                        let line = chat_line(&job, None, STOPPED_LATE, now);
                        if let Err(e) = post_line(db, &job, &line) {
                            tracing::warn!(error = %e, pane = %job.pane, "host-jobs: could not post the line");
                        }
                    }
                }
                Err(e) => {
                    tracing::debug!(error = %e, pane = %job.pane, "host-jobs: still cannot stop it")
                }
            }
            continue;
        }
        // A work pass's command ends with its pass, also when HQ restarted and forgot the pass.
        if crate::work_pass::pane_ends_at(&job.pane).is_some_and(|ends| now >= ends)
            && let Err(e) = resolve(&job.host).and_then(|h| Ok(h.close_workspace(&job.pane)?))
        {
            tracing::warn!(error = %e, pane = %job.pane, "host-jobs: could not close an expired pass's command");
        }
        let seen = resolve(&job.host).map(|h| h.agent(&job.pane));
        let ending = match seen {
            Ok(Ok(Some(a))) if a.exited => Some((a.exit_code.map(i64::from), "exited")),
            Ok(Ok(Some(_))) => None,
            Ok(Ok(None)) => Some((None, "gone")),
            _ if now - job.started_at > LOSE_AFTER_SECS => Some((None, "lost")),
            _ => None,
        };
        let Some((code, reason)) = ending else {
            continue;
        };
        if host_jobs::end(db, &job.host, &job.pane, code, reason, now)? {
            swept.ended += 1;
            if let Err(e) = post_line(db, &job, &chat_line(&job, code, reason, now)) {
                tracing::warn!(error = %e, pane = %job.pane, "host-jobs: could not post the line");
            }
        }
    }
    for job in host_jobs::to_remove(db, now - KEEP_ENDED_SECS)? {
        let gone = job.end_reason.as_deref() != Some("exited");
        let closed = gone
            || resolve(&job.host)
                .ok()
                .is_some_and(|h| h.close_workspace(&job.pane).is_ok());
        if closed {
            host_jobs::removed(db, &job.host, &job.pane, now)?;
            swept.removed += 1;
        }
    }
    Ok(swept)
}

/// Closes a job's pane; one that is already gone counts as closed.
fn close(host: &Host, pane: &str) -> Result<()> {
    match host.close_workspace(pane) {
        Err(e) if e.code() != Some("not_found") => Err(e.into()),
        _ => Ok(()),
    }
}

/// Ends every background run that is still going (Stop everything), and says which could not be
/// ended. Those are marked, so the daemon keeps trying until their computer answers. The daemon's
/// next pass writes each one's line in the chat.
pub fn stop_all(db: &Database, resolve: Resolve<'_>) -> Result<(usize, Vec<String>)> {
    let mut stopped = 0;
    let mut failed = Vec::new();
    let now = chrono::Utc::now().timestamp();
    for job in host_jobs::running(db)? {
        match resolve(&job.host).and_then(|h| close(&h, &job.pane)) {
            Ok(()) => stopped += 1,
            Err(e) => {
                host_jobs::owe_stop(db, &job.host, &job.pane, now)?;
                failed.push(format!(
                    "a background command on {} is not stopped yet ({e}); HQ stops it when that computer answers",
                    job.host
                ));
            }
        }
    }
    Ok((stopped, failed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(command: &str) -> HostJob {
        HostJob {
            pane: "job-a-0".into(),
            host: "mac".into(),
            cwd: "/Users/alice/code/app/".into(),
            command: command.into(),
            started_at: 1_000,
            ended_at: None,
            exit_code: None,
            end_reason: None,
            stop_asked_at: None,
            owner_thread: None,
        }
    }

    #[test]
    fn pane_names_are_names_the_host_accepts() {
        for t in [0, 1, i64::MAX, -5, 1_765_000_000_000] {
            let n = pane_name(t);
            assert!(n.len() <= 32, "{n}");
            assert!(n.starts_with("job-"));
            assert!(
                n.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{n}"
            );
        }
        assert_ne!(pane_name(7), pane_name(7));
    }

    #[test]
    fn the_line_says_how_it_ended_and_never_more() {
        let j = job("cargo nextest run --workspace");
        assert_eq!(
            chat_line(&j, Some(0), "exited", 1_000 + 14 * 60 + 5),
            "Finished on mac: `cargo nextest run --workspace` in app, exit 0 after 14 min."
        );
        let failed = chat_line(&j, Some(101), "exited", 1_000 + 3_700);
        assert!(failed.starts_with("Failed on mac:"), "{failed}");
        assert!(failed.contains("exit 101 after 1 h 1 min"), "{failed}");
        assert!(chat_line(&j, None, "gone", 1_030).contains("is gone"));
        assert!(chat_line(&j, None, "lost", 1_030).contains("a week"));
        let long = chat_line(&job(&"x".repeat(300)), Some(0), "exited", 1_000);
        assert!(long.contains('…') && long.chars().count() < 220, "{long}");
    }

    #[test]
    fn background_must_be_a_flag_and_has_no_time_limit() {
        assert_eq!(refusal(&json!({})), None);
        assert_eq!(
            refusal(&json!({ "background": false, "timeout_secs": 30 })),
            None
        );
        assert_eq!(refusal(&json!({ "background": true })), None);
        assert!(refusal(&json!({ "background": "yes" })).is_some());
        assert!(refusal(&json!({ "background": true, "timeout_secs": 30 })).is_some());
        assert!(background(&json!({ "background": true })));
        assert!(!background(&json!({ "background": "true" })));
    }
}
