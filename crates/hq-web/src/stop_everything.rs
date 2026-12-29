//! "Stop everything": the owner's one control that takes back what HQ was allowed to do.
//!
//! One press ends, in this order: every reply HQ is in the middle of (a chat, a topic chat, a turn
//! it started on its own) and the runs it started inside itself, every permission to act on a computer (the commands and folders
//! the owner allowed a chat, the folders allowed for helpers, every sandbox grant and standing
//! rule), every request still waiting for a yes or no (declined), every approval to run a helper
//! with its sandbox off, every helper still running, and last every command and program HQ started
//! on a computer that a stopped helper left behind. It takes back everything each time. There
//! is no list of things to keep, so there is nothing to forget to update and nothing to argue
//! about when it matters.
//!
//! It is the owner's alone. The route sits behind the web credential, the CLI is typed at a
//! terminal, and nothing in the tools, the agent or the MCP gateway names this module (a test reads
//! those crates and fails if one does), so no model, helper or connector can press it or be talked
//! into pressing it. HQ can write the owner a chat line pointing at the button, not run it.
//!
//! The steps do not depend on each other: one that fails is reported and the rest still run. A
//! helper that cannot be reached is named, not skipped silently, and it and any background command
//! there are stopped once that computer answers (the daemon's minute tick).

use std::sync::Arc;

use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use hq_tools::harness_session::owed_stops;
use serde::Serialize;
use serde_json::json;

use crate::WsState;
use crate::error::ApiError;

/// Source of the Inbox line left behind.
pub const SOURCE: &str = "stop_everything";

/// How many helpers are stopped at once. Each stop asks its computer, and one that does not
/// answer must not make the others wait.
const STOP_THREADS: usize = 8;

/// What one press took back, in counts. Nothing here names a path, a command or a helper's work.
#[derive(Debug, Default, Clone, Serialize, PartialEq, Eq)]
pub struct Report {
    /// Replies HQ was in the middle of, now stopped. What they had written is kept.
    pub replies_stopped: usize,
    /// Runs HQ had started inside itself (not on a computer), now cancelled.
    pub runs_cancelled: usize,
    /// Commands the owner allowed on a computer, for any chat or for one helper.
    pub commands: usize,
    /// Folders the owner allowed, for a chat or for helpers.
    pub folders: usize,
    /// Sandbox grants that were in force.
    pub sandbox_grants: usize,
    /// Of those, the owner's standing rules for a task or repository.
    pub standing_rules: usize,
    /// Approvals to run a helper with its sandbox off.
    pub unsandboxed: usize,
    /// Entries on the lists of computers that ran things with no card (trusted for unsandboxed
    /// helpers, or open to HQ), now asking again.
    pub trusted_hosts: usize,
    /// Repositories HQ was testing by itself at night, now none: night testing is off.
    pub night_tests: usize,
    /// Goals that were running, now paused until the owner resumes each.
    pub goals_paused: usize,
    /// Job cards that were in force, now over: no helper under one keeps a pre-approved push.
    pub job_cards: usize,
    /// Charters that were in force, now over: nothing they covered runs without a card.
    pub charters: usize,
    /// Skip permissions was on and is off now.
    pub skip_permissions: bool,
    /// Rules learned from the owner's approvals (push this branch of this repository), now removed.
    /// They are made again by approving the same thing three times.
    pub approval_rules: usize,
    /// Reads of a machine's state that an outside agent had been allowed, now ended.
    pub machine_reads: usize,
    /// Requests that were waiting for a yes or no, now declined.
    pub declined: usize,
    /// Approvals the owner had given that no call had used yet, now void.
    pub approvals_voided: usize,
    /// Agent keys (`hq principal`) that were active and are now paused. Each is resumed by hand.
    pub agent_keys_paused: usize,
    /// Phone sessions (HQ working on the owner's phone through USB debugging) that were open and
    /// are now ended.
    pub phone_sessions: usize,
    /// Computers HQ had been allowed to click and type on, now closed to it.
    pub screens: usize,
    /// Passes outside agents held to run commands. Their commands close with the background runs.
    pub work_passes: usize,
    /// Full passes outside agents held over whole computers. Their commands close the same way.
    pub full_passes: usize,
    /// The owner's desktop terminals that agents were allowed to use, now theirs alone again.
    pub desk_terminals: usize,
    /// Keys and sign-ins in the Lockbox, which is now shut until the owner opens it.
    pub lockbox_items: usize,
    /// Terminals HQ had open on a computer, now closed.
    pub terminals_closed: usize,
    /// Helper starts that waited for a slot, now dropped.
    pub waiting_starts: usize,
    /// Watches that were open and are now over, with any turn they still asked for.
    pub watches: usize,
    /// Helpers that were running and are now stopped. They keep their work and can be resumed.
    pub helpers_stopped: usize,
    /// Commands HQ was running on a computer and programs a helper had left behind, now ended.
    pub programs_stopped: usize,
    /// What could not be done, in words. Empty when everything went through.
    pub failed: Vec<String>,
}

