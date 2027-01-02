//! Session supervisor: reconciles the harness_sessions registry against what
//! The host reports every minute. It asks each host once, snapshots the screen of
//! every live session, alerts when one blocks on a dialog, marks sessions whose
//! agent is gone as exited, and surfaces transitions on the value bus so the
//! operator hears about them on Telegram/Discord.
//!
//! A host that cannot be reached (a laptop that is asleep or off the tailnet)
//! says nothing about its sessions, so they are skipped rather than marked
//! exited. They are picked up again the moment the host answers.
//!
//! The value-bus FYI announces the exit but carries no output, which left the
//! operator to ask what the session actually said. On the same transition the
//! supervisor also posts the session's final output to the `relay` mailbox, so
//! the platform bridges deliver the result without being asked. That output is
//! the last screen snapshot taken while the agent was alive: the host cannot read
//! a pane that no longer has an agent, so a session that dies before its first
//! sweep has none.
//!
//! A session launched for an HQ task also records each transition on that task
//! (`harness_session::mission`), right after the claim that makes it happen
//! once, so the task stays the durable record across daemon restarts.
//!
//! A session a web chat watches (`owner_thread`) sends nothing to the relay or
//! the value bus: each event becomes a durable wake on its row, and the web
//! server's session driver posts it into that chat or drives the session.

use anyhow::{Result, anyhow, bail};
use hq_core::config::HqConfig;
use hq_core::types::{ChatMessage, MessageRole, ValueItem, ValueKind};
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use hq_tools::agent_host::{AgentInfo, AgentStatus, GitHead, Host, HostBackend};
use hq_tools::harness_session::checkout;
use hq_tools::harness_session::mission::{self, Event};
use hq_tools::harness_session::{
    HarnessCategory, Liveness, exited_pane, liveness, poll_hosts_with,
};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Pane lines kept per stored snapshot.
const SNAPSHOT_LINES: usize = 200;

/// Ceiling on the output excerpt carried in the mailbox body.
const MAX_TAIL_BYTES: usize = 3500;

/// Delimiters around the raw excerpt. A markdown fence would be closed early by
/// the first triple backtick the harness itself printed, and coding harnesses
/// print those constantly.
const OUTPUT_OPEN: &str = "----- session output -----";
const OUTPUT_CLOSE: &str = "----- end session output -----";

const SUMMARY_PROMPT: &str = "Summarize this coding-agent session output for the operator in 150 words or fewer: outcome (done/blocked/failed), key findings or changes, and open items. Output plain text, no markdown headers.";

/// Total time one sweep may spend summarizing, across every session that exited
/// in it. The daemon kills a fast-tier task at 30 seconds and drops the future;
/// the exit is claimed before the summarizer runs, so the next sweep will not
/// list that session again and an overrun loses its completion message for
/// good. This budget is what keeps the sweep inside the task timeout no matter
/// how many sessions ended at once.
const SUMMARY_SWEEP_BUDGET: Duration = Duration::from_secs(20);

/// Time the hosts get per sweep, on top of the summary budget. The task timeout
/// is 30 seconds, so this and `SUMMARY_SWEEP_BUDGET` must stay under it
/// together. A laptop that is asleep costs at most this much, not the ssh
/// connect timeout per session.
const HOST_SWEEP_BUDGET: Duration = Duration::from_secs(6);

/// A host call always gets at least this, so an almost spent budget still lets
/// a healthy local the host answer.
const MIN_HOST_CALL: Duration = Duration::from_secs(1);

/// Below this there is no point starting another summary: deliver the raw
/// excerpt, which costs nothing, and let the remaining exits through.
const MIN_SUMMARY_BUDGET: Duration = Duration::from_secs(3);

type SummaryFuture = Pin<Box<dyn Future<Output = Result<String>> + Send>>;

/// The exit summarizer, boxed so tests can drive the supervisor with a stub
/// instead of an LLM. `None` means deliver the raw excerpt.
pub type Summarizer = Arc<dyn Fn(String) -> SummaryFuture + Send + Sync>;

/// Time a dismissal's re-read and key press get on the host.
const DISMISS_HOST_TIMEOUT: Duration = Duration::from_secs(3);

/// Screen lines quoted in a blocked-agent alert.
const BLOCKED_EXCERPT_LINES: usize = 15;

/// Resolves a registry host name to a host. Tests supply fakes.
type HostResolver = Arc<dyn Fn(&str) -> Result<Host> + Send + Sync>;

/// What the hosts said this sweep: who is alive, and each live session's screen.
struct HostPhase {
    polled: hq_tools::harness_session::HostPoll,
    screens: HashMap<String, String>,
    /// The commit each finished writer's folder is at, so a new one is named in its alert.
    heads: HashMap<String, GitHead>,
    /// What the host found for the files a finished or ended session's task names. A session
    /// missing here was not asked, or its host could not say.
    files: HashMap<String, Vec<hq_host::FileFact>>,
}

