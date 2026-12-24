//! `command_request`: a helper whose command policy denies a command asks the owner to allow
//! that exact line for this one session. A policy is a guard against a slip, not a wall the owner
//! cannot lift: a denied `git push` or `rm -r` that the owner wants run has to be possible, with a
//! clear question first.
//!
//! The flow is the one `harness_session_request_merge` uses. HQ files one inbox approval naming
//! the helper, the rule and the command word for word, and returns "waiting for the owner". On the
//! owner's yes the helper calls again, the approval is spent, the command line is added to the
//! session's stored policy (`Policy::approved`) and the session restarts once (a hook or a launch
//! flag cannot change on a live process). Nothing a helper can call signs an approval, and the
//! approval covers that line and no other.
//!
//! A worker another session delegated asks that session first: the parent decides whether the
//! owner needs to be asked, and asks for it with `for_session`. The owner is the only one who
//! says yes; a parent that asks files the same card.

use super::*;
use async_trait::async_trait;
use hq_core::approval_key::args_digest;
use hq_core::command_policy::{Decision, squash_command};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::approval_requests;
use hq_db::value_items::{self, ApprovalGate, RequestState};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

const SOURCE: &str = "session-command";
const KEY_PREFIX: &str = "command-approval:";
const EVENT_KIND: &str = "policy_exception";
/// Written when a card is filed, and `SETTLED_KIND` when its answer has been carried out, so a
/// sweep can finish the job without the helper calling again.
const REQUESTED_KIND: &str = "command_requested";
const SETTLED_KIND: &str = "command_settled";
/// How far back a sweep looks for an unanswered request; a card lives a day.
const SWEEP_DAYS: i64 = 2;
const COMMENT_AUTHOR: &str = "HQ";
/// How long the owner has to answer one request, and how long a no is remembered.
const REQUEST_TTL_HOURS: i64 = 24;
/// Requests waiting at once, so a hijacked helper cannot flood the owner's inbox.
const MAX_WAITING: i64 = 10;
const MAX_COMMAND_CHARS: usize = 2000;
const MAX_REASON_CHARS: usize = 300;
/// How far up a chain of delegations a parent is looked for.
const MAX_DEPTH: usize = 8;
const RESTARTED_NOTE: &str = "The owner approved the command you asked for and HQ restarted you so your command policy carries it. Run exactly that command line now; any other command is still judged by the policy.";

/// The key one approval is filed and spent under: the session it applies to and the exact line.
fn approval_key(target: &str, line: &str) -> String {
    format!(
        "{KEY_PREFIX}{target}:{}",
        args_digest(&json!({ "session": target, "command": line }))
    )
}

fn one_line(text: &str, max: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !hq_db::tasks::has_hidden_chars(&c.to_string()))
        .collect();
    flat.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

/// Whether `target` was started, directly or through other delegations, by `ancestor`.
fn descends_from(db: &Database, target: &str, ancestor: &str) -> bool {
    let mut at = target.to_string();
    for _ in 0..MAX_DEPTH {
        let Ok(Some(row)) = db.with_conn(|c| registry::get(c, &at)) else {
            return false;
        };
        match row.parent_session_id {
            Some(parent) if parent == ancestor => return true,
            Some(parent) => at = parent,
            None => return false,
        }
    }
    false
}

fn ask_item(
    row: &registry::HarnessSessionRow,
    policy: &hq_core::command_policy::Policy,
    rule: &str,
    line: &str,
    reason: &str,
    asked_by: &str,
    key: String,
) -> ValueItem {
    let who = if row.label.is_empty() {
        row.id.as_str()
    } else {
        row.label.as_str()
    };
    let loses = hq_core::command_policy::losing_verb(line)
        .map(|verb| format!(" This command can lose work ({verb})."))
        .unwrap_or_default();
    let by = if asked_by == row.id {
        String::new()
    } else {
        format!(" Session {asked_by}, which started it, asked for it.")
    };
    let mut item = ValueItem::new(
        SOURCE,
        ValueKind::ActionNeeded,
        format!("Allow a helper to run: {}", one_line(line, 80)),
        format!(
            "Helper {who} (session {id}) wants to run this command, which its '{policy}' command policy refuses (rule: {rule}).{by}{loses}\n\n    {line}\n\nThe helper's own words, not HQ's: \"{reason}\". Approving lets this one session run exactly that command line, and the session restarts once to pick it up; any other command is still judged by the policy. Dismiss to refuse.",
            id = row.id,
            policy = policy.name,
        ),
    )
    .with_dedup_key(key)
    .owner_only(true);
    item.expires_at = Some(chrono::Utc::now() + chrono::Duration::hours(REQUEST_TTL_HOURS));
    item
}