impl Report {
    /// Whether anything was open at all.
    pub fn nothing_was_open(&self) -> bool {
        self.permissions() == 0
            && self.replies_stopped == 0
            && self.runs_cancelled == 0
            && self.unsandboxed == 0
            && self.trusted_hosts == 0
            && self.night_tests == 0
            && self.goals_paused == 0
            && self.job_cards == 0
            && self.charters == 0
            && !self.skip_permissions
            && self.approval_rules == 0
            && self.machine_reads == 0
            && self.declined == 0
            && self.approvals_voided == 0
            && self.agent_keys_paused == 0
            && self.phone_sessions == 0
            && self.screens == 0
            && self.work_passes == 0
            && self.full_passes == 0
            && self.desk_terminals == 0
            && self.lockbox_items == 0
            && self.terminals_closed == 0
            && self.waiting_starts == 0
            && self.watches == 0
            && self.helpers_stopped == 0
            && self.programs_stopped == 0
    }

    /// Computer permissions of every kind that were taken back.
    pub fn permissions(&self) -> usize {
        self.commands + self.folders + self.sandbox_grants
    }

    /// Whether every step went through.
    pub fn complete(&self) -> bool {
        self.failed.is_empty()
    }

    /// What was done, as one plain sentence for the Inbox line and the terminal.
    pub fn summary(&self) -> String {
        if self.nothing_was_open() && self.complete() {
            return "Nothing was open: no reply in progress, no permissions, no waiting requests and no helpers running."
                .to_string();
        }
        let mut done = Vec::new();
        if self.replies_stopped > 0 {
            done.push(if self.replies_stopped == 1 {
                "stopped the reply it was writing".to_string()
            } else {
                format!("stopped {} replies it was writing", self.replies_stopped)
            });
        }
        if self.runs_cancelled > 0 {
            done.push(format!(
                "ended {} of its own",
                if self.runs_cancelled == 1 {
                    "1 piece of work".to_string()
                } else {
                    format!("{} pieces of work", self.runs_cancelled)
                }
            ));
        }
        if self.permissions() > 0 {
            done.push(format!(
                "took back {}",
                count(self.permissions(), "computer permission")
            ));
        }
        if self.unsandboxed > 0 {
            done.push(format!(
                "ended {}",
                count(
                    self.unsandboxed,
                    "approval to run a helper without its sandbox"
                )
            ));
        }
        if self.job_cards > 0 {
            done.push(format!("ended {}", count(self.job_cards, "job card")));
        }
        if self.skip_permissions {
            done.push("turned off Skip permissions".to_string());
        }
        if self.charters > 0 {
            done.push(format!("ended {}", count(self.charters, "charter")));
        }
        if self.approval_rules > 0 {
            done.push(format!(
                "removed {}",
                count(
                    self.approval_rules,
                    "rule HQ had learned from your approvals"
                )
            ));
        }
        if self.machine_reads > 0 {
            done.push(format!(
                "ended {}",
                count(
                    self.machine_reads,
                    "permission for an outside agent to read a machine's state"
                )
            ));
        }
        if self.declined > 0 {
            done.push(format!(
                "declined {}",
                count(self.declined, "waiting request")
            ));
        }
        if self.approvals_voided > 0 {
            done.push(format!(
                "voided {}",
                count(self.approvals_voided, "approval that no call had used yet")
            ));
        }
        if self.trusted_hosts > 0 {
            done.push(format!(
                "went back to asking for {}",
                count(self.trusted_hosts, "computer permission")
            ));
        }
        if self.night_tests > 0 {
            done.push("turned off night testing".to_string());
        }
        if self.goals_paused > 0 {
            done.push(format!("paused {}", count(self.goals_paused, "goal")));
        }
        if self.agent_keys_paused > 0 {
            done.push(format!(
                "paused {}",
                count(self.agent_keys_paused, "outside agent key")
            ));
        }
        if self.phone_sessions > 0 {
            done.push(format!(
                "ended {}",
                count(self.phone_sessions, "phone session")
            ));
        }
        if self.screens > 0 {
            done.push(format!(
                "ended its control of {}",
                count(self.screens, "computer screen")
            ));
        }
        if self.work_passes > 0 {
            done.push(match self.work_passes {
                1 => "ended 1 agent's pass to run commands".to_string(),
                n => format!("ended {n} passes agents held to run commands"),
            });
        }
        if self.full_passes > 0 {
            done.push(match self.full_passes {
                1 => "ended 1 agent's full pass".to_string(),
                n => format!("ended {n} full passes agents held"),
            });
        }
        if self.desk_terminals > 0 {
            done.push(format!(
                "ended agents' access to {}",
                count(self.desk_terminals, "desktop terminal")
            ));
        }
        if self.lockbox_items > 0 {
            done.push(format!(
                "shut the Lockbox with {} in it",
                count(self.lockbox_items, "key")
            ));
        }
        if self.terminals_closed > 0 {
            done.push(format!(
                "closed {}",
                count(self.terminals_closed, "open terminal")
            ));
        }
        if self.waiting_starts > 0 {
            done.push(format!(
                "dropped {}",
                count(self.waiting_starts, "waiting helper start")
            ));
        }
        if self.watches > 0 {
            done.push(format!("ended {}", count(self.watches, "watch")));
        }
        if self.helpers_stopped > 0 {
            done.push(format!("stopped {}", count(self.helpers_stopped, "helper")));
        }
        if self.programs_stopped > 0 {
            done.push(format!(
                "ended {}",
                count(
                    self.programs_stopped,
                    "program it had running on your computers"
                )
            ));
        }
        let mut text = if done.is_empty() {
            "Nothing was open.".to_string()
        } else {
            format!("HQ {}.", join_words(&done))
        };
        if self.helpers_stopped > 0 {
            text.push_str(" Stopped helpers keep their work and can be resumed.");
        }
        if self.lockbox_items > 0 {
            text.push_str(" HQ uses no key of yours until you open the Lockbox in Settings.");
        }
        if !self.failed.is_empty() {
            text.push_str(" Not done: ");
            text.push_str(&self.failed.join("; "));
            text.push('.');
        }
        text
    }
}