/// Every host call of a sweep, under one deadline. Blocking (ssh, subprocesses),
/// so it runs on the blocking pool, and it finishes inside `budget` even when a
/// host never answers; sessions it could not reach are treated as unknown.
fn gather_hosts(
    db: &Arc<Database>,
    rows: &[registry::HarnessSessionRow],
    resolve: &HostResolver,
    budget: Duration,
    tracked: &HashSet<String>,
) -> HostPhase {
    let deadline = Instant::now() + budget;
    // A restarted built-in host holds agents until HQ supplies their env, and
    // an agent it does not list yet would be taken for gone below.
    let mut hosts: Vec<&str> = rows.iter().map(|r| r.host.as_str()).collect();
    hosts.sort_unstable();
    hosts.dedup();
    for name in hosts {
        if let Ok(host) = (resolve.as_ref())(name) {
            hq_tools::harness_session::resume_awaiting(db, rows, &host);
        }
    }
    let within_budget = move |host: Host| {
        host.with_command_timeout_dyn(
            deadline
                .saturating_duration_since(Instant::now())
                .max(MIN_HOST_CALL),
        )
    };
    let polled = poll_hosts_with(rows, |name| (resolve.as_ref())(name).map(within_budget));

    let mut screens = HashMap::new();
    let mut heads = HashMap::new();
    let mut files = HashMap::new();
    for row in rows {
        // An exited pane is read once more: its last screen is the run's output.
        let readable = matches!(liveness(&polled, row), Liveness::Alive(_))
            || exited_pane(&polled, row).is_some();
        if !readable || Instant::now() >= deadline {
            continue;
        }
        let read = (resolve.as_ref())(&row.host)
            .map(within_budget)
            .and_then(|host| Ok(host.read(&row.agent_name, SNAPSHOT_LINES)?));
        match read {
            Ok(raw) => {
                screens.insert(row.id.clone(), clean_pty_text(&raw));
            }
            Err(e) => {
                tracing::warn!(session = %row.id, error = %e, "session-supervisor: screen read failed");
            }
        }
        let finished =
            matches!(liveness(&polled, row), Liveness::Alive(a) if a.status == AgentStatus::Done);
        if finished && tracked.contains(&row.id) && Instant::now() < deadline {
            let head = (resolve.as_ref())(&row.host)
                .map(within_budget)
                .and_then(|host| Ok(host.head(&row.agent_name)?));
            if let Ok(Some(head)) = head {
                heads.insert(row.id.clone(), head);
            }
        }
        // The files its task names, for the finish record: a helper without HQ tools cannot say
        // what it left behind, so the host looks. A turn that ended or a process that did.
        let ended = finished || exited_pane(&polled, row).is_some();
        if ended && Instant::now() < deadline {
            let wanted = db
                .with_conn(|c| {
                    Ok(hq_tools::harness_session::finish_record::wanted_files(
                        c, row,
                    ))
                })
                .unwrap_or_default();
            if !wanted.is_empty()
                && let Ok(found) = (resolve.as_ref())(&row.host)
                    .map(within_budget)
                    .and_then(|host| Ok(host.files(&row.agent_name, &wanted)?))
            {
                files.insert(row.id.clone(), found);
            }
        }
    }
    HostPhase {
        polled,
        screens,
        heads,
        files,
    }
}

/// Closes the pane of a session whose process has ended, so the host's list
/// does not keep every finished run. Best effort: a pane that cannot be closed
/// is reaped by the host's own idle limit later.
fn close_exited_pane(
    row: &registry::HarnessSessionRow,
    agent: Option<&AgentInfo>,
    resolve: &HostResolver,
) {
    let workspace = row
        .workspace_id
        .clone()
        .or_else(|| agent.map(|a| a.workspace_id.clone()));
    let Some(ws) = workspace else { return };
    match (resolve.as_ref())(&row.host) {
        Ok(host) => {
            if let Err(e) = host.close_workspace(&ws)
                && e.code() != Some("not_found")
            {
                tracing::warn!(session = %row.id, error = %e, "session-supervisor: could not close an exited pane");
            }
        }
        Err(e) => {
            tracing::debug!(session = %row.id, error = %e, "session-supervisor: no host to close the exited pane on")
        }
    }
}

/// What the registry knows about how a session ended, before its output: the exit code when
/// the host reported one, and the goal and done criteria it was started with.
fn exit_header(row: &registry::HarnessSessionRow, exit_code: Option<u32>) -> String {
    let mut lines = Vec::new();
    match exit_code {
        Some(0) => lines.push("Exit code 0 (the process ended normally).".to_string()),
        Some(code) => lines.push(format!("Exit code {code} (the process failed).")),
        None => {}
    }
    if let Some(goal) = row.goal.as_deref().filter(|g| !g.trim().is_empty()) {
        lines.push(format!("Goal: {goal}"));
    }
    if let Some(done) = row
        .done_criteria
        .as_deref()
        .filter(|d| !d.trim().is_empty())
    {
        lines.push(format!("Done when: {done}"));
    }
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n\n", lines.join("\n"))
    }
}

/// Cleaned final output for a session: the newest stored snapshot.
fn final_output(db: &Arc<Database>, session_id: &str) -> Option<String> {
    let id = session_id.to_string();
    db.with_conn(move |c| registry::last_snapshot(c, &id))
        .ok()
        .flatten()
        .map(|raw| clean_pty_text(&raw))
        .filter(|text| !text.trim().is_empty())
}

/// Shadow only: the output's last lines, scored against the model's summary of it.
fn shadow_summary(db: &Database, output: &str, summary: &str) {
    const RULE_SUMMARY_LINES: usize = 8;
    hq_memory::tiny::text(
        db,
        &hq_memory::tiny::site::SESSION_SUMMARY,
        output,
        &hq_memory::tiny::head::closing_lines(output, RULE_SUMMARY_LINES),
        summary,
    );
}