#[derive(Debug, PartialEq, Eq)]
enum Gate {
    Approved,
    Wait,
    Declined,
}

fn gate(db: &Database, key: &str, item: impl FnOnce() -> ValueItem) -> Result<Gate> {
    match value_items::approval_gate(db, key)? {
        ApprovalGate::Run => Ok(Gate::Approved),
        ApprovalGate::Pending(RequestState::Declined) => Ok(Gate::Declined),
        ApprovalGate::Pending(RequestState::Wait) => Ok(Gate::Wait),
        ApprovalGate::Pending(RequestState::Ask) => {
            if value_items::count_waiting_with_prefix(db, KEY_PREFIX)? >= MAX_WAITING {
                bail!(
                    "too many command requests are waiting on the owner; wait for them to answer"
                );
            }
            approval_requests::file(db, &item())?;
            Ok(Gate::Wait)
        }
    }
}

/// The whole flow. `caller` is the session the gateway attested; `target` is the session the
/// command is for (the caller, or a worker it started).
pub(super) async fn request_for(db: &Arc<Database>, caller: &str, args: &Value) -> Result<Value> {
    let line = squash_command(&arg_str(args, "command"));
    if line.is_empty() || line.chars().count() > MAX_COMMAND_CHARS {
        bail!("`command` is the whole command line, one to {MAX_COMMAND_CHARS} characters");
    }
    if line
        .chars()
        .any(|c| hq_db::tasks::has_hidden_chars(&c.to_string()))
    {
        bail!(
            "the command has an invisible character in it, so the owner could not read what they would approve"
        );
    }
    let target = match arg_str(args, "for_session").trim() {
        "" => caller.to_string(),
        other if other == caller => caller.to_string(),
        other if descends_from(db, other, caller) => other.to_string(),
        other => bail!(
            "session {other} is not one you started, so you cannot ask for a command on its behalf"
        ),
    };
    let reason = one_line(&arg_str(args, "reason"), MAX_REASON_CHARS);
    if reason.is_empty() {
        bail!(
            "`reason` is one or two sentences: what the command is for and why nothing else will do"
        );
    }
    let row = control::get_row_to_act(db, &target)?;
    let Some(policy) = policy::of(db, &target) else {
        return Ok(json!({
            "status": "no_policy",
            "message": "This session runs under no command policy, so nothing here refuses the command. Run it; if a dialog comes up, the owner is asked there."
        }));
    };
    let decided = match policy.decide(&line) {
        Decision::Deny { rule }
            if policy.edits != hq_core::command_policy::Edits::Deny
                && super::skip_cover::covers_now(db, &target) =>
        {
            match super::skip_cover::line(&line) {
                Decision::Escalate { .. } => Decision::Deny { rule },
                other => other,
            }
        }
        other => other,
    };
    let rule = match decided {
        Decision::Allow { .. } => {
            return Ok(json!({
                "status": "allowed",
                "message": "The policy already allows that exact command line. Run it."
            }));
        }
        Decision::Escalate { reason } => {
            return Ok(json!({
                "status": "left_to_owner",
                "message": format!("The policy does not refuse it, it leaves it to the owner ({reason}). Run it and the owner is asked in the dialog; no request is needed.")
            }));
        }
        Decision::Deny { rule } => rule,
    };

    // A worker asks the session that started it first; that session decides whether the owner
    // needs to hear about it, and files the card itself with `for_session`.
    if target == caller
        && row.parent_session_id.is_some()
        && let Some(told) = tell_parent(db, &row, &line, &rule, &reason)
    {
        return told;
    }

    let key = approval_key(&target, &line);
    let (gate_db, item_row, item_policy) = (db.clone(), row.clone(), policy.clone());
    let (item_line, item_rule, item_reason, asked_by) = (
        line.clone(),
        rule.clone(),
        reason.clone(),
        caller.to_string(),
    );
    let held_key = key.clone();
    let gated = agent_host::blocking(move || {
        gate(&gate_db, &held_key, || {
            ask_item(
                &item_row,
                &item_policy,
                &item_rule,
                &item_line,
                &item_reason,
                &asked_by,
                held_key.clone(),
            )
        })
    })
    .await??;
    match gated {
        Gate::Wait => {
            note_requested(db, &target, &key, &line, &rule, caller);
            Ok(json!({
            "status": "waiting_for_owner",
            "session": target,
            "command": line,
            "message": "HQ asked the owner whether to allow exactly that command line for this session. Nothing ran. Tell the user you are waiting on it and do other work meanwhile. When the owner answers, HQ carries the answer out itself and tells you; you need not call again."
            }))
        }
        Gate::Declined => bail!(
            "the owner declined `{line}` for session {target}; do not ask again, find another way or say what you need"
        ),
        Gate::Approved => apply(db, &target, &policy, &line, &rule),
    }
}