fn count(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else if what == "watch" {
        format!("{n} watches")
    } else {
        format!("{n} {what}s")
    }
}

fn join_words(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// Does all of it. Blocking: it asks computers, so callers run it off the async runtime.
pub fn run(db: &Database) -> Report {
    let mut report = Report::default();
    let now = chrono::Utc::now().timestamp();

    // The Lockbox first: one small file, and from here on no key of the owner's is used.
    step(&mut report, "the Lockbox", |r| {
        r.lockbox_items = shut_lockbox(db)?;
        Ok(())
    });
    // Work inside HQ stops first, so nothing it does next races the steps below.
    step(&mut report, "the work inside HQ", |r| {
        r.runs_cancelled = db.with_conn(|c| hq_db::subagent_runs::cancel_every_open(c, now))?;
        Ok(())
    });
    // Work parked until a computer is back no longer starts by itself.
    step(&mut report, "the parked work", |r| {
        r.runs_cancelled += hq_db::wake_waits::stop_resumes(db)?;
        Ok(())
    });
    // Then permissions: they are only database rows, so they cannot be held up by a computer
    // that does not answer.
    step(&mut report, "the command permissions", |r| {
        r.commands = hq_db::owner_command_grants::revoke_every(db)?;
        Ok(())
    });
    // A command line allowed to one helper lives in that helper's own policy, and a resume would
    // bring it back.
    step(&mut report, "the commands allowed to helpers", |r| {
        r.commands += db.with_conn(hq_db::session_policies::forget_approved_commands)?;
        Ok(())
    });
    step(&mut report, "the folder permissions", |r| {
        r.folders =
            hq_db::owner_folder_grants::revoke_every(db)? + hq_db::folder_grants::revoke_every(db)?;
        Ok(())
    });
    step(&mut report, "the sandbox grants", |r| {
        let ended = hq_db::sandbox_grants::end_all(db, now)?;
        r.sandbox_grants = ended.revoked;
        r.standing_rules = ended.rules;
        // A request that waited is declined with the rest of what waits, below.
        Ok(())
    });
    // A job card is a permission too, and it goes before any helper is stopped: a helper resumed
    // later has no pre-approved push.
    // A rule is a standing permission to push without a card: it goes with the rest.
    step(&mut report, "the rules learned from approvals", |r| {
        r.approval_rules = hq_db::approval_rules::revoke_every(db, now)?;
        Ok(())
    });
    // An outside agent's leave to read how a machine is (battery, storage) ends with the rest.
    step(&mut report, "the machine read permissions", |r| {
        r.machine_reads = hq_db::machine_grants::revoke_all(db, now)?;
        Ok(())
    });
    step(&mut report, "the job cards", |r| {
        r.job_cards = hq_db::job_cards::end_all(db, "stopped everything", now)?.len();
        Ok(())
    });
    // A watch can carry an action HQ would take on its own.
    step(&mut report, "the watches", |r| {
        r.watches = hq_db::watches::cancel_all(db, now)?;
        Ok(())
    });
    // The widest yes of all: every call after this press asks again.
    step(&mut report, "Skip permissions", |r| {
        r.skip_permissions = hq_db::skip_permissions::turn_off(
            db,
            hq_db::skip_permissions::EndWhy::StopEverything,
            now,
        )?;
        Ok(())
    });
    // A charter is a standing yes for a piece of work: it ends before any helper is stopped.
    step(&mut report, "the charters", |r| {
        r.charters = hq_db::charters::end_all(db, now)?;
        Ok(())
    });
    // Before the declines, so a request declined below never starts a turn that reports it.
    step(&mut report, "the parked calls", |_| {
        hq_db::parked_calls::cancel_all(db)?;
        Ok(())
    });
    // An approval nobody has spent yet is a permission too, whoever asked for it (a chat, a helper,
    // a connector): it must not let anything run after this press.
    step(&mut report, "the approvals not used yet", |r| {
        r.approvals_voided = hq_db::approval_requests::revoke_unspent(db)?;
        Ok(())
    });
    // A trusted or opened computer is a standing yes: emptied, to be set again by hand.
    step(&mut report, "the trusted computers", |r| {
        r.trusted_hosts = hq_tools::config_edit::forget_trusted_hosts()?;
        Ok(())
    });
    // A goal hands out work by itself: paused before anything it started is stopped.
    step(&mut report, "the goals", |r| {
        r.goals_paused = hq_tools::goals::answers::pause_all(db, "Stop everything")?;
        Ok(())
    });
    // Night testing is a standing yes to helpers HQ starts by itself: off before any is stopped.
    step(&mut report, "night testing", |r| {
        r.night_tests = hq_tools::config_edit::forget_night_tests()?;
        Ok(())
    });
    // An outside agent's key is a standing permission to call HQ: paused until resumed by hand.
    step(&mut report, "the outside agent keys", |r| {
        r.agent_keys_paused = db.with_conn(hq_db::principals::pause_all)?;
        Ok(())
    });
    // A browser grant lets acting steps run with no card for up to 30 minutes, and lives in the
    // host's memory: only the host can end it.
    step(&mut report, "the browser permissions", |r| {
        r.failed.extend(hq_tools::browser::end_all_grants());
        Ok(())
    });
    step(&mut report, "the test browsers", |r| {
        r.failed.extend(hq_tools::e2e::end_all_runs());
        Ok(())
    });
    step(&mut report, "the waiting requests", |r| {
        r.declined = hq_db::approval_requests::decline_waiting(db)?;
        Ok(())
    });

    // Control of the owner's phone is a permission too: a session ends here, wherever it runs.
    step(&mut report, "the phone sessions", |r| {
        let (ended, failed) = hq_tools::phone_adb::end_phone_sessions();
        r.phone_sessions = ended;
        r.failed.extend(failed);
        Ok(())
    });

    step(&mut report, "the control of screens", |r| {
        r.screens = hq_tools::computer_screen::end_all();
        Ok(())
    });

    step(&mut report, "the work passes", |r| {
        r.work_passes = hq_tools::work_pass::end_all();
        Ok(())
    });
    step(&mut report, "the full passes", |r| {
        r.full_passes = hq_tools::full_pass::end_all(db)?;
        Ok(())
    });

    // While the grants still say which terminals HQ opened.
    step(&mut report, "the tasks in desktop terminals", |r| {
        r.failed
            .extend(hq_tools::desk_terminal::interrupt_opened(db)?);
        Ok(())
    });

    step(&mut report, "the access to desktop terminals", |r| {
        r.desk_terminals = hq_tools::desk_terminal::end_all(db)?;
        Ok(())
    });

    // A terminal is the owner's own shell: whatever HQ left running in it stops here.
    step(&mut report, "the open terminals", |r| {
        let (closed, failed) = hq_tools::host_terminal::close_every();
        r.terminals_closed = closed;
        r.failed.extend(failed);
        Ok(())
    });

    // Before any helper is stopped: a freed slot must not start one that was waiting.
    step(&mut report, "the helper starts in line", |r| {
        r.waiting_starts = db.with_conn(hq_db::helper_waits::clear_all)?;
        Ok(())
    });

    // Helpers last. An approval to run without a sandbox ends by stopping its helper, which is
    // the only way to take it back from a process that is already running.
    let shared = Arc::new(db.clone());
    step(&mut report, "the approvals to run without a sandbox", |r| {
        let done = hq_tools::harness_session::unsandboxed::revoke_all(&shared, "revoked")?;
        r.unsandboxed = done.ended.len();
        r.helpers_stopped += done.ended.iter().filter(|e| e.stopped).count();
        for (session, why) in done.failed {
            r.failed
                .push(format!("helper {session}, which runs without a sandbox, is not stopped yet ({why}); HQ keeps trying"));
        }
        Ok(())
    });
    step(&mut report, "the running helpers", |r| {
        let running = db.with_conn(|c| registry::list(c, Some(registry::STATUS_RUNNING), 1000))?;
        // Written down first: one whose computer does not answer is stopped when it does.
        owed_stops::record(db, &running, now)?;
        let (stopped, failed) = stop_all(&shared, running);
        owed_stops::settle(db)?;
        r.helpers_stopped += stopped;
        r.failed.extend(
            failed
                .into_iter()
                .map(|why| format!("{why}; HQ stops it when its computer answers")),
        );
        Ok(())
    });
    step(&mut report, "the background commands", |r| {
        let (stopped, failed) =
            hq_tools::host_run::jobs::stop_all(db, &|name| hq_tools::agent_host::host(Some(name)))?;
        r.programs_stopped += stopped;
        r.failed.extend(failed);
        Ok(())
    });
    // After the helpers: what one had detached is only then nobody's.
    step(&mut report, "the programs left running", |r| {
        let (ended, failed) = hq_tools::host_fix::left_running::end_everywhere();
        r.programs_stopped += ended;
        r.failed.extend(failed);
        Ok(())
    });
    report
}

/// Shuts the Lockbox and removes sent text. Returns how many items that shut in: none when it was shut already, is empty
/// or is not on this machine.
fn shut_lockbox(db: &Database) -> anyhow::Result<usize> {
    let Ok(lockbox) = hq_lockbox::installed() else {
        return Ok(0);
    };
    // Text waiting to be copied goes too, also from a Lockbox that holds nothing else.
    hq_tools::send_to_devices::clear(db, &lockbox)?;
    if lockbox.is_frozen() || lockbox.list().is_empty() {
        return Ok(0);
    }
    Ok(lockbox.freeze()?)
}

/// Runs one step; a failure becomes a line in the report instead of ending the press.
fn step(report: &mut Report, what: &str, f: impl FnOnce(&mut Report) -> anyhow::Result<()>) {
    if let Err(e) = f(report) {
        tracing::warn!(step = what, error = %e, "stop everything: a step failed");
        report.failed.push(format!("{what} ({e})"));
    }
}

/// Stops every session in `rows`, a few at a time. Returns how many stopped and a line for each
/// that did not.
pub(crate) fn stop_all(
    db: &Arc<Database>,
    rows: Vec<registry::HarnessSessionRow>,
) -> (usize, Vec<String>) {
    let mut stopped = 0;
    let mut failed = Vec::new();
    for chunk in rows.chunks(STOP_THREADS) {
        let outcomes: Vec<(String, anyhow::Result<()>)> = std::thread::scope(|scope| {
            let workers: Vec<_> = chunk
                .iter()
                .map(|row| {
                    let db = db.clone();
                    let (id, label) = (row.id.clone(), row.label.clone());
                    scope.spawn(move || {
                        let name = if label.trim().is_empty() {
                            id.clone()
                        } else {
                            label
                        };
                        (name, hq_tools::harness_session::stop(&db, &id).map(|_| ()))
                    })
                })
                .collect();
            workers
                .into_iter()
                .zip(chunk)
                .map(|(w, row)| {
                    w.join().unwrap_or_else(|_| {
                        (
                            row.id.clone(),
                            Err(anyhow::anyhow!("the stop did not finish")),
                        )
                    })
                })
                .collect()
        });
        for (name, outcome) in outcomes {
            match outcome {
                Ok(()) => stopped += 1,
                Err(e) => failed.push(format!("helper {name} was not stopped ({e})")),
            }
        }
    }
    (stopped, failed)
}

/// The Inbox line: one, saying what the press did. Never pushed as an alert of its own, since the
/// owner pressed the button and is looking at the answer.
///
/// A press that found nothing open leaves none: there is nothing to look back at.
pub fn leave_inbox_line(db: &Database, report: &Report) {
    if report.nothing_was_open() && report.complete() {
        return;
    }
    let title = if report.complete() {
        "You stopped everything"
    } else {
        "You stopped everything, with some left to do"
    };
    let item = ValueItem::new(SOURCE, ValueKind::Fyi, title, report.summary())
        .owner_only(true)
        .with_link("/helpers");
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        tracing::warn!(error = %e, "stop everything: the Inbox line was not written");
    }
}