/// Summarizer backed by the shared router. The `notification` alias is a scored
/// pool with failover, and it errors rather than hangs when nothing is
/// reachable, which is exactly what the raw-excerpt fallback needs.
fn llm_summarizer(timeout_secs: u64) -> Summarizer {
    Arc::new(move |text: String| -> SummaryFuture {
        Box::pin(async move {
            use hq_llm::LlmProvider;
            let router = hq_llm::router::LlmRouter::from_env_for(Some(
                hq_core::config::BackgroundWork::Background,
            ));
            let request = hq_llm::provider::ChatRequest {
                model: "notification".to_string(),
                messages: vec![ChatMessage {
                    image_parts: Vec::new(),
                    role: MessageRole::User,
                    content: format!("{SUMMARY_PROMPT}\n\n{text}"),
                    tool_calls: vec![],
                    tool_call_id: None,
                    reasoning_content: None,
                }],
                ..Default::default()
            };
            let response = tokio::time::timeout(
                Duration::from_secs(timeout_secs),
                hq_llm::with_origin(hq_llm::origin::SUPERVISOR, router.chat(&request)),
            )
            .await
            .map_err(|_| anyhow!("summary timed out after {timeout_secs}s"))??;
            let summary = response.message.content.trim().to_string();
            if summary.is_empty() {
                bail!("summary came back empty");
            }
            Ok(summary)
        })
    })
}

pub async fn run_session_supervisor(db: &Database, config: &HqConfig) -> Result<()> {
    let summarizer = summarizer_for(config);
    let resolve: HostResolver = Arc::new(|name| hq_tools::agent_host::host(Some(name)));
    let swept = supervise(
        db,
        summarizer.as_ref(),
        resolve,
        Sweep {
            host_budget: HOST_SWEEP_BUDGET,
            unreachable_after: config.agent_host.unreachable_alert_after(),
            driver_grace: config.agent_host.driver_grace(),
            stall_after: config.agent_host.stall_after(),
            config: Some(Arc::new(config.clone())),
            link: network::Link::real(),
            // What the owner chose in the web app wins over the config file.
            fleet: FleetQuiet::from_config(&config.inbox.fleet).with_owner_choice(
                hq_db::owner_prefs::get(db, hq_db::owner_prefs::HELPERS_ASK_LEVEL)
                    .ok()
                    .flatten()
                    .as_deref(),
            ),
        },
    )
    .await;
    // After the sweep, so a slow host here never delays an alert.
    adopt_desktop_panes(db).await;
    apply_sandbox_answers(db).await;
    apply_command_answers(db).await;
    apply_workflow_answers(db).await;
    tell_waiting_testers(db).await;
    end_unsandboxed(db, config).await;
    end_job_cards(db).await;
    end_charters(db).await;
    settle_teams(db, config).await;
    promote_waiting_edge(db).await;
    resume_and_dispatch_edge(db).await;
    swept
}

/// Teams that asked to hear once settle here when no finished turn did it (the last worker was
/// stopped or exited), get their roll-up note and the owner's one card, and have their finished
/// workers closed after the settle grace. Cheap when no team asked: one query.
async fn settle_teams(db: &Database, config: &HqConfig) {
    let (_, _, close_secs) = config.agent_host.settle();
    hq_tools::team_rollup::pass(&Arc::new(db.clone()), &config.vault_path, close_secs).await;
}

/// Moves `hq-edge` work that stopped for a build only the owner's computer can run onto a paired
/// computer as soon as one answers with a usable coding lane (`edge::escalate`). Cheap when
/// nothing waits: one query. A failure is logged and costs the sweep nothing.
async fn promote_waiting_edge(db: &Database) {
    let db = Arc::new(db.clone());
    let esc = hq_tools::harness_session::edge::escalate::LiveEscalator { db: db.clone() };
    match hq_tools::harness_session::edge::escalate::promote_waiting(&db, &esc).await {
        Ok(done) if done.is_empty() => {}
        Ok(done) => tracing::info!(
            sessions = done.len(),
            "session-supervisor: hq-edge work promoted or paused"
        ),
        Err(e) => tracing::warn!(error = %e, "session-supervisor: hq-edge promotion failed"),
    }
}

/// Picks up `hq-edge` sessions a restart cut off (from their checkpoint, not a fresh clone) and
/// starts the requests queued while the machine was offline once the network answers. Cheap when
/// there is nothing to do: two queries.
async fn resume_and_dispatch_edge(db: &Database) {
    let db = Arc::new(db.clone());
    let (resumed, started) = hq_tools::harness_session::edge::sweep(&db).await;
    if !(resumed.is_empty() && started.is_empty()) {
        tracing::info!(
            resumed = resumed.len(),
            dispatched = started.len(),
            "session-supervisor: hq-edge sessions resumed or dispatched"
        );
    }
}

/// Gives the agents the owner runs by hand in desktop panes their registry rows and identities
/// (`harness_session::desktop_adopt`). Rides this tick, which already polls hosts on a timer, and
/// is a no-op on a machine with no desktop terminals. A failure is logged and costs nothing else.
async fn adopt_desktop_panes(db: &Database) {
    let db = Arc::new(db.clone());
    let swept =
        tokio::task::spawn_blocking(move || hq_tools::harness_session::desktop_adopt::sweep(&db))
            .await;
    match swept {
        Ok(Ok(report)) if !(report.created.is_empty() && report.settled.is_empty()) => {
            tracing::info!(
                created = report.created.len(),
                settled = report.settled.len(),
                "session-supervisor: desktop panes reconciled"
            );
        }
        Ok(Ok(_)) => {}
        Ok(Err(e)) => tracing::debug!(error = %e, "session-supervisor: desktop panes not read"),
        Err(e) => tracing::warn!(error = %e, "session-supervisor: desktop pane sweep failed"),
    }
}

/// A failure here is logged and never costs the sweep that follows it.
async fn apply_sandbox_answers(db: &Database) {
    let db = Arc::new(db.clone());
    let applied = tokio::task::spawn_blocking(move || {
        hq_tools::harness_session::sandbox_request::apply_owner_answers(&db)
    })
    .await;
    if let Err(e) = applied.map_err(anyhow::Error::from).and_then(|r| r) {
        tracing::warn!(error = %e, "session-supervisor: sandbox access answers not applied");
    }
}