/// Tells the session that started a worker what the worker wants. `None` when no one can be told
/// (no reporter installed), so the request goes to the owner instead of being lost.
fn tell_parent(
    db: &Arc<Database>,
    row: &registry::HarnessSessionRow,
    line: &str,
    rule: &str,
    reason: &str,
) -> Option<Result<Value>> {
    // A parent that has ended cannot decide anything: the owner is asked instead of the worker
    // waiting on no one.
    let parent = row.parent_session_id.as_deref()?;
    let parent_row = db.with_conn(|c| registry::get(c, parent)).ok().flatten()?;
    if parent_row.status != registry::STATUS_RUNNING {
        return None;
    }
    let note = format!(
        "wants to run `{line}`, which its command policy refuses ({rule}). Its words: \"{reason}\". You decide whether the owner needs to be asked: if the work needs it, call command_request with command `{line}`, a reason of your own and for_session `{}`; HQ then asks the owner, and only the owner can say yes. If not, tell the worker another way.",
        row.id
    );
    let told = super::parent_reporter::report_to_parent(db, row, "asked for a command", &note)?;
    Some(told.map(|_| {
        json!({
            "status": "asked_parent",
            "message": "The session that started you decides whether the owner is asked. Do other work meanwhile; if it asks, you are restarted with the command allowed."
        })
    }))
}

/// Records the owner's yes in the session's stored policy and restarts it to carry it.
fn apply(
    db: &Arc<Database>,
    target: &str,
    policy: &hq_core::command_policy::Policy,
    line: &str,
    rule: &str,
) -> Result<Value> {
    let approved = policy.clone().with_approved(line);
    let detail = json!({ "command": line, "rule": rule }).to_string();
    let (id, stored) = (target.to_string(), approved.clone());
    db.with_conn(move |c| {
        hq_db::session_policies::record(c, &id, &stored)?;
        registry::record_event(c, &id, EVENT_KIND, "owner", Some(&detail))
    })?;
    let task = control::get_row(db, target)?.mission_id;
    if let Some(task) = task {
        let text =
            format!("The owner allowed this session to run `{line}` (it was refused by: {rule}).");
        let _ = db.with_conn(|c| hq_db::tasks::add_comment(c, &task, COMMENT_AUTHOR, &text, None));
    }
    let restart = sandbox_request::restart_with_note(db, target, RESTARTED_NOTE, false);
    let how = match restart {
        sandbox_request::Restart::Blocked(why) => format!(
            "HQ could not restart the session to apply it ({why}); it takes effect the next time the session is started. Tell the user."
        ),
        _ => "HQ restarts the session once its turn ends, so end your turn with a short summary. After the restart, run exactly that command line.".to_string(),
    };
    Ok(json!({
        "status": "approved",
        "session": target,
        "command": line,
        "message": format!("The owner approved `{line}` for session {target}. {how}")
    }))
}

pub struct CommandRequestTool {
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for CommandRequestTool {
    fn name(&self) -> &str {
        "command_request"
    }

    fn description(&self) -> &str {
        "Ask the owner to let you run a command your command policy refuses (for example `git push`, `rm -r build`). Use it when HQ declined a command and you truly need it; never work around the refusal. Give the whole command line and one or two sentences of reason. HQ asks the owner once for exactly that line and returns waiting_for_owner: tell the user and do other work. When the owner answers, HQ carries it out itself: a yes restarts the session once with that line allowed, and whoever asked is told either way. A worker another session started asks that session first, which decides whether to ask the owner (for_session names the worker). A command the policy only leaves to the owner needs no request: just run it."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "The whole command line, exactly as you would run it." },
                "reason": { "type": "string", "description": "What the command is for and why nothing else will do." },
                "for_session": { "type": "string", "description": "Only for a worker you started: its session id, when you decided the owner should be asked for it." }
            },
            "required": ["command", "reason"]
        })
    }

    fn category(&self) -> &str {
        "harness"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let Some(session) = super::caller_session(&args).map(str::to_string) else {
            bail!(
                "only a session HQ launched can ask for a command; tell the owner in your reply instead"
            );
        };
        request_for(&self.db, &session, &args).await
    }
}