/// Stops every reply in progress the way the chat's own Stop does: what was written is kept, the
/// running tool call is dropped and every tab hears that it ended. Only the server can do this,
/// since the replies live in its memory; the terminal twin says so.
async fn stop_replies(state: &Arc<WsState>) -> usize {
    let running: Vec<String> = state
        .active_chat_turns
        .read()
        .await
        .keys()
        .cloned()
        .collect();
    for thread in &running {
        crate::ws::stop_chat_turn(state, thread).await;
    }
    running.len()
}

/// `POST /api/stop-everything`. No body: there is nothing to choose.
pub(crate) async fn stop_handler(State(state): State<Arc<WsState>>) -> Response {
    let mut replies_stopped = stop_replies(&state).await;
    // Cards an outside agent filed for the owner to type a login or key into end with the rest.
    state.secret_requests.cancel_outside();
    let db = state.db.clone();
    let work = tokio::task::spawn_blocking(move || run(&db)).await;
    // A reply that began while permissions were being taken back (a wake that was already on its
    // way) is stopped as well.
    replies_stopped += stop_replies(&state).await;
    let db = state.db.clone();
    let work = work.map(|mut report| {
        report.replies_stopped = replies_stopped;
        leave_inbox_line(&db, &report);
        report
    });
    match work {
        Ok(report) => {
            tracing::warn!(?report, "stop everything: pressed from the web app");
            state.announce_change("helpers");
            crate::notifications_api::announce_inbox(&state);
            Json(json!({ "report": report, "summary": report.summary() })).into_response()
        }
        Err(e) => ApiError::Internal(e.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests;