/// Pushes a workflow change the owner allowed on its card. A failure is logged and costs nothing
/// else; the yes stays and the push is tried again.
async fn apply_workflow_answers(db: &Database) {
    let db = Arc::new(db.clone());
    if let Err(e) = hq_tools::harness_session::publish_workflows::apply_owner_answers(db).await {
        tracing::warn!(error = %e, "session-supervisor: workflow push answers not applied");
    }
}

/// Carries out what the owner answered to a helper's `command_request`, so the helper and whoever
/// asked for it hear the answer without calling again. A failure is logged and costs nothing else.
async fn apply_command_answers(db: &Database) {
    let db = Arc::new(db.clone());
    let applied = tokio::task::spawn_blocking(move || {
        hq_tools::harness_session::command_request::apply_owner_answers(&db)
    })
    .await;
    if let Err(e) = applied.map_err(anyhow::Error::from).and_then(|r| r) {
        tracing::warn!(error = %e, "session-supervisor: command request answers not applied");
    }
}

/// Tells helpers what the owner said to a browser test they wait to start.
async fn tell_waiting_testers(db: &Database) {
    let db = db.clone();
    let told = tokio::task::spawn_blocking(move || hq_tools::e2e::answers::tell_waiting(&db)).await;
    if let Err(e) = told.map_err(anyhow::Error::from).and_then(|r| r) {
        tracing::warn!(error = %e, "session-supervisor: browser test answers not told");
    }
}

/// Ends the job cards whose time ran out and stops their running helpers (the time limit of a card
/// is enforced here, not by the helper's own say-so). A failure is logged and never costs the sweep.
async fn end_job_cards(db: &Database) {
    let db = Arc::new(db.clone());
    let swept = tokio::task::spawn_blocking(move || {
        hq_tools::harness_session::job_card::sweep(&db, chrono::Utc::now().timestamp())
    })
    .await;
    match swept {
        Ok(s) if s.cards == 0 && s.stopped.is_empty() => {}
        Ok(s) => tracing::info!(
            cards = s.cards,
            stopped = s.stopped.len(),
            "session-supervisor: job cards ended"
        ),
        Err(e) => tracing::warn!(error = %e, "session-supervisor: job card sweep failed"),
    }
}

/// Ends the charters whose time ran out and raises the owner's brief for every charter that ended
/// lately (once each: the item carries the charter's id). A failure is logged and costs nothing.
async fn end_charters(db: &Database) {
    let db = Arc::new(db.clone());
    let swept = tokio::task::spawn_blocking(move || {
        let now = chrono::Utc::now().timestamp();
        hq_db::charters::sweep_expired(&db, now)?;
        let since = now - 24 * 3600;
        let ended = hq_db::charters::ended_since(&db, since)?;
        for row in &ended {
            hq_tools::charter::tell_owner(&db, row, now);
        }
        anyhow::Ok(ended.len())
    })
    .await;
    match swept {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => tracing::warn!(error = %e, "session-supervisor: charter sweep failed"),
        Err(e) => tracing::warn!(error = %e, "session-supervisor: charter sweep failed"),
    }
}

/// Ends the approvals that ran out or were switched off in the config. A session still running is
/// stopped (a sandbox cannot be applied to a live process); it stays resumable and comes back
/// sandboxed, and the owner is told. A failure is logged and never costs the sweep.
async fn end_unsandboxed(db: &Database, config: &HqConfig) {
    let db = Arc::new(db.clone());
    let cfg = config.agent_host.clone();
    let swept = tokio::task::spawn_blocking(move || {
        let now = chrono::Utc::now().timestamp();
        let ended = hq_tools::harness_session::unsandboxed::sweep(&db, &cfg, now);
        for e in ended.iter().filter(|e| e.stopped) {
            hq_tools::harness_session::unsandboxed::tell_ended(&db, e);
        }
        ended.len()
    })
    .await;
    match swept {
        Ok(0) => {}
        Ok(n) => tracing::info!(count = n, "session-supervisor: unsandboxed approvals ended"),
        Err(e) => tracing::warn!(error = %e, "session-supervisor: unsandboxed sweep failed"),
    }
}

/// How one sweep treats its hosts.
struct Sweep {
    /// Time the hosts get in total.
    host_budget: Duration,
    /// How long a host with sessions may stay silent before the alert; `None` never alerts.
    unreachable_after: Option<Duration>,
    /// How long a block handed to a driving chat may stand before the owner hears of it.
    driver_grace: Duration,
    /// The quiet-fleet rules; `FleetQuiet::off()` keeps an item for every prompt and finish.
    fleet: FleetQuiet,
    /// How long a live session's screen may stand still before it counts as stuck; `None` is off.
    stall_after: Option<Duration>,
    /// The config lane failover reads (routing, quota, `agent_host.failover`); `None` leaves a
    /// failed helper to the owner, as before.
    config: Option<Arc<HqConfig>>,
    /// What the sweep knows of the network, for helpers whose connection dropped.
    link: network::Link,
}

impl Sweep {
    #[cfg(test)]
    fn within(host_budget: Duration) -> Self {
        Sweep {
            host_budget,
            unreachable_after: None,
            driver_grace: Duration::ZERO,
            fleet: FleetQuiet::off(),
            stall_after: None,
            config: None,
            link: network::Link::real(),
        }
    }
}

fn summarizer_for(config: &HqConfig) -> Option<Summarizer> {
    config
        .relay
        .summarize_session_exits
        .then(|| llm_summarizer(config.relay.session_exit_summary_timeout_secs))
}