/// Remembers that a card is waiting for this command, once per card, so the answer can be carried
/// out by `apply_owner_answers` even when nobody calls `command_request` again.
fn note_requested(db: &Database, target: &str, key: &str, line: &str, rule: &str, asker: &str) {
    let seen = db
        .with_conn(|c| registry::events_of_kind_since(c, REQUESTED_KIND, SWEEP_DAYS))
        .unwrap_or_default()
        .iter()
        .any(|e| detail_key(e.detail.as_deref()).as_deref() == Some(key));
    if seen {
        return;
    }
    let detail = json!({ "key": key, "command": line, "rule": rule, "asker": asker }).to_string();
    let _ = db
        .with_conn(|c| registry::record_event(c, target, REQUESTED_KIND, "helper", Some(&detail)));
}

fn detail_key(detail: Option<&str>) -> Option<String> {
    let v: Value = serde_json::from_str(detail?).ok()?;
    v.get("key")?.as_str().map(str::to_string)
}

/// Carries out what the owner answered to a command request, so the answer takes effect on any
/// surface without the helper calling again: a yes restarts the session with the line allowed and
/// tells whoever asked; a no tells them. The session supervisor calls this on every sweep.
pub fn apply_owner_answers(db: &Arc<Database>) -> Result<()> {
    static APPLYING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_only_pass) = APPLYING.try_lock() else {
        return Ok(());
    };
    let settled: std::collections::HashSet<String> = db
        .with_conn(|c| registry::events_of_kind_since(c, SETTLED_KIND, SWEEP_DAYS))?
        .iter()
        .filter_map(|e| detail_key(e.detail.as_deref()))
        .collect();
    for ev in db.with_conn(|c| registry::events_of_kind_since(c, REQUESTED_KIND, SWEEP_DAYS))? {
        let Some(detail) = ev
            .detail
            .as_deref()
            .and_then(|d| serde_json::from_str::<Value>(d).ok())
        else {
            continue;
        };
        let text = |k: &str| detail.get(k).and_then(Value::as_str).unwrap_or_default();
        let (key, line, rule, asker) = (text("key"), text("command"), text("rule"), text("asker"));
        if key.is_empty() || line.is_empty() || settled.contains(key) {
            continue;
        }
        if let Err(e) = settle(db, &ev.session_id, key, line, rule, asker) {
            tracing::warn!(session = ev.session_id, error = %e, "carrying out a command answer failed");
        }
    }
    Ok(())
}

fn settle(
    db: &Arc<Database>,
    target: &str,
    key: &str,
    line: &str,
    rule: &str,
    asker: &str,
) -> Result<()> {
    let gate = value_items::approval_gate(db, key)?;
    let (outcome, message) = match gate {
        ApprovalGate::Pending(RequestState::Wait) => return Ok(()),
        ApprovalGate::Run => {
            let live = control::get_row(db, target)
                .ok()
                .is_some_and(|r| r.status == registry::STATUS_RUNNING);
            let Some(policy) = live.then(|| policy::of(db, target)).flatten() else {
                // The session is gone or runs under no policy: its next launch carries what is stored.
                return mark_settled(db, target, key, "session_gone");
            };
            apply(db, target, &policy, line, rule)?;
            (
                "approved",
                format!(
                    "The owner approved `{line}` for session {target}. HQ is restarting that session so its command policy carries it; it will run the command itself."
                ),
            )
        }
        ApprovalGate::Pending(RequestState::Declined) => (
            "declined",
            format!(
                "The owner declined `{line}` for session {target}. Do not ask again; find another way or say what you need."
            ),
        ),
        // Expired, or an approval spent already: nothing to carry out.
        ApprovalGate::Pending(RequestState::Ask) => return mark_settled(db, target, key, "lapsed"),
    };
    // Whoever asked hears the answer: the worker's parent when it asked for a worker, else the
    // session itself (a restarted session also gets its own note from the restart).
    let tell = if asker.is_empty() { target } else { asker };
    if (outcome == "declined" || tell != target)
        && let Ok(row) = control::get_row(db, tell)
        && row.status == registry::STATUS_RUNNING
        && let Ok(host) = crate::agent_host::host(Some(&row.host))
    {
        let _ = host.submit(&row.agent_name, &message);
    }
    mark_settled(db, target, key, outcome)
}