/// What the sweep read of one live session.
struct Seen<'a> {
    agent: &'a AgentInfo,
    screen: &'a str,
    /// The supervisor just dismissed a known prompt on it.
    dismissed: bool,
    /// The commit its folder is at, for a finished writer.
    head: Option<&'a GitHead>,
    /// What the host found for the files its task names.
    files: Option<&'a [hq_host::FileFact]>,
}

/// Store a live session's screen, keep its resume token current, and alert
/// once when it blocks on a dialog.
async fn sweep_alive(
    db: &Database,
    row: &registry::HarnessSessionRow,
    seen: Seen<'_>,
    resolve: &HostResolver,
    sweep: &Sweep,
) -> bool {
    let (driver_grace, fleet) = (sweep.driver_grace, &sweep.fleet);
    let Seen {
        agent,
        screen,
        dismissed,
        head,
        files,
    } = seen;
    let db_arc = Arc::new(db.clone());
    // The previous sweep saw it blocked and this one does not: how long it waited.
    if row.last_agent_status.as_deref() == Some(AgentStatus::Blocked.as_str())
        && agent.status != AgentStatus::Blocked
    {
        let id = row.id.clone();
        let waited = db
            .with_conn(move |c| hq_db::session_events::blocked_for_ms(c, &id))
            .ok()
            .flatten();
        record_event(
            db,
            &row.id,
            "unblocked",
            serde_json::json!({ "blocked_ms": waited, "status": agent.status.as_str() }),
        );
        clear_blocked_alerts(db, &row.id);
    }
    let (id, status) = (row.id.clone(), agent.status.as_str());
    if let Err(e) = db.with_conn(move |c| registry::set_seen(c, &id, status)) {
        tracing::warn!(session = %row.id, error = %e, "session-supervisor: status store failed");
    }
    if !screen.trim().is_empty() {
        let _ = hq_tools::harness_session::harvest_resume_token(&db_arc, &row.id, screen);
        let (id, snapshot) = (row.id.clone(), last_lines(screen, SNAPSHOT_LINES));
        if let Err(e) = db.with_conn(move |c| registry::set_last_snapshot(c, &id, &snapshot)) {
            tracing::warn!(session = %row.id, error = %e, "session-supervisor: snapshot store failed");
        }
    }
    // A dropped connection reads as a finished turn: held and retried, never told as done.
    if network::hold_live(db, row, agent, screen, (&sweep.link, resolve)).await {
        return true;
    }
    match agent.status {
        // Only the survey's own block is silenced. A finished turn always alerts: it carries
        // the driver's wake, and a state change after the keypress must not lose it.
        AgentStatus::Blocked if dismissed => {}
        AgentStatus::Blocked => {
            let rule = fleet.block_rule(db, row, driver_grace);
            let lanes = (sweep.config.as_deref(), resolve);
            alert_blocked(db, row, agent, screen, lanes, rule).await
        }
        AgentStatus::Done => {
            let lanes = (sweep.config.as_deref(), resolve);
            alert_finished(db, row, agent, screen, (head, files), fleet, lanes).await
        }
        _ => {}
    }
    false
}

/// Answer a known harmless prompt (Claude Code's feedback survey) in a Drive-on session with a
/// fixed key. Observe-only sessions are never typed into. True when a key was sent, so the
/// caller does not alert about a prompt that is already gone.
async fn dismiss_survey(
    db: &Database,
    row: &registry::HarnessSessionRow,
    screen: &str,
    working: bool,
    resolve: &HostResolver,
) -> bool {
    use hq_tools::harness_session::dismiss::{Outcome, PressError, dismiss_known_prompt};
    if working || !row.drive || row.owner_thread.is_none() || screen.is_empty() {
        return false;
    }
    let (db2, row2, screen2, resolve2) =
        (db.clone(), row.clone(), screen.to_string(), resolve.clone());
    let outcome = tokio::task::spawn_blocking(move || {
        let host = (resolve2.as_ref())(&row2.host)
            .map(|h| h.with_command_timeout_dyn(DISMISS_HOST_TIMEOUT));
        let (reread_host, press_host) = (host.as_ref().ok().cloned(), host.as_ref().ok().cloned());
        let target = row2.agent_name.clone();
        let reread_target = target.clone();
        dismiss_known_prompt(
            &db2,
            &row2,
            &screen2,
            working,
            move || {
                let raw = reread_host?.read(&reread_target, SNAPSHOT_LINES).ok()?;
                Some(clean_pty_text(&raw))
            },
            move |keys| {
                let host = press_host.ok_or(PressError::NotSent)?;
                host.send_keys(&target, keys).map_err(|e| {
                    // An answer from the host means it refused the keys; silence or a lost
                    // connection may still have delivered them.
                    if e.is_unreachable() {
                        PressError::MaybeSent
                    } else {
                        PressError::NotSent
                    }
                })
            },
        )
    })
    .await
    .unwrap_or(Outcome::Untouched);
    match outcome {
        Outcome::Dismissed { first } => {
            tracing::info!(session = %row.id, "session-supervisor: dismissed the feedback survey");
            if first {
                record_on_task(db, row, Event::PromptDismissed);
            }
            true
        }
        Outcome::CapReached => {
            notify_dismiss_cap(
                db,
                row,
                "showed the same known prompt more than the allowed number of times",
            );
            false
        }
        Outcome::Stuck => {
            notify_dismiss_cap(
                db,
                row,
                "kept showing a known prompt that did not close after the key was sent",
            );
            false
        }
        Outcome::Failed | Outcome::Untouched => false,
    }
}

/// Types the next message another agent left for this session into it, when it
/// is idle. One per sweep: the agent finishes a turn, and the idle event that
/// follows delivers the next.
async fn deliver_messages(db: &Database, row: &registry::HarnessSessionRow, agent: &AgentInfo) {
    let category =
        hq_tools::harness_session::category_of(&row.harness).unwrap_or(HarnessCategory::Coding);
    if !hq_tools::a2a::can_receive_agent(agent, category) {
        return;
    }
    let (db_arc, id, agent) = (Arc::new(db.clone()), row.id.clone(), agent.clone());
    let delivered = tokio::task::spawn_blocking(move || {
        hq_tools::a2a::deliver_to(&db_arc, &id, &agent, category)
    })
    .await;
    match delivered {
        Ok(Ok(Some(message))) => {
            tracing::info!(session = %row.id, message, "session-supervisor: delivered an agent message");
        }
        Ok(Ok(None)) => {}
        Ok(Err(e)) => {
            tracing::warn!(session = %row.id, error = %e, "session-supervisor: could not deliver a message");
        }
        Err(e) => {
            tracing::warn!(session = %row.id, error = %e, "session-supervisor: delivery task failed");
        }
    }
}

/// Keeps a session resumable into its own conversation: stores the id the
/// agent's hooks reported and, when it is new, gives the host the matching
/// restart command. The id is kept even when the host could not be told: HQ's own resume uses it.
async fn keep_resume_current(
    db: &Database,
    row: &registry::HarnessSessionRow,
    agent: &AgentInfo,
    resolve: &HostResolver,
) {
    let db_arc = Arc::new(db.clone());
    match hq_tools::harness_session::record_agent_session_id(&db_arc, row, agent) {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => {
            tracing::warn!(session = %row.id, error = %e, "session-supervisor: conversation id store failed");
            return;
        }
    }
    let Ok(host) = (resolve.as_ref())(&row.host) else {
        return;
    };
    let (row_c, agent_c) = (row.clone(), agent.clone());
    let refreshed = tokio::task::spawn_blocking(move || {
        hq_tools::harness_session::refresh_restart_command(&db_arc, &host, &row_c, &agent_c)
    })
    .await;
    match refreshed {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            tracing::warn!(session = %row.id, error = %e, "session-supervisor: restart command not updated");
        }
        Err(e) => {
            tracing::warn!(session = %row.id, error = %e, "session-supervisor: restart command task failed");
        }
    }
}

/// What one sweep holds while it goes through its sessions.
struct Look {
    db: Arc<Database>,
    phase: HostPhase,
    resolve: HostResolver,
    sweep: Sweep,
    summarizer: Option<Summarizer>,
    summary_deadline: Instant,
}

/// Runs `work` as a task of its own and waits for it. The scheduler drops a sweep that runs past
/// its timeout, at whatever step it has reached. An exit or a finished turn is claimed in the
/// registry before it is acted on, so a drop in between would lose it for good: no restart, no
/// word to the task, the chat or the owner. A task outlives the sweep that waits for it.
async fn to_the_end<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    tokio::spawn(work).await?
}

impl Look {
    /// Acts on what the hosts said about one session, and returns it when it is alive.
    async fn follow(
        &self,
        row: registry::HarnessSessionRow,
    ) -> Result<Option<(registry::HarnessSessionRow, AgentInfo)>> {
        let (db, phase, resolve, sweep) = (&*self.db, &self.phase, &self.resolve, &self.sweep);
        match liveness(&phase.polled, &row) {
            Liveness::HostUnreachable(detail) => {
                tracing::debug!(session = %row.id, host = %row.host, %detail, "session-supervisor: host unreachable, session left as is");
                Ok(None)
            }
            Liveness::Alive(agent) => {
                let screen = phase.screens.get(&row.id).map_or("", String::as_str);
                let dismissed = dismiss_survey(
                    db,
                    &row,
                    screen,
                    matches!(agent.status, AgentStatus::Working),
                    resolve,
                )
                .await;
                let head = phase.heads.get(&row.id);
                let seen = Seen {
                    agent: &agent,
                    screen,
                    dismissed,
                    head,
                    files: phase.files.get(&row.id).map(Vec::as_slice),
                };
                let held = sweep_alive(db, &row, seen, resolve, sweep).await;
                // A helper waiting for its connection is not stuck. A screen that could not be
                // read this time says nothing, and must not start its stall clock again.
                if !held && phase.screens.contains_key(&row.id) {
                    stall::check(
                        db,
                        &row,
                        &agent,
                        screen,
                        sweep.stall_after,
                        sweep.config.as_deref(),
                        resolve,
                    )
                    .await;
                }
                keep_resume_current(db, &row, &agent, resolve).await;
                Ok(Some((row, *agent)))
            }
            Liveness::Gone => {
                self.ended(row).await?;
                Ok(None)
            }
        }
    }