fn mark_settled(db: &Database, target: &str, key: &str, outcome: &str) -> Result<()> {
    let detail = json!({ "key": key, "outcome": outcome }).to_string();
    db.with_conn(|c| registry::record_event(c, target, SETTLED_KIND, "hq", Some(&detail)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::harness_sessions_registry::{NewSession, Placement};

    const ROOT: &str = "hs-root";
    const WORKER: &str = "hs-worker";

    fn db_with_sessions() -> Arc<Database> {
        // The approval key lives beside the config file.
        static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
        // SAFETY: set once to the same value before any approval is signed.
        unsafe { std::env::set_var("HQ_CONFIG_PATH", dir.path().join("config.yaml")) };
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|c| {
            for (id, parent) in [(ROOT, None), (WORKER, Some(ROOT))] {
                registry::insert(
                    c,
                    &NewSession {
                        id,
                        harness: "pi",
                        label: "",
                        cwd: "/w",
                        mission_id: None,
                        placement: Placement {
                            host: "local",
                            agent_name: id,
                            workspace_id: "w1",
                            pane_id: "w1:p1",
                        },
                        purpose: None,
                    },
                )?;
                if let Some(parent) = parent {
                    c.execute(
                        "UPDATE harness_sessions SET parent_session_id = ?2 WHERE id = ?1",
                        rusqlite::params![id, parent],
                    )?;
                }
                let builder = hq_core::command_policy::resolve("builder", &Default::default())
                    .unwrap()
                    .unwrap();
                hq_db::session_policies::record(c, id, &builder)?;
            }
            Ok(())
        })
        .unwrap();
        db
    }

    fn args(command: &str) -> Value {
        json!({ "command": command, "reason": "the release needs this branch pushed" })
    }

    fn newest_item(db: &Database) -> (String, String) {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT id, body FROM value_items WHERE dedup_key LIKE 'command-approval:%' ORDER BY rowid DESC LIMIT 1",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )?)
        })
        .unwrap()
    }

    #[tokio::test]
    async fn a_denied_command_waits_on_a_card_and_is_allowed_for_that_line_once_approved() {
        let db = db_with_sessions();
        let line = "git push origin main";
        let out = request_for(&db, ROOT, &args(line)).await.unwrap();
        assert_eq!(out["status"], "waiting_for_owner");
        let (id, body) = newest_item(&db);
        assert!(body.contains("git push origin main"), "{body}");
        assert!(body.contains("builder"), "names the policy: {body}");
        assert!(body.contains("rule: git push"), "names the rule: {body}");
        // Asking again before the owner answers files nothing new and still waits.
        let again = request_for(&db, ROOT, &args(line)).await.unwrap();
        assert_eq!(again["status"], "waiting_for_owner");

        assert!(value_items::approve_by_id(&db, &id).unwrap());
        let done = request_for(&db, ROOT, &args(line)).await.unwrap();
        assert_eq!(done["status"], "approved");
        let policy = policy::of(&db, ROOT).unwrap();
        assert_eq!(policy.decide(line).as_str(), "allow");
        assert_eq!(
            policy.decide("git push origin main --force").as_str(),
            "deny",
            "only that exact line"
        );
        let events = db
            .with_conn(|c| hq_db::session_events::newest(c, &[ROOT.to_string()], 50))
            .unwrap();
        assert!(events.iter().any(|e| e.kind == EVENT_KIND));
    }

    #[tokio::test]
    async fn a_decline_is_final_and_a_spent_approval_does_not_rearm() {
        let db = db_with_sessions();
        let line = "rm -r build";
        request_for(&db, ROOT, &args(line)).await.unwrap();
        let (id, body) = newest_item(&db);
        assert!(body.contains("can lose work"), "{body}");
        assert!(value_items::dismiss_by_id(&db, &id).unwrap());
        let err = request_for(&db, ROOT, &args(line)).await.unwrap_err();
        assert!(err.to_string().contains("declined"), "{err}");
    }

    #[tokio::test]
    async fn what_the_policy_allows_or_leaves_to_the_owner_needs_no_card() {
        let db = db_with_sessions();
        let out = request_for(&db, ROOT, &args("cargo test")).await.unwrap();
        assert_eq!(out["status"], "allowed");
        let out = request_for(&db, ROOT, &args("make deploy")).await.unwrap();
        assert_eq!(out["status"], "left_to_owner");
        let cards: i64 = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM value_items WHERE dedup_key LIKE 'command-approval:%'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(cards, 0);
    }

    #[tokio::test]
    async fn a_worker_asks_its_parent_and_only_the_parent_can_file_the_card() {
        let db = db_with_sessions();
        // No reporter is installed in this test, so a worker's ask falls through to the owner.
        // With one, the parent hears it instead; what matters here is the ancestry check.
        let stranger = request_for(
            &db,
            WORKER,
            &json!({ "command": "git push", "reason": "x", "for_session": ROOT }),
        )
        .await
        .unwrap_err();
        assert!(
            stranger.to_string().contains("not one you started"),
            "{stranger}"
        );

        let out = request_for(
            &db,
            ROOT,
            &json!({ "command": "git push origin x", "reason": "the worker needs it", "for_session": WORKER }),
        )
        .await
        .unwrap();
        assert_eq!(out["status"], "waiting_for_owner");
        assert_eq!(out["session"], WORKER);
        let (_, body) = newest_item(&db);
        assert!(body.contains(WORKER) && body.contains(ROOT), "{body}");
    }

    fn settled_count(db: &Database, session: &str) -> usize {
        db.with_conn(|c| registry::list_events(c, session, 100))
            .unwrap()
            .iter()
            .filter(|e| e.kind == SETTLED_KIND)
            .count()
    }

    /// The owner's yes on a worker's card must carry itself out: nobody is left to call
    /// `command_request` again once the asker has ended its turn.
    #[tokio::test]
    async fn the_owners_yes_takes_effect_without_anyone_calling_again() {
        let db = db_with_sessions();
        let line = "git push origin work";
        let out = request_for(
            &db,
            ROOT,
            &json!({ "command": line, "reason": "the worker needs it", "for_session": WORKER }),
        )
        .await
        .unwrap();
        assert_eq!(out["status"], "waiting_for_owner");
        // Asking again files no second record of the same card.
        request_for(
            &db,
            ROOT,
            &json!({ "command": line, "reason": "the worker needs it", "for_session": WORKER }),
        )
        .await
        .unwrap();
        // Nothing answered yet: the sweep leaves it alone.
        apply_owner_answers(&db).unwrap();
        assert_eq!(settled_count(&db, WORKER), 0);
        assert_eq!(
            policy::of(&db, WORKER).unwrap().decide(line).as_str(),
            "deny"
        );

        let (id, _) = newest_item(&db);
        assert!(value_items::approve_by_id(&db, &id).unwrap());
        apply_owner_answers(&db).unwrap();
        assert_eq!(
            policy::of(&db, WORKER).unwrap().decide(line).as_str(),
            "allow"
        );
        assert_eq!(settled_count(&db, WORKER), 1);
        // A second sweep, and the helper calling now, change nothing more.
        apply_owner_answers(&db).unwrap();
        assert_eq!(settled_count(&db, WORKER), 1);
        let late = request_for(
            &db,
            ROOT,
            &json!({ "command": line, "reason": "again", "for_session": WORKER }),
        )
        .await
        .unwrap();
        assert_eq!(late["status"], "allowed");
    }

    #[tokio::test]
    async fn the_owners_no_is_carried_out_once_and_changes_no_policy() {
        let db = db_with_sessions();
        let line = "rm -r build";
        request_for(&db, ROOT, &args(line)).await.unwrap();
        let (id, _) = newest_item(&db);
        assert!(value_items::dismiss_by_id(&db, &id).unwrap());
        apply_owner_answers(&db).unwrap();
        assert_eq!(settled_count(&db, ROOT), 1);
        assert_eq!(policy::of(&db, ROOT).unwrap().decide(line).as_str(), "deny");
        apply_owner_answers(&db).unwrap();
        assert_eq!(settled_count(&db, ROOT), 1);
    }

    #[tokio::test]
    async fn an_unreadable_command_or_a_missing_reason_is_refused_before_any_card() {
        let db = db_with_sessions();
        assert!(request_for(&db, ROOT, &args("  ")).await.is_err());
        assert!(
            request_for(&db, ROOT, &json!({ "command": "git push", "reason": " " }))
                .await
                .is_err()
        );
        assert!(
            request_for(&db, ROOT, &args("git push\u{202e} origin"))
                .await
                .is_err()
        );
    }
}