    /// A session whose agent is gone: its last screen is kept, its exit claimed, and then it is
    /// moved, held, started again or told, in that order.
    async fn ended(&self, row: registry::HarnessSessionRow) -> Result<()> {
        let (db, phase, resolve, sweep) = (&*self.db, &self.phase, &self.resolve, &self.sweep);
        let db_arc = self.db.clone();
        let (summarizer, summary_deadline) = (self.summarizer.as_ref(), self.summary_deadline);

        // A pane whose process ended keeps its final screen until it is closed:
        // store it as the last snapshot, then close the pane so the host does not
        // fill up with dead runs. Only then is the exit claimed below.
        let exited = exited_pane(&phase.polled, &row);
        if exited.is_some() {
            if let Some(screen) = phase.screens.get(&row.id).filter(|s| !s.trim().is_empty()) {
                let (id, snapshot) = (row.id.clone(), last_lines(screen, SNAPSHOT_LINES));
                if let Err(e) =
                    db.with_conn(move |c| registry::set_last_snapshot(c, &id, &snapshot))
                {
                    tracing::warn!(session = %row.id, error = %e, "session-supervisor: final snapshot store failed");
                }
            }
            close_exited_pane(&row, exited.as_ref(), resolve);
        }
        // Claim the transition inside the UPDATE. Two overlapping sweeps would
        // otherwise both see `running` and both notify.
        let id = row.id.clone();
        if !db.with_conn(move |c| registry::set_status_exited_if_running(c, &id))? {
            return Ok(());
        }
        let token = row.resume_token.clone();
        tracing::info!(session = %row.id, harness = %row.harness, "session-supervisor: marked exited");
        // A session that is gone has no prompt left to answer.
        let _ = hq_db::dialog_alerts::end_session(db, &row.id);
        stall::forget(&row.id);
        record_event(
            db,
            &row.id,
            "exited",
            serde_json::json!({ "exit_code": exited.as_ref().and_then(|a| a.exit_code) }),
        );
        // A helper that died at a sign-in, limit or sandbox failure having changed nothing is
        // started again on the next lane, with no word to the owner unless that fails.
        if let Some(failure) = phase
            .screens
            .get(&row.id)
            .and_then(|screen| hq_tools::harness_session::failover::classify(screen))
            && matches!(
                failover::try_move(db, sweep.config.as_deref(), &row, &failure, resolve).await,
                failover::Tried::Moved | failover::Tried::Pending
            )
        {
            return Ok(());
        }
        // A helper whose connection dropped is held, not finished: no exit is told to its task,
        // chat, the review pipeline or the owner until it is parked.
        if network::on_exit(
            db,
            &row,
            phase.screens.get(&row.id).map_or("", String::as_str),
        ) {
            return Ok(());
        }
        // A helper lost with its computer's power or network is started again where it left off.
        if power_cut::try_resume(db, &row).await {
            return Ok(());
        }
        hq_tools::harness_session::policy::post_summary(&db_arc, &row);
        // Before the summarizer: the daemon may kill this sweep at its timeout,
        // and the claim above means no later sweep would record the exit.
        // A stack specialist's run is over when its process ends. Its exit code
        // says how: zero is a finished run, anything else a crash. A host that
        // reports no code (or a pane already gone) falls back to the screen:
        // output means a run, nothing means a crash.
        let event = if row.origin == registry::ORIGIN_STACK {
            match exited.as_ref().and_then(|a| a.exit_code) {
                Some(0) => Event::RunEnded,
                Some(_) => Event::RunFailed,
                None if final_output(&db_arc, &row.id).is_some() => Event::RunEnded,
                None => Event::RunFailed,
            }
        } else {
            Event::Exited
        };
        let link = record_on_task(db, &row, event);
        // What it left behind, from facts HQ read: the last commit noted, and the files its task
        // names if the host could still look at its folder.
        hq_tools::harness_session::finish_record::note_undelivered(db, Some(&row.id));
        hq_tools::harness_session::finish_record::write(
            db,
            &row,
            hq_tools::harness_session::finish_record::When::Exit,
            &hq_tools::harness_session::finish_record::Observed {
                files: phase.files.get(&row.id).map(Vec::as_slice),
                ..Default::default()
            },
        );
        // A worktree with nothing uncommitted goes; one with changes stays, and the message says where.
        let worktree = match (resolve.as_ref())(&row.host) {
            Ok(host) => {
                let (db2, id) = (db_arc.clone(), row.id.clone());
                tokio::task::spawn_blocking(move || checkout::release(&db2, &host, &id))
                    .await
                    .ok()
                    .flatten()
            }
            Err(_) => None,
        };
        let worktree_line = worktree_line(worktree.as_ref());
        // Sessions started for one that ended on its own stop with it too.
        let stopped = hq_tools::harness_session::stop_children(&db_arc, &row.id);
        if !stopped.is_empty() {
            tracing::info!(session = %row.id, ?stopped, "session-supervisor: stopped the children of an exited session");
        }
        // A delegated session tells whoever delegated it.
        let last_output = final_output(&db_arc, &row.id).unwrap_or_default();
        if let Err(e) = hq_tools::a2a::report_to_parent(db, &row, "exited", &last_output) {
            tracing::warn!(session = %row.id, error = %e, "session-supervisor: could not report to the parent");
        }
        alerts::report_to_observers(db, &row, "exited", "exited", &last_output);
        if hand_to_chat(db, &row, WAKE_EXITED) {
            return Ok(());
        }
        let task_line = task_line(link.as_ref());

        let label = session_label(&row);
        let output = final_output(&db_arc, &row.id);
        // Two limits, different jobs: the summarizer caps a single call at the
        // configured timeout, and what is left of the sweep budget caps how
        // long this exit may hold up the ones behind it.
        let budget_left = summary_deadline.saturating_duration_since(Instant::now());
        let summary = match (summarizer, &output) {
            (Some(summarize), Some(text)) if budget_left >= MIN_SUMMARY_BUDGET => {
                let excerpt = tail_excerpt(text, MAX_TAIL_BYTES);
                let call = (**summarize)(excerpt.clone());
                match tokio::time::timeout(budget_left, call).await {
                    Ok(Ok(summary)) => {
                        shadow_summary(db, &excerpt, &summary);
                        Some(summary)
                    }
                    Ok(Err(e)) => {
                        tracing::warn!(session = %row.id, error = %e, "session-supervisor: summary failed, sending raw output");
                        None
                    }
                    Err(_) => {
                        tracing::warn!(session = %row.id, "session-supervisor: sweep summary budget spent, sending raw output");
                        None
                    }
                }
            }
            _ => None,
        };
        let output_block = match (summary, output) {
            (Some(summary), _) => summary,
            (None, Some(text)) => format!(
                "Final output:\n{OUTPUT_OPEN}\n{}\n{OUTPUT_CLOSE}",
                tail_excerpt(&text, MAX_TAIL_BYTES)
            ),
            (None, None) => "Final output: no output was captured for this session.".to_string(),
        };

        let exit_code = exited.as_ref().and_then(|a| a.exit_code);
        let body = format!(
            "{}{output_block}\n\nSession `{}` ({}) exited. Resume token {}.\nContinue it with `harness_session_resume` on session `{}`.{task_line}{worktree_line}",
            exit_header(&row, exit_code),
            row.id,
            row.harness,
            if token.is_some() {
                "saved"
            } else {
                "not found"
            },
            row.id
        );
        let failed = exit_code.is_some_and(|code| code != 0);
        if sweep.fleet.digest_on() && !failed && !exit_interrupts(link.as_ref()) {
            // A quiet exit is counted in the day's digest, not given a row of its own.
            refresh_digest(db);
            return Ok(());
        }
        // An exit that left its task blocked needs the owner; any other exit is news.
        let kind = if exit_interrupts(link.as_ref()) {
            ValueKind::ActionNeeded
        } else {
            ValueKind::Fyi
        };
        let item = ValueItem::new(
            "session-supervisor",
            kind,
            format!("Helper '{label}' ended"),
            body,
        )
        .with_dedup_key(format!("session-exit-{}", row.id));
        let _ = hq_db::value_items::emit(db, &item);
        Ok(())
    }
}

async fn supervise(
    db: &Database,
    summarizer: Option<&Summarizer>,
    resolve: HostResolver,
    sweep: Sweep,
) -> Result<()> {
    let db_arc = Arc::new(db.clone());
    // A helper that was driven, ended and came back running must not be left unlistened to.
    match db.with_conn(registry::restore_lost_drives) {
        Ok(back) => {
            for id in back {
                tracing::info!(session = %id, "session-supervisor: a resumed session is driven again");
            }
        }
        Err(e) => tracing::warn!(error = %e, "session-supervisor: could not restore Drive"),
    }
    // Drive a guard switched off for the task's state comes back when the task does.
    match db.with_conn(registry::restore_drives_after_task_resumed) {
        Ok(back) => {
            for id in back {
                tracing::info!(session = %id, "session-supervisor: its task is back in progress, Drive is on again");
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "session-supervisor: could not restore Drive for a resumed task")
        }
    }
    // A failover move that was cut off is finished or reported before this sweep's work.
    let (move_db, cfg, hosts) = (db.clone(), sweep.config.clone(), resolve.clone());
    to_the_end(async move {
        failover::recover_interrupted(&move_db, cfg.as_deref(), &hosts).await;
        Ok(())
    })
    .await?;
    // Messages that can no longer arrive (older than their 24 hours) are told to their senders.
    hq_tools::harness_session::finish_record::note_undelivered(db, None);
    let running = db.with_conn(|c| registry::list(c, Some(registry::STATUS_RUNNING), 100))?;
    let (rows, resolver, host_budget) = (running.clone(), resolve.clone(), sweep.host_budget);
    let tracked: HashSet<String> = running
        .iter()
        .filter(|r| checkout::tracked(&db_arc, &r.id))
        .map(|r| r.id.clone())
        .collect();
    let sweep_db = Arc::new(db.clone());
    let phase = tokio::task::spawn_blocking(move || {
        gather_hosts(&sweep_db, &rows, &resolver, host_budget, &tracked)
    })
    .await?;
    hosts::watch_hosts(
        db,
        &phase.polled,
        &running,
        sweep.unreachable_after,
        chrono::Utc::now().timestamp(),
    );
    let look = Arc::new(Look {
        db: db_arc,
        phase,
        resolve,
        sweep,
        summarizer: summarizer.cloned(),
        // Started after the host phase so a slow host cannot spend the summaries' time.
        summary_deadline: Instant::now() + SUMMARY_SWEEP_BUDGET,
    });
    // Sessions seen alive this sweep, for message delivery once every report
    // (a child finishing, for instance) has been queued.
    let mut alive: Vec<(registry::HarnessSessionRow, AgentInfo)> = Vec::new();
    for row in running {
        let (look, id) = (look.clone(), row.id.clone());
        match to_the_end(async move { look.follow(row).await }).await {
            Ok(Some(seen)) => alive.push(seen),
            Ok(None) => {}
            Err(e) => {
                tracing::error!(session = %id, error = %e, "session-supervisor: one session's sweep failed");
            }
        }
    }

    let (net_db, link) = (db.clone(), look.sweep.link.clone());
    if let Err(e) = to_the_end(async move {
        network::resume_exited(&net_db, &link).await;
        Ok(())
    })
    .await
    {
        tracing::error!(error = %e, "session-supervisor: held helpers not looked at");
    }
    for (row, agent) in &alive {
        deliver_messages(db, row, agent).await;
    }
    // The registry's `last_seen_at` is fresh now, which is what the inbox tidy waits for.
    hq_db::inbox_tidy::mark_supervisor_swept();
    Ok(())
}

mod alerts;
mod failover;
#[cfg(test)]
#[cfg(unix)]
mod failover_tests;
mod hosts;
mod network;
#[cfg(test)]
#[cfg(unix)]
mod network_tests;
mod power_cut;
mod stall;
#[cfg(test)]
#[cfg(unix)]
mod tests;
mod text;

use alerts::*;
use text::*;
