//! Daemon scheduler — interval-based task execution that sleeps until the next deadline.
//!
//! Phase 1 hardening (inspired by Claude Code's Kairos daemon):
//! - Instance lock: prevents double-fire from concurrent daemons
//! - Graceful shutdown: clean exit via ShutdownSignal with status update
//! - Task timeouts: hung tasks get killed, tick continues

pub mod helpers;
mod job_record;
mod last_runs;
mod note_repair;
mod schedule;
pub mod tasks_periodic;
pub mod tasks_slow;
#[cfg(target_os = "linux")]
mod unit_env_check;

use anyhow::{Context, Result};
use hq_agent::shutdown::ShutdownSignal;
use hq_core::config::{EmbeddingProvider, HqConfig};
use hq_daemon::instance_lock::DaemonLock;
use hq_daemon::task_state::TaskState;
use hq_db::Database;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, info, warn};

use helpers::ensure_dir;
use schedule::Every;

// ─── DaemonTask definition ───────────────────────────────────

pub struct DaemonTask {
    pub name: &'static str,
    pub interval: Duration,
    pub timeout: Duration,
    pub last_run: tokio::time::Instant,
    pub run_count: u64,
    pub error_count: u64,
    pub timeout_count: u64,
    /// Runs that did no work because nothing is configured for this task to
    /// act on (e.g. no email backend declared) — distinct from `error_count`,
    /// which is for a run that actually failed. See `TaskUnconfigured`.
    pub skipped_count: u64,
    pub last_error: Option<String>,
    /// A due time that replaces `last_run + interval` while it is set, for a task whose next
    /// work is in the database (a reminder). Cleared when the task runs.
    pub deadline: Option<tokio::time::Instant>,
    /// When it last ran by the wall clock (epoch seconds, 0 for never). `last_run` stands still
    /// while a phone sleeps, so it cannot say whether the task ran since a time on the calendar.
    pub last_run_ts: i64,
}

impl DaemonTask {
    /// When this task is next due.
    pub fn due_at(&self) -> tokio::time::Instant {
        self.deadline.unwrap_or(self.last_run + self.interval)
    }

    /// Whether it is due now, or close enough to share this wake.
    pub fn is_due(&self, now: tokio::time::Instant) -> bool {
        self.due_at() <= now + schedule::SLACK
    }

    pub fn new(name: &'static str, interval: Duration, timeout: Duration) -> Self {
        Self {
            name,
            interval,
            timeout,
            // In the past, so it fires on the first tick; `last_runs::resume` moves the long ones.
            last_run: tokio::time::Instant::now() - interval - Duration::from_secs(1),
            run_count: 0,
            error_count: 0,
            timeout_count: 0,
            skipped_count: 0,
            last_error: None,
            deadline: None,
            last_run_ts: 0,
        }
    }

    /// Convenience: create with default timeout based on interval tier.
    pub fn with_default_timeout(name: &'static str, interval: Duration) -> Self {
        let timeout = hq_core::middleware::default_timeout_for_interval(&interval);
        Self::new(name, interval, timeout)
    }

    /// Create with a startup delay so the first run happens after `startup_delay` rather than immediately.
    /// Useful for Ollama-heavy tasks that would otherwise all load models simultaneously on daemon start.
    pub fn delayed(name: &'static str, interval: Duration, startup_delay: Duration) -> Self {
        let timeout = hq_core::middleware::default_timeout_for_interval(&interval);
        Self {
            name,
            interval,
            timeout,
            last_run: tokio::time::Instant::now() - interval + startup_delay,
            run_count: 0,
            error_count: 0,
            timeout_count: 0,
            skipped_count: 0,
            last_error: None,
            deadline: None,
            last_run_ts: 0,
        }
    }
}

/// Sentinel error a task returns to report "did no work because nothing is
/// configured for it to act on" — distinct from a real failure. The daemon
/// tick loop downcasts for this instead of counting it as `error_count`.
#[derive(Debug)]
pub struct TaskUnconfigured(pub String);

impl std::fmt::Display for TaskUnconfigured {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for TaskUnconfigured {}

// ─── Main daemon loop ────────────────────────────────────────

/// How often to check for config changes (seconds).
const CONFIG_RELOAD_INTERVAL_SECS: u64 = 60;

/// How often `DAEMON-STATUS.md` and `_system/.daemon-metrics.json` are rewritten (seconds). They
/// used to be rewritten on every 5 second tick: about 12 KB a time, 140 KB a minute, forever, and
/// `DAEMON-STATUS.md` sits in the vault root, so the note watcher indexed it again each time. That
/// is the idle flash wear and battery drain on a phone. Both are read for display only, and a
/// minute-old report is as useful as a 5 second old one.
const STATUS_WRITE_INTERVAL_SECS: u64 = 60;

/// How often the daemon touches its lock file to show it is alive (seconds). The lock goes stale
/// after five minutes (`instance_lock`), so a minute leaves four missed touches of room. It used
/// to be every 5 second tick, a metadata write to flash all day for nothing.
const LOCK_TOUCH_INTERVAL_SECS: u64 = 60;

pub async fn run_daemon(
    config: &HqConfig,
    vault: Arc<hq_vault::VaultClient>,
    db: Arc<Database>,
    shutdown: ShutdownSignal,
) -> Result<()> {
    let vault_path = vault.vault_path().to_path_buf();
    let started_at = chrono::Utc::now().to_rfc3339();
    let mut config = config.clone();
    let mut reloader = ConfigReloader::new();

    // Prevents double-fire from concurrent daemons.
    let lock = DaemonLock::try_acquire(&vault_path)
        .context("failed to check daemon lock")?
        .context("another daemon is already running — only one instance allowed")?;

    // Keep the keyword index in step with notes edited outside HQ. With the watcher on, it scans
    // once it is listening and then follows edits as they happen; the scheduled sync stays as the
    // safety net. Without it, catch up once now rather than wait out the scheduled task's first
    // delay. Lite keeps the keyword index too, so this sits outside the profile split below.
    let vault_watch = if config.vault_watch.enabled {
        Some(hq_daemon::vault_watch::spawn(
            vault_path.clone(),
            db.clone(),
            config.vault_watch.clone(),
            shutdown.clone(),
        ))
    } else {
        let (vault_path, db) = (vault_path.clone(), db.clone());
        tokio::spawn(async move {
            if let Err(e) = tasks_periodic::run_fts_sync(&vault_path, &db).await {
                warn!(error = %e, "daemon: startup index sync failed");
            }
        });
        None
    };

    // Embeddings follow edits: made when the watcher indexes notes, on a timer otherwise. Lite
    // makes none, and a mobile instance with its data saver on makes them only on the device
    // (`HqConfig::embeds_notes`).
    let embedding_worker = if !config.embeds_notes() {
        None
    } else {
        let changed = vault_watch
            .as_ref()
            .map(|stats| stats.index_changed.clone())
            .unwrap_or_default();
        Some(hq_daemon::embedding_worker::spawn(
            vault_path.clone(),
            db.clone(),
            config.daemon.embedding_provider,
            config.openrouter_api_key.clone(),
            changed,
            shutdown.clone(),
        ))
    };

    if config.profile.is_lite() {
        // Local bookkeeping only; see LITE_DAEMON_TASKS.
        ensure_dir(&vault_path.join("_system"));
    } else {
        run_startup_hooks(&config, &vault_path, &db);
    }
    let mut tasks = scheduled_tasks(&config);
    let mut sleep_clock = last_runs::SleepClock::start();
    let (mut task_state, missed) = load_task_state(&vault_path, &mut tasks, &config);
    job_record::schedule(&db, &tasks);
    let mut status_ticker = Every::secs_first_now(STATUS_WRITE_INTERVAL_SECS);
    let mut lock_ticker = Every::secs(LOCK_TOUCH_INTERVAL_SECS);
    let mut status_files = StatusFiles::default();

    write_cron_schedule(&vault_path, &tasks);
    hq_daemon::run_files::remove_legacy(&vault_path);
    tasks_periodic::mark_daemon_started();
    info!(
        tasks = tasks.len(),
        missed,
        "daemon: scheduler running ({} tasks, sleeping until the next is due, {} missed)",
        tasks.len(),
        missed,
    );

    // A write in this process may move a deadline (a reminder set from chat), so a change wakes
    // the loop to look at them again; nothing else does between deadlines.
    let mut changes = db.changes();
    set_deadlines(&mut tasks, &db);
    loop {
        let wake = schedule::earliest(
            tasks.iter().map(DaemonTask::due_at).chain([
                lock_ticker.next(),
                status_ticker.next(),
                reloader.next(),
            ]),
            tokio::time::Instant::now(),
        );
        tokio::select! {
            _ = tokio::time::sleep_until(wake) => {
                if lock_ticker.fire()
                    && let Err(e) = lock.heartbeat()
                {
                    warn!("daemon: lock heartbeat failed: {e}");
                }
                sleep_clock.catch_up(&mut tasks);
                run_due_tasks(&mut tasks, &mut task_state, &vault_path, &db, &config).await;
                set_deadlines(&mut tasks, &db);
                reloader.poll(&mut config);
                if status_ticker.fire() {
                    job_record::alive(&db);
                    status_files.write(
                        &vault_path,
                        &tasks,
                        &started_at,
                        vault_watch.as_deref(),
                        embedding_worker.as_deref(),
                    );
                }
            }
            _ = changes.wait(Duration::from_secs(86400)) => {
                set_deadlines(&mut tasks, &db);
            }
            _ = shutdown.wait() => {
                info!("daemon: shutdown signal received, cleaning up");
                break;
            }
        }
    }

    task_state.mark_shutdown();
    let _ = task_state.save(&vault_path);
    write_daemon_status_stopped(&vault_path, &tasks, &started_at);
    lock.release();
    info!("daemon: stopped cleanly");
    Ok(())
}

/// The scheduled tasks `profile: lite` keeps: housekeeping on the vault and its database, and the
/// keyword index. None calls a model, reads mail, supervises agent sessions, embeds note text,
/// posts to a relay or asks a provider for usage. Lite also runs none of the startup hooks (the
/// agent-worker loop, the session event loops over remote hosts, decision routes).
const LITE_DAEMON_TASKS: &[&str] = &[
    // Local only: makes and frees one file beside the database, and tells the owner storage is low.
    "disk-reserve",
    // Keeps the keyword index in step with notes edited outside the web app; under Lite the
    // task stops there and embeds nothing.
    "embeddings",
    "vault-health",
    "vault-cleanup",
    "db-vacuum",
    "tool-failure-digest",
    "vault-cap-enforcer",
    "scheduled-offers",
    // Calls no model, so Lite keeps it: a reminder the owner set must still ring.
    "reminders",
    // Also no model: a watch the owner asked for must still be looked at.
    "watchers",
    // No model: Lite has the same bugs and disks to notice.
    "self-watch",
    // No model of HQ's: a schedule the owner switched on, run by helpers on their computers.
    "night-tests",
];

/// Whether the memory-consolidation task may call a model. It sends saved notes out, so it runs
/// only when the owner said so (Settings, or `daemon.memory_consolidation`), and never when
/// `dream.enabled` is false. Read on every run, so a change in Settings needs no restart.
fn memory_consolidation_allowed(config: &HqConfig, db: &Database) -> bool {
    config.dream.enabled
        && hq_db::owner_prefs::memory_consolidation_on(db, config.daemon.memory_consolidation)
}

/// The scheduled tasks `profile: mobile` never runs: only the one that watches the disk, the
/// package caches and `node_modules` of a development machine. The session supervisor and the
/// other host tasks stay, because a phone instance drives coding agents on remote hosts.
const MOBILE_REMOVED_DAEMON_TASKS: &[&str] = &["disk-watchdog"];

/// The tasks a mobile instance also skips while its data saver is on: the ones that call a model
/// or a mail API on a timer, which a metered connection should only pay for when asked. Inbox
/// triage stays with the local embedder, which tags notes on the device without any network.
///
/// `verify-dispatch` is not here on purpose. It reads the config on every tick and does nothing
/// while `tasks.verification.mode` is `off`, so the owner switching verification on (from the
/// chat, with no restart) takes effect on the phone too. It calls a model only when the owner set
/// `reviewer_monthly_ceiling_usd` and starts review helpers only with `reviewer_helpers`; without
/// either, it reads GitHub for evidence and records verdicts.
const MOBILE_DATA_SAVER_REMOVED_DAEMON_TASKS: &[&str] =
    &["memory-consolidation", "inbox-triage", "email-poll"];

/// The tasks a phone runs only while a computer is paired: they supervise coding-agent sessions,
/// ask hosts for usage and builds, dispatch stack work and verify pull requests on one. With
/// none paired each is a wake that finds nothing. Checked when the task falls due, so pairing a
/// computer starts them again within a minute, with no restart.
const MOBILE_NEEDS_HOST_DAEMON_TASKS: &[&str] = &[
    "session-supervisor",
    "stack-dispatch",
    "lane-quotas",
    "harness-usage",
    "verify-dispatch",
    "verify-audit",
    "verify-briefing",
];

/// Whether this hub has a computer paired beyond its own built-in host.
fn any_host_paired() -> bool {
    hq_tools::agent_host::native_host_names().len() > 1
}

/// Sets the due time of the tasks whose next work the database knows, so they run when it is
/// due and not on a timer. Today that is the reminders: the soonest `due_at`, a retry in 30 s for
/// one that failed to ring, and an hour when none is waiting (setting one wakes the daemon).
fn set_deadlines(tasks: &mut [DaemonTask], db: &Database) {
    let now = tokio::time::Instant::now();
    let now_ts = chrono::Utc::now().timestamp();
    for task in tasks.iter_mut().filter(|t| t.name == "reminders") {
        // Not run yet: it is due at once, so a reminder that came due while HQ was down rings now.
        if task.run_count == 0 && task.error_count == 0 && task.skipped_count == 0 {
            continue;
        }
        let next = hq_db::reminders::next_due_at(db).unwrap_or(None);
        task.deadline = Some(now + reminder_wait(next, task.last_run_ts, now_ts));
    }
}

/// How long until the reminders task should look, given the soonest active reminder's time and
/// when the task last looked. One that came due since then rings at once: the timer this wait
/// feeds stands still while a phone sleeps, so the loop can find out late.
fn reminder_wait(next_due_at: Option<i64>, looked_at: i64, now_ts: i64) -> Duration {
    const RETRY: Duration = Duration::from_secs(30);
    const NONE_WAITING: Duration = Duration::from_secs(3600);
    match next_due_at {
        None => NONE_WAITING,
        Some(at) if at <= now_ts && looked_at < at => Duration::ZERO,
        // It was tried and is still active, so try again in a bit.
        Some(at) if at <= now_ts => RETRY,
        Some(at) => Duration::from_secs((at - now_ts) as u64).min(NONE_WAITING),
    }
}

/// The tasks the scheduler runs for `config`.
fn scheduled_tasks(config: &HqConfig) -> Vec<DaemonTask> {
    let mut tasks = default_tasks();
    if config.profile.is_lite() {
        tasks.retain(|t| LITE_DAEMON_TASKS.contains(&t.name));
    } else if config.profile.is_mobile() {
        tasks.retain(|t| !MOBILE_REMOVED_DAEMON_TASKS.contains(&t.name));
    }
    // Outside the edition branch on purpose: the data saver asks only `saves_data`, so it outlives
    // the editions.
    if config.saves_data() {
        let local = config.daemon.embedding_provider == EmbeddingProvider::Local;
        tasks.retain(|t| {
            !MOBILE_DATA_SAVER_REMOVED_DAEMON_TASKS.contains(&t.name)
                || (local && t.name == "inbox-triage")
        });
    }
    tasks
}

/// The config to run with after the file changed: `new` if it may replace `old`, else why not.
/// A running instance does not change edition (restart to do that), a Lite instance does not
/// pick up a setting it would have refused to start with, and a mobile instance does not change
/// its data saver, because the embedding worker and the task list are fixed when the daemon
/// starts and a half-applied switch would keep sending note text after the owner turned it off.
fn accept_reload(
    old: &HqConfig,
    new: HqConfig,
    env: hq_core::config::EnvLookup<'_>,
) -> std::result::Result<HqConfig, String> {
    if new.profile != old.profile {
        return Err("profile changed; restart hq to switch edition".into());
    }
    if new.saves_data() != old.saves_data() {
        return Err("mobile.data_saver changed; restart hq to apply it".into());
    }
    // The embedding worker keeps the provider it started with; a half-applied switch to local
    // would go on sending note text to the remote one.
    if new.daemon.embedding_provider != old.daemon.embedding_provider {
        return Err("daemon.embedding_provider changed; restart hq to apply it".into());
    }
    hq_core::config::enforce_lite(&new, env).map_err(|e| e.to_string())?;
    Ok(new)
}

/// Swaps in a reloaded config if it may replace the running one, and says so either way.
fn apply_reload(
    config: &mut HqConfig,
    loaded: anyhow::Result<HqConfig>,
    env: hq_core::config::EnvLookup<'_>,
) {
    match loaded {
        Err(e) => warn!("daemon: config reload failed: {e}"),
        Ok(new_config) => match accept_reload(config, new_config, env) {
            Ok(accepted) => {
                *config = accepted;
                info!("daemon: config reloaded from disk");
            }
            Err(why) => warn!("daemon: config change ignored, still running the old one: {why}"),
        },
    }
}

/// Hot-reload: reloads the config when its file's mtime changes.
struct ConfigReloader {
    path: std::path::PathBuf,
    mtime: Option<std::time::SystemTime>,
    ticker: Every,
}

impl ConfigReloader {
    fn new() -> Self {
        let path = HqConfig::config_read_path();
        let mtime = file_mtime(&path);
        Self {
            path,
            mtime,
            ticker: Every::secs(CONFIG_RELOAD_INTERVAL_SECS),
        }
    }

    /// When it next looks at the file.
    fn next(&self) -> tokio::time::Instant {
        self.ticker.next()
    }

    fn poll(&mut self, config: &mut HqConfig) {
        if !self.ticker.fire() {
            return;
        }
        let current = file_mtime(&self.path);
        if current == self.mtime {
            return;
        }
        let loaded = HqConfig::load();
        if loaded.is_ok() {
            self.mtime = current;
        }
        apply_reload(config, loaded, &hq_core::config::process_env);
    }
}

fn file_mtime(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

/// One-shot startup work and the loops that run beside the scheduler.
fn run_startup_hooks(config: &HqConfig, vault_path: &Path, db: &Database) {
    ensure_dir(&vault_path.join("_system"));

    note_repair::repair_nested_frontmatter_once(vault_path, db);
    note_repair::refresh_default_soul(vault_path);

    #[cfg(target_os = "linux")]
    unit_env_check::check(db);

    // Merge-safe: never clobbers higher-confidence user or learner values.
    if let Err(e) = hq_daemon::notif_gate::seed_default_notif_traits(vault_path) {
        warn!(error = %e, "notif-gate: seeding defaults failed");
    }

    // Read once: changing `decisions:` needs a daemon restart, unlike the hot-reloaded config.
    hq_llm::decision::init(&config.decisions, vault_path);

    // Before any relay listener can deliver new work: fresh stranded rows get an
    // FYI via the relay mailbox, rows past the age ceiling are interrupted silently.
    match hq_daemon::turn_reconciler::reconcile_stranded_turns(
        db,
        config.relay.background_turn_max_days,
    ) {
        Ok(stats) if stats.stranded > 0 => info!(
            stranded = stats.stranded,
            notified = stats.notified,
            stale = stats.stale,
            "turn-reconciler: stranded background turns marked interrupted"
        ),
        Ok(_) => {}
        Err(e) => warn!(error = %e, "turn-reconciler: startup reconciliation failed"),
    }

    // Its own loop, so slow scheduler tasks (consolidation, embeddings) can't
    // delay inbound event handling; drains the agent-worker mailbox every 20s.
    tokio::spawn(hq_daemon::agent_worker::run_agent_worker_loop(
        vault_path.to_path_buf(),
    ));

    // Wakes the session supervisor on built-in host events; the minute timer
    // stays as the safety net and as the only path for other hosts.
    for host_name in hq_tools::agent_host::native_host_names() {
        tokio::spawn(tasks_periodic::session_events::run_session_event_loop(
            host_name,
            db.clone(),
            config.clone(),
        ));
    }

    // Keeps _system/MACHINE.md current so every system prompt can state which
    // CLIs this host actually has, instead of the agent guessing.
    hq_daemon::spawn_machine_profile_loop(
        vault_path.to_path_buf(),
        hq_daemon::machine_profile::refresh_interval(config.profile.is_mobile()),
    );
}

/// Every scheduled task; the timeout is derived from the interval tier.
fn default_tasks() -> Vec<DaemonTask> {
    vec![
        // Every 1 minute (fast tier — 30s timeout)
        DaemonTask::with_default_timeout("session-supervisor", Duration::from_secs(60)),
        DaemonTask::with_default_timeout("stack-dispatch", Duration::from_secs(60)),
        // Detaches its pass, so the one-minute timeout only covers starting it.
        DaemonTask::with_default_timeout("verify-dispatch", Duration::from_secs(60)),
        DaemonTask::with_default_timeout("copilot-usage", Duration::from_secs(60)),
        // Asks the hosts at `quota.interval_minutes` and, every ten minutes, which build each runs; the
        // scheduler tick only checks the clock.
        DaemonTask::with_default_timeout("lane-quotas", Duration::from_secs(60)),
        DaemonTask::with_default_timeout("subagent-supervisor", Duration::from_secs(60)),
        // Every 5 minutes (periodic tier — 2min timeout)
        DaemonTask::with_default_timeout("heartbeat", Duration::from_secs(300)),
        // Value Bus delivery: rank + deliver pending value items every 5 minutes
        DaemonTask::with_default_timeout("value-bus-deliver", Duration::from_secs(300)),
        // Time-gated fallback for gws-backed companies: /hooks/gmail (Pub/Sub
        // push) is primary but requires one-time external setup
        // (docs/runbooks/gmail-pubsub-ingress.md); this tick covers inboxes
        // without it configured. 15 min, not tighter, to stay light on Gmail
        // API quota — see gmail_ingest::poll_and_enqueue.
        DaemonTask::with_default_timeout("email-poll", Duration::from_secs(900)),
        // Meetings for the briefs (`intake.accounts`). Off until an account is listed.
        DaemonTask::delayed(
            "calendar-pull",
            Duration::from_secs(1800),
            Duration::from_secs(120),
        ),
        // Notes of meetings that ended, after the calendar so it can tell which did.
        DaemonTask::delayed(
            "meeting-notes",
            Duration::from_secs(1800),
            Duration::from_secs(420),
        ),
        // Meetings the owner pressed "Take notes" on, so their minutes are there soon after.
        DaemonTask::delayed(
            "meet-captions",
            Duration::from_secs(300),
            Duration::from_secs(240),
        ),
        // Every 30 minutes — Ollama-heavy tasks staggered to avoid simultaneous model loading at startup
        DaemonTask::delayed(
            "memory-consolidation",
            Duration::from_secs(1800),
            Duration::from_secs(600),
        ),
        DaemonTask::delayed(
            "embeddings",
            Duration::from_secs(1800),
            Duration::from_secs(300),
        ),
        DaemonTask::delayed(
            "inbox-triage",
            Duration::from_secs(1800),
            Duration::from_secs(720),
        ),
        DaemonTask::with_default_timeout("disk-watchdog", Duration::from_secs(21600)),
        // Keeps the safety reserve beside the database made while there is room, and says so, once
        // a day at most, when storage is too low to hold it. Every edition: it is the phone's
        // storage that runs out first.
        DaemonTask::with_default_timeout("disk-reserve", Duration::from_secs(120)),
        // HQ Suite storage: orphan pictures, aged-out originals, the budget (`suite.governor`).
        DaemonTask::with_default_timeout("suite-governor", Duration::from_secs(21600)),
        // Scheduled PDF and PNG snapshots of listed dashboard notes. Off unless
        // `suite.dashboard_refresh.enabled`; wakes often and acts when `every_minutes` have passed.
        DaemonTask::with_default_timeout("suite-dashboard-refresh", Duration::from_secs(600)),
        // Wakes hourly and acts only when `backup.enabled` and the newest backup is old enough.
        // The backup itself runs detached, so the task returns at once however big the vault is.
        DaemonTask::with_default_timeout("backup", Duration::from_secs(3600)),
        DaemonTask::with_default_timeout("usage-ledger", Duration::from_secs(86400)),
        DaemonTask::with_default_timeout("harness-usage", Duration::from_secs(300)),
        // Settle skill outcomes from what happened to the work: a task accepted or reopened,
        // a reviewed run, a corrected note. Cheap, and idempotent.
        DaemonTask::with_default_timeout("skill-outcomes", Duration::from_secs(600)),
        DaemonTask::with_default_timeout("vault-health", Duration::from_secs(21600)),
        DaemonTask::with_default_timeout("memory-forgetting", Duration::from_secs(86400)),
        DaemonTask::with_default_timeout("vault-cleanup", Duration::from_secs(86400)),
        DaemonTask::with_default_timeout("db-vacuum", Duration::from_secs(604800)), // weekly
        DaemonTask::with_default_timeout("vault-cap-enforcer", Duration::from_secs(21600)), // 6 hours
        // Enforce the background-turn age ceiling between restarts (idempotent)
        DaemonTask::with_default_timeout("turn-reconcile", Duration::from_secs(21600)), // every 6h
        // The morning, midday and evening briefs: a clock read every five minutes, work only at a
        // slot's time; `daemon.daily_brief` is the master switch. No model.
        DaemonTask::with_default_timeout("briefs", Duration::from_secs(300)),
        // The week-one review of rules made from a streak of approvals: one question to the owner
        // per rule (keep it for good, or reset it), and a reset for one nobody answered.
        DaemonTask::with_default_timeout("rule-review", Duration::from_secs(3600)),
        // Recurring tool failures from local telemetry, once a week; `daemon.tool_failure_digest`.
        DaemonTask::with_default_timeout("tool-failure-digest", Duration::from_secs(604800)),
        // Offers to set up the free coding helpers on a connected computer that has none;
        // `daemon.helper_setup_offer`. Installs nothing until the owner approves the item.
        DaemonTask::with_default_timeout("helper-setup-offer", Duration::from_secs(1800)),
        // How HQ was used (capabilities, corrections, return), once a week; `daemon.adoption_digest`.
        DaemonTask::with_default_timeout("adoption-digest", Duration::from_secs(604800)),
        // `HQ/Scorecard.md` from local counts, once a day; `daemon.scorecard`.
        DaemonTask::with_default_timeout("scorecard", Duration::from_secs(86400)),
        // How well search finds the notes that answer the owner's own questions, once a week, only
        // with a question sheet; `daemon.vault_score`. Looks hourly so it catches a charger.
        DaemonTask::delayed(
            "vault-score",
            Duration::from_secs(3600),
            Duration::from_secs(2400),
        ),
        // Keeps the section index search answers from. The first build and a large catch-up wait
        // for a charger.
        DaemonTask::delayed(
            "section-index",
            Duration::from_secs(900),
            Duration::from_secs(600),
        ),
        // One item when there is no backup or the newest is over two days old, once a week;
        // `daemon.backup_digest`. Reads the backup folder only.
        DaemonTask::with_default_timeout("backup-digest", Duration::from_secs(604800)),
        // A reminder to review finance rows and import new messages, once a week, only for a
        // person with a ledger; `daemon.finance_nudge`.
        DaemonTask::with_default_timeout("finance-nudge", Duration::from_secs(604800)),
        // Which task each pull request of the owner's repositories belongs to, so work done
        // without a claim is seen; `daemon.outside_work`. Reads GitHub only.
        DaemonTask::delayed(
            "outside-work",
            Duration::from_secs(3600),
            Duration::from_secs(900),
        ),
        // Decisions past their deadline take their default, or are held; see `hq decide`.
        DaemonTask::with_default_timeout("owner-decisions", Duration::from_secs(600)),
        // Stale helper requests leave Needs you (restorable); `daemon.inbox_tidy`.
        // Starts 30 minutes after the daemon and runs only once the supervisor has swept.
        DaemonTask::delayed(
            "inbox-tidy",
            Duration::from_secs(86400),
            Duration::from_secs(1800),
        ),
        // Tasks made in chat that are due today or tomorrow, or overdue; acts in waking hours only.
        DaemonTask::with_default_timeout("due-reminders", Duration::from_secs(3600)),
        // Reminders the owner set: rings the due ones and follows up on nudges; `daemon.reminders`.
        DaemonTask::with_default_timeout("reminders", Duration::from_secs(30)),
        // Watches the owner set up (`watcher`): pages, sites, mail, computers, notes, deadlines.
        DaemonTask::with_default_timeout("watchers", Duration::from_secs(60)),
        // HQ's look at its own bugs, speed and disks (`kept::release`, `kept::room`).
        DaemonTask::with_default_timeout("self-watch", Duration::from_secs(900)),
        // Whether Google still takes the owner's sign-ins; `daemon.google_sign_in_check`.
        DaemonTask::new(
            "google-sign-in-check",
            Duration::from_secs(21600),
            Duration::from_secs(120),
        ),
        // Night testing (`night_tests` in the config, off until the owner lists a repository).
        // A look can start several helpers, and one start may wait minutes at a dialog.
        DaemonTask::new(
            "night-tests",
            Duration::from_secs(600),
            Duration::from_secs(900),
        ),
        // Next steps the owner scheduled, back in their chat at the chosen time.
        DaemonTask::with_default_timeout("scheduled-offers", Duration::from_secs(60)),
        // Links the owner shared, summarised into their notes; `daemon.link_capture`.
        DaemonTask::with_default_timeout("link-capture", Duration::from_secs(120)),
        // One saved note that matches open tasks, chosen on the device; `daemon.collection_tip`.
        DaemonTask::with_default_timeout("collection-tip", Duration::from_secs(604800)),
        // HQ's identity note: rebuilt from the capability list and task counts, plus a weekly
        // digest of what changed; `daemon.identity_note`.
        DaemonTask::with_default_timeout("identity-note", Duration::from_secs(21600)),
        DaemonTask::with_default_timeout("verify-audit", Duration::from_secs(21600)),
        DaemonTask::with_default_timeout("verify-briefing", Duration::from_secs(3600)),
        // Archives old completed tasks when `tasks.auto_archive_after_days` is set; display only.
        DaemonTask::with_default_timeout("task-auto-archive", Duration::from_secs(86400)),
        DaemonTask::with_default_timeout("task-stale-pass", Duration::from_secs(86400)),
        // Quiet to-dos, stuck blocks and finished parents (`tasks.tidy`, report only by
        // default), and the weekly list of what waits on the owner.
        DaemonTask::with_default_timeout("task-tidy", Duration::from_secs(86400)),
        // Says when what a blocked task waits on has happened. It only notices; no model call.
        DaemonTask::with_default_timeout("unblock-watch", Duration::from_secs(3600)),
        // Switches off self-made tools unused for 14 days; the weekly digest says which.
        DaemonTask::with_default_timeout("self-tools-idle", Duration::from_secs(86400)),
    ]
}

/// Loads when each task last ran, lets the long ones go on from there and records this start.
/// Returns the state and how many tasks were missed while HQ was down.
fn load_task_state(
    vault_path: &Path,
    tasks: &mut [DaemonTask],
    config: &HqConfig,
) -> (TaskState, usize) {
    let mut task_state = TaskState::load(vault_path);
    let missed = last_runs::resume(
        tasks,
        &mut task_state,
        last_runs::setup_of(config),
        tokio::time::Instant::now(),
        chrono::Utc::now(),
    );
    task_state.mark_startup();
    save_task_state(&task_state, vault_path);
    (task_state, missed)
}

fn save_task_state(task_state: &TaskState, vault_path: &Path) {
    if let Err(e) = task_state.save(vault_path) {
        warn!("daemon: failed to save task state: {e}");
    }
}

/// Run every task whose interval has elapsed, one after another.
async fn run_due_tasks(
    tasks: &mut [DaemonTask],
    task_state: &mut TaskState,
    vault_path: &Path,
    db: &Database,
    config: &HqConfig,
) {
    let now = tokio::time::Instant::now();
    // Asked at most once a pass, and only on a phone with a gated task due.
    let mut hosts_paired: Option<bool> = None;
    for task in tasks.iter_mut() {
        if !task.is_due(now) {
            continue;
        }
        task.last_run = now;
        task.last_run_ts = chrono::Utc::now().timestamp();
        task.deadline = None;
        if config.profile.is_mobile()
            && MOBILE_NEEDS_HOST_DAEMON_TASKS.contains(&task.name)
            && !*hosts_paired.get_or_insert_with(any_host_paired)
        {
            debug!(task = task.name, "daemon: no computer paired, task not run");
            task.skipped_count += 1;
            job_record::skipped(db, task.name, "no computer paired");
            continue;
        }
        debug!(task = task.name, "daemon: running task");
        let start = std::time::Instant::now();
        let outcome = tokio::time::timeout(
            task.timeout,
            dispatch_task(task.name, vault_path, db, config),
        )
        .await;
        job_record::ended(db, task.name, &outcome);
        record_outcome(
            task,
            task_state,
            outcome,
            start.elapsed().as_millis() as u64,
        );
        // Only the long tasks go on from the saved state, so only they are worth a write, and at
        // once: a phone may end HQ at any moment.
        if last_runs::is_long(task) {
            save_task_state(task_state, vault_path);
        }
    }
}

/// Fold one task run into its counters: success, unconfigured skip, error or timeout.
fn record_outcome(
    task: &mut DaemonTask,
    task_state: &mut TaskState,
    outcome: Result<Result<()>, tokio::time::error::Elapsed>,
    duration_ms: u64,
) {
    match outcome {
        Err(_) => {
            task.timeout_count += 1;
            warn!(
                task = task.name,
                timeout_secs = task.timeout.as_secs(),
                "daemon: task timed out"
            );
            task.last_error = Some(format!("timed out after {}s", task.timeout.as_secs()));
        }
        Ok(Err(e)) => match e.downcast_ref::<TaskUnconfigured>() {
            Some(unconfigured) => {
                task.skipped_count += 1;
                debug!(
                    task = task.name,
                    reason = %unconfigured.0,
                    duration_ms,
                    "daemon: task unconfigured, not an error"
                );
                task.last_error = Some(unconfigured.0.clone());
            }
            None => {
                task.error_count += 1;
                let err_msg = format!("{e:#}");
                warn!(task = task.name, error = %err_msg, duration_ms, "daemon: task error");
                task.last_error = Some(err_msg);
            }
        },
        Ok(Ok(())) => {
            task.run_count += 1;
            task_state.mark_run(task.name);
            debug!(task = task.name, duration_ms, "daemon: task completed");
        }
    }
}

// ─── Task dispatch ───────────────────────────────────────────

async fn dispatch_task(
    task_name: &str,
    vault_path: &Path,
    db: &Database,
    config: &HqConfig,
) -> Result<()> {
    match task_name {
        // Fast cycle (1 min)
        "value-bus-deliver" => hq_daemon::run_value_bus_delivery(vault_path, db).await,

        // Periodic (5 min — 1 hour)
        "heartbeat" => tasks_periodic::run_heartbeat(vault_path, db).await,
        "subagent-supervisor" => tasks_periodic::run_subagent_supervisor(db),
        "session-supervisor" => {
            // The same tick notices background runs that ended (`host_run` with `background`).
            job_record::side(db, "host-jobs", tasks_periodic::run_host_jobs(db).await);
            // And reads the CI of pull requests a chat asked to watch (`pr_watch`).
            job_record::side(db, "pr-watch", tasks_periodic::run_pr_watch(db).await);
            // And asks the computers with a live job card or pipeline watch to stay awake (a
            // lease the host drops by itself), and lets go of the ones with nothing live.
            job_record::side(db, "awake-holds", tasks_periodic::run_awake_holds(db).await);
            // And asks the hosts what their desktop apps show, for an agent left waiting.
            job_record::side(db, "desk-waits", tasks_periodic::run_desk_waits(db).await);
            tasks_periodic::session_supervisor::run_session_supervisor(db, config).await
        }
        "watchers" => tasks_periodic::run_watchers(vault_path, db).await,
        "unblock-watch" => tasks_periodic::run_unblock_watch(db).await,
        "self-watch" => tasks_periodic::run_self_watch(vault_path, db, config).await,
        "google-sign-in-check" => tasks_periodic::run_google_sign_in_check(config).await,
        "night-tests" => tasks_periodic::run_night_tests(db).await,
        "stack-dispatch" => tasks_periodic::run_stack_dispatch(db, config).await,
        "verify-dispatch" => tasks_periodic::run_verify_dispatch(vault_path, db, config).await,
        "verify-audit" => tasks_periodic::run_verify_audit(vault_path, db, config).await,
        "verify-briefing" => tasks_periodic::run_verify_briefing(vault_path, db, config).await,
        "email-poll" => tasks_periodic::run_email_poll(vault_path, config).await,
        "calendar-pull" => tasks_periodic::run_calendar_pull(db, config).await,
        "meeting-notes" => tasks_periodic::run_meeting_notes(vault_path, db, config).await,
        "meet-captions" => tasks_periodic::run_meet_captions(vault_path, db, config).await,
        "memory-consolidation" => {
            if memory_consolidation_allowed(config, db) {
                tasks_periodic::run_memory_consolidation(vault_path, db).await
            } else {
                Ok(())
            }
        }
        "embeddings" => tasks_periodic::run_embeddings(vault_path, db, config).await,
        "inbox-triage" => {
            if config.dream.enabled {
                tasks_periodic::run_inbox_triage(vault_path, db, config).await
            } else {
                Ok(())
            }
        }
        "disk-watchdog" => tasks_periodic::run_disk_watchdog(vault_path, db, config).await,
        "disk-reserve" => tasks_periodic::run_disk_reserve(db, config).await,
        "suite-governor" => tasks_periodic::run_suite_governor(vault_path, config).await,
        "suite-dashboard-refresh" => {
            tasks_periodic::run_suite_dashboard_refresh(vault_path, db, config).await
        }
        "backup" => tasks_periodic::run_backup(config).await,
        "copilot-usage" => tasks_periodic::run_copilot_usage(db, config).await,
        "lane-quotas" => {
            // The same tick also asks each host which build it runs (every ten minutes).
            job_record::side(db, "host-builds", tasks_periodic::run_host_builds(db).await);
            tasks_periodic::run_lane_quotas(db, config).await
        }
        "usage-ledger" => tasks_periodic::run_usage_ledger(db, config).await,
        "harness-usage" => tasks_periodic::run_harness_usage(db).await,
        "skill-outcomes" => tasks_periodic::run_skill_outcomes(db),

        // Slow cycle (6h — daily)
        "vault-health" => tasks_slow::run_vault_health(vault_path, db, config).await,
        "memory-forgetting" => tasks_slow::run_memory_forgetting(vault_path, db).await,
        "vault-cleanup" => tasks_slow::run_vault_cleanup(vault_path, db).await,
        "db-vacuum" => tasks_slow::run_db_vacuum(vault_path, db).await,
        "vault-cap-enforcer" => tasks_slow::run_vault_cap_enforcer(vault_path, db).await,
        "turn-reconcile" => tasks_periodic::run_turn_reconcile(vault_path, db, config).await,
        "briefs" => tasks_periodic::run_briefs(db, config).await,
        "rule-review" => tasks_periodic::run_rule_review(db).await,
        "tool-failure-digest" => tasks_periodic::run_tool_failure_digest(db, config).await,
        "adoption-digest" => tasks_periodic::run_adoption_digest(db, config).await,
        "scorecard" => tasks_periodic::run_scorecard(db, config).await,
        "vault-score" => tasks_periodic::run_vault_score(db, config).await,
        "outside-work" => tasks_periodic::run_outside_work(db, config).await,
        "section-index" => tasks_periodic::run_section_index(db, config).await,
        "backup-digest" => tasks_periodic::run_backup_digest(db, config).await,
        "finance-nudge" => tasks_periodic::run_finance_nudge(db, config, vault_path).await,
        "helper-setup-offer" => tasks_periodic::run_helper_setup_offer(db, config).await,
        "inbox-tidy" => tasks_periodic::run_inbox_tidy(db, config).await,
        "owner-decisions" => tasks_periodic::run_owner_decisions(db).await,
        "due-reminders" => tasks_periodic::run_due_reminders(db).await,
        "scheduled-offers" => tasks_periodic::run_scheduled_offers(db).await,
        "reminders" => tasks_periodic::run_reminders(db, config).await,
        "link-capture" => tasks_periodic::run_link_capture(vault_path, db, config).await,
        "collection-tip" => tasks_periodic::run_collection_tip(db, config).await,
        "identity-note" => tasks_periodic::run_identity_note(vault_path, db, config).await,
        "task-auto-archive" => tasks_periodic::run_task_auto_archive(db, config).await,
        "task-stale-pass" => tasks_periodic::run_task_stale_pass(db, config).await,
        "task-tidy" => tasks_periodic::run_task_tidy(db, config).await,
        "self-tools-idle" => tasks_periodic::run_self_tools_idle(db).await,

        unknown => {
            warn!(task = unknown, "daemon: unknown task");
            Ok(())
        }
    }
}

// ─── Status file writers ─────────────────────────────────────

fn format_interval(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86400)
    }
}

pub fn write_cron_schedule(vault_path: &Path, tasks: &[DaemonTask]) {
    let sys_dir = vault_path.join("_system");
    ensure_dir(&sys_dir);
    let now = chrono::Utc::now().to_rfc3339();
    let mut md = format!(
        "---\ngenerated_at: {now}\ntask_count: {}\nruntime: rust\n---\n\n\
         # Cron Schedule\n\nGenerated at {now}\n\n\
         | # | Task | Interval | Timeout |\n|---|------|----------|--------|\n",
        tasks.len()
    );
    for (i, t) in tasks.iter().enumerate() {
        md.push_str(&format!(
            "| {} | `{}` | {} | {} |\n",
            i + 1,
            t.name,
            format_interval(t.interval.as_secs()),
            format_interval(t.timeout.as_secs()),
        ));
    }
    let _ = std::fs::write(sys_dir.join("CRON-SCHEDULE.md"), md);
}

/// The status page as text. It carries no clock: the daemon's liveness is the lock file's time
/// and the heartbeat note, so the page changes only when a task runs, fails or times out, and
/// [`StatusFiles`] can leave an unchanged page alone.
fn render_daemon_status(tasks: &[DaemonTask], started_at: &str) -> String {
    let total_runs: u64 = tasks.iter().map(|t| t.run_count).sum();
    let total_errors: u64 = tasks.iter().map(|t| t.error_count).sum();
    let total_timeouts: u64 = tasks.iter().map(|t| t.timeout_count).sum();
    let total_skipped: u64 = tasks.iter().map(|t| t.skipped_count).sum();
    let mut md = format!(
        "---\nstatus: running\nstarted_at: {started_at}\n\
         runtime: rust\ntask_count: {}\ntotal_runs: {total_runs}\n\
         total_errors: {total_errors}\ntotal_timeouts: {total_timeouts}\ntotal_skipped: {total_skipped}\n---\n\n\
         # Daemon Status\n\nStarted: {started_at}  \n\
         Tasks: {} | Runs: {total_runs} | Errors: {total_errors} | Timeouts: {total_timeouts} | Skipped: {total_skipped}\n\n\
         | Task | Interval | Timeout | Runs | Errors | Timeouts | Skipped | Last Error |\n\
         |------|----------|---------|------|--------|----------|---------|------------|\n",
        tasks.len(),
        tasks.len()
    );
    for t in tasks {
        let err_str = t.last_error.as_deref().unwrap_or("-");
        let err_display = hq_core::text::truncate_chars(err_str, 60);
        md.push_str(&format!(
            "| `{}` | {} | {} | {} | {} | {} | {} | {} |\n",
            t.name,
            format_interval(t.interval.as_secs()),
            format_interval(t.timeout.as_secs()),
            t.run_count,
            t.error_count,
            t.timeout_count,
            t.skipped_count,
            err_display
        ));
    }
    md
}

/// Write the status page (`_data/daemon-status.md`). The daemon itself goes through
/// [`StatusFiles`]; tests call this directly.
#[cfg(test)]
fn write_daemon_status(vault_path: &Path, tasks: &[DaemonTask], started_at: &str) {
    write_plain(
        &hq_daemon::run_files::status_page(vault_path),
        &render_daemon_status(tasks, started_at),
    );
}

/// Write a status file, making its folder first. A status file is for display, so a failure to
/// write one is not worth stopping the daemon for.
fn write_plain(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        ensure_dir(dir);
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// The structured report for programmatic readers (`hq doctor`, the MCP health tools).
fn build_daemon_metrics(
    tasks: &[DaemonTask],
    started_at: &str,
    vault_watch: Option<&hq_daemon::vault_watch::PipelineStats>,
    embedding: Option<&hq_daemon::embedding_worker::EmbedStats>,
) -> serde_json::Value {
    use serde_json::{Map, Value, json};

    let total_runs: u64 = tasks.iter().map(|t| t.run_count).sum();
    let total_errors: u64 = tasks.iter().map(|t| t.error_count).sum();
    let total_timeouts: u64 = tasks.iter().map(|t| t.timeout_count).sum();

    let mut task_map = Map::new();
    for t in tasks {
        task_map.insert(
            t.name.to_string(),
            json!({
                "runs": t.run_count,
                "errors": t.error_count,
                "timeouts": t.timeout_count,
                "skipped": t.skipped_count,
                "interval_secs": t.interval.as_secs(),
                "timeout_secs": t.timeout.as_secs(),
                "last_error": t.last_error,
            }),
        );
    }

    let mut metrics = json!({
        "started_at": started_at,
        "total_runs": total_runs,
        "total_errors": total_errors,
        "total_timeouts": total_timeouts,
        "task_count": tasks.len(),
        "tasks": Value::Object(task_map),
    });
    if let (Some(stats), Some(map)) = (vault_watch, metrics.as_object_mut())
        && let Ok(status) = serde_json::to_value(stats.snapshot())
    {
        map.insert(
            hq_daemon::vault_watch::status::METRICS_KEY.to_string(),
            status,
        );
    }
    if let (Some(stats), Some(map)) = (embedding, metrics.as_object_mut())
        && let Ok(status) = serde_json::to_value(stats.snapshot())
    {
        map.insert(hq_daemon::embedding_worker::METRICS_KEY.to_string(), status);
    }
    metrics
}

/// The metrics with each report's own clock removed, so two reports of the same state compare
/// equal. Each snapshot is stamped `updated_at` when it is taken.
fn without_clocks(metrics: &serde_json::Value) -> String {
    let mut copy = metrics.clone();
    if let Some(map) = copy.as_object_mut() {
        for report in map.values_mut() {
            if let Some(inner) = report.as_object_mut() {
                inner.remove("updated_at");
            }
        }
    }
    copy.to_string()
}

/// Write structured JSON metrics (`_data/daemon-metrics.json`), unconditionally. Tests only.
#[cfg(test)]
fn write_daemon_metrics(
    vault_path: &Path,
    tasks: &[DaemonTask],
    started_at: &str,
    vault_watch: Option<&hq_daemon::vault_watch::PipelineStats>,
    embedding: Option<&hq_daemon::embedding_worker::EmbedStats>,
) {
    let metrics = build_daemon_metrics(tasks, started_at, vault_watch, embedding);
    if let Ok(json_str) = serde_json::to_string_pretty(&metrics) {
        write_plain(&hq_daemon::run_files::metrics(vault_path), &json_str);
    }
}

/// Writes the status page and the metrics, and only when they differ from what was last
/// written. On an idle daemon nothing changes from one minute to the next, so nothing is
/// written: no flash wear and no wake for anything watching the folder.
#[derive(Default)]
struct StatusFiles {
    page: Option<String>,
    metrics: Option<String>,
}

impl StatusFiles {
    fn write(
        &mut self,
        vault_path: &Path,
        tasks: &[DaemonTask],
        started_at: &str,
        vault_watch: Option<&hq_daemon::vault_watch::PipelineStats>,
        embedding: Option<&hq_daemon::embedding_worker::EmbedStats>,
    ) {
        let page = render_daemon_status(tasks, started_at);
        if self.page.as_deref() != Some(page.as_str()) {
            write_plain(&hq_daemon::run_files::status_page(vault_path), &page);
            self.page = Some(page);
        }
        let metrics = build_daemon_metrics(tasks, started_at, vault_watch, embedding);
        let stable = without_clocks(&metrics);
        if self.metrics.as_deref() != Some(stable.as_str())
            && let Ok(json_str) = serde_json::to_string_pretty(&metrics)
        {
            write_plain(&hq_daemon::run_files::metrics(vault_path), &json_str);
            self.metrics = Some(stable);
        }
    }
}

fn write_daemon_status_stopped(vault_path: &Path, tasks: &[DaemonTask], started_at: &str) {
    let now = chrono::Utc::now().to_rfc3339();
    let total_runs: u64 = tasks.iter().map(|t| t.run_count).sum();
    let total_errors: u64 = tasks.iter().map(|t| t.error_count).sum();
    let total_timeouts: u64 = tasks.iter().map(|t| t.timeout_count).sum();
    let total_skipped: u64 = tasks.iter().map(|t| t.skipped_count).sum();
    let md = format!(
        "---\nstatus: stopped\nstarted_at: {started_at}\nstopped_at: {now}\n\
         runtime: rust\ntask_count: {}\ntotal_runs: {total_runs}\n\
         total_errors: {total_errors}\ntotal_timeouts: {total_timeouts}\ntotal_skipped: {total_skipped}\n---\n\n\
         # Daemon Status\n\nStarted: {started_at}  \nStopped: {now}  \n\
         Tasks: {} | Runs: {total_runs} | Errors: {total_errors} | Timeouts: {total_timeouts} | Skipped: {total_skipped}\n",
        tasks.len(),
        tasks.len()
    );
    write_plain(&hq_daemon::run_files::status_page(vault_path), &md);
}

#[cfg(test)]
mod lite_tests {
    use super::*;
    use hq_core::config::{LiteConfig, MobileConfig, Profile};

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn lite() -> HqConfig {
        HqConfig {
            profile: Profile::Lite,
            ..HqConfig::default()
        }
    }

    #[test]
    fn the_scheduler_runs_only_the_lite_tasks_under_lite_and_all_of_them_otherwise() {
        let full: Vec<&str> = scheduled_tasks(&HqConfig::default())
            .iter()
            .map(|t| t.name)
            .collect();
        let lite: Vec<&str> = scheduled_tasks(&self::lite())
            .iter()
            .map(|t| t.name)
            .collect();
        assert!(
            full.len() > lite.len()
                && full.contains(&"email-poll")
                && full.contains(&"session-supervisor")
        );
        assert_eq!(lite.len(), LITE_DAEMON_TASKS.len(), "{lite:?}");
        for name in &lite {
            assert!(LITE_DAEMON_TASKS.contains(name), "{name}");
        }
        for reaches_out in [
            "email-poll",
            "session-supervisor",
            "copilot-usage",
            "lane-quotas",
            "inbox-triage",
        ] {
            assert!(!lite.contains(&reaches_out), "{reaches_out}");
        }
    }

    fn mobile(data_saver: bool) -> HqConfig {
        HqConfig {
            profile: Profile::Mobile,
            mobile: MobileConfig { data_saver },
            ..HqConfig::default()
        }
    }

    fn names(config: &HqConfig) -> Vec<&'static str> {
        scheduled_tasks(config).iter().map(|t| t.name).collect()
    }

    #[test]
    fn a_mobile_instance_drops_only_the_disk_watchdog_and_still_supervises_remote_hosts() {
        let full = names(&HqConfig::default());
        let phone = names(&mobile(false));
        for gone in MOBILE_REMOVED_DAEMON_TASKS {
            assert!(full.contains(gone), "{gone} should exist under full");
            assert!(!phone.contains(gone), "{gone} must not run on a phone");
        }
        for kept in [
            "embeddings",
            "db-vacuum",
            "email-poll",
            "session-supervisor",
            "stack-dispatch",
            "due-reminders",
            "reminders",
        ] {
            assert!(phone.contains(&kept), "{kept}");
        }
        assert_eq!(phone.len(), full.len() - MOBILE_REMOVED_DAEMON_TASKS.len());
    }

    #[test]
    fn the_data_saver_also_stops_the_timers_that_call_a_model_or_a_mail_api() {
        let remote = |data_saver| {
            let mut config = mobile(data_saver);
            config.daemon.embedding_provider = EmbeddingProvider::Remote;
            config
        };
        let saving = names(&remote(true));
        let spending = names(&remote(false));
        for task in MOBILE_DATA_SAVER_REMOVED_DAEMON_TASKS {
            assert!(
                !saving.contains(task),
                "{task} must wait for the data saver to be off"
            );
            assert!(spending.contains(task), "{task}");
        }
        // The keyword index is local and keeps following edits either way.
        assert!(saving.contains(&"embeddings"));
    }

    /// A phone on the data saver cannot run a command, so switching verification on from the chat
    /// must be enough: the task is scheduled, and the reload that carries the new mode is accepted.
    #[test]
    fn verification_runs_on_a_data_saver_phone_once_the_owner_switches_it_on() {
        for provider in [EmbeddingProvider::Local, EmbeddingProvider::Remote] {
            let mut off = mobile(true);
            off.daemon.embedding_provider = provider;
            assert!(names(&off).contains(&"verify-dispatch"), "{provider:?}");
            let mut shadow = off.clone();
            shadow.tasks.verification.mode = hq_core::config::VerificationMode::Shadow;
            let accepted = accept_reload(&off, shadow, &no_env).expect("a mode change reloads");
            assert_eq!(
                accepted.tasks.verification.mode,
                hq_core::config::VerificationMode::Shadow
            );
            let mut back = accepted.clone();
            back.tasks.verification.mode = hq_core::config::VerificationMode::Off;
            assert!(accept_reload(&accepted, back, &no_env).is_ok());
        }
    }

    #[test]
    fn saved_notes_reach_a_model_only_when_the_owner_allows_it() {
        let db = Database::open_memory().unwrap();
        let mut config = HqConfig::default();
        assert!(
            !memory_consolidation_allowed(&config, &db),
            "a fresh install sends nothing"
        );
        config.daemon.memory_consolidation = true;
        assert!(
            memory_consolidation_allowed(&config, &db),
            "the file can allow it"
        );
        config.dream.enabled = false;
        assert!(
            !memory_consolidation_allowed(&config, &db),
            "dream.enabled false stops it"
        );
        config.dream.enabled = true;
        hq_db::owner_prefs::set(&db, hq_db::owner_prefs::MEMORY_CONSOLIDATION, "false").unwrap();
        assert!(
            !memory_consolidation_allowed(&config, &db),
            "Settings beats the file"
        );
        config.daemon.memory_consolidation = false;
        hq_db::owner_prefs::set(&db, hq_db::owner_prefs::MEMORY_CONSOLIDATION, "true").unwrap();
        assert!(
            memory_consolidation_allowed(&config, &db),
            "Settings can allow it"
        );
    }

    #[test]
    fn a_link_the_owner_shared_is_summarised_under_the_data_saver() {
        assert!(MobileConfig::default().data_saver);
        assert!(names(&mobile(true)).contains(&"link-capture"));
    }

    #[test]
    fn with_the_default_local_embedder_triage_runs_under_the_data_saver() {
        let tasks = names(&mobile(true));
        assert!(tasks.contains(&"inbox-triage"));
        assert!(!tasks.contains(&"memory-consolidation"));
    }

    #[test]
    fn a_reload_cannot_switch_the_embedding_provider() {
        let running = HqConfig::default();
        let mut remote = HqConfig::default();
        remote.daemon.embedding_provider = EmbeddingProvider::Remote;
        let err = accept_reload(&running, remote, &no_env).unwrap_err();
        assert!(err.contains("embedding_provider"), "{err}");
    }

    /// The reload path itself, not just the rule it calls: a refused config leaves the running one.
    #[test]
    fn apply_reload_keeps_the_running_config_when_the_new_one_is_refused() {
        let mut running = lite();
        let refused = HqConfig {
            openrouter_api_key: Some("k".into()),
            ..lite()
        };
        apply_reload(&mut running, Ok(refused), &no_env);
        assert!(running.openrouter_api_key.is_none());

        let flipped = HqConfig::default();
        apply_reload(&mut running, Ok(flipped), &no_env);
        assert!(running.profile.is_lite());

        let fine = HqConfig {
            lite: LiteConfig {
                allow_egress: vec!["telegram".into()],
                ..LiteConfig::default()
            },
            ..lite()
        };
        apply_reload(&mut running, Ok(fine), &no_env);
        assert_eq!(running.lite.allow_egress, ["telegram"]);

        apply_reload(&mut running, Err(anyhow::anyhow!("bad yaml")), &no_env);
        assert_eq!(
            running.lite.allow_egress,
            ["telegram"],
            "an unreadable file changes nothing"
        );
    }

    #[test]
    fn lite_keeps_only_tasks_that_exist_and_none_that_reach_out() {
        let all: Vec<&str> = default_tasks().iter().map(|t| t.name).collect();
        for kept in LITE_DAEMON_TASKS {
            assert!(all.contains(kept), "{kept} is not a daemon task");
        }
        for reaches_out in [
            "email-poll",
            "inbox-triage",
            "memory-consolidation",
            "session-supervisor",
            "stack-dispatch",
            "subagent-supervisor",
            "verify-dispatch",
            "copilot-usage",
            "lane-quotas",
            "harness-usage",
            "usage-ledger",
            "disk-watchdog",
            "value-bus-deliver",
            "turn-reconcile",
        ] {
            assert!(
                !LITE_DAEMON_TASKS.contains(&reaches_out),
                "{reaches_out} must not run in Lite"
            );
        }
    }

    /// A Lite daemon that picks up a key added to the config file after it started would
    /// run its tasks with it; the reload must keep the old config instead.
    #[test]
    fn a_reload_cannot_add_egress_to_a_running_lite_daemon() {
        let old = lite();
        let clean = lite();
        assert!(accept_reload(&old, clean, &no_env).is_ok());

        let with_key = HqConfig {
            openrouter_api_key: Some("k".into()),
            ..lite()
        };
        let err = accept_reload(&old, with_key, &no_env).unwrap_err();
        assert!(err.contains("OpenRouter"), "{err}");

        let allowed = HqConfig {
            openrouter_api_key: Some("k".into()),
            lite: LiteConfig {
                allow_egress: vec!["openrouter".into()],
                ..LiteConfig::default()
            },
            ..lite()
        };
        assert!(
            accept_reload(&old, allowed, &no_env).is_ok(),
            "an explicit listing is accepted"
        );
    }

    #[test]
    fn a_reload_cannot_change_the_edition_in_either_direction() {
        let full = HqConfig::default();
        assert!(accept_reload(&lite(), full.clone(), &no_env).is_err());
        assert!(accept_reload(&full, lite(), &no_env).is_err());
        assert!(accept_reload(&full, full.clone(), &no_env).is_ok());
    }

    /// The embedding worker and the task list are fixed at start, so flipping the data saver in
    /// the file must not be half applied while the daemon runs. Other mobile settings still reload.
    #[test]
    fn a_reload_cannot_flip_the_data_saver_of_a_running_mobile_daemon() {
        let running = mobile(true);
        let err = accept_reload(&running, mobile(false), &no_env).unwrap_err();
        assert!(err.contains("data_saver"), "{err}");
        assert!(accept_reload(&mobile(false), mobile(true), &no_env).is_err());
        assert!(accept_reload(&running, mobile(true), &no_env).is_ok());
        let renamed = HqConfig {
            default_model: "relay".into(),
            ..mobile(true)
        };
        assert!(accept_reload(&running, renamed, &no_env).is_ok());
        // The setting means nothing outside the mobile edition, so it never blocks a Full reload.
        let full = HqConfig::default();
        let tweaked = HqConfig {
            mobile: MobileConfig { data_saver: false },
            ..full.clone()
        };
        assert!(accept_reload(&full, tweaked, &no_env).is_ok());
    }
}

#[cfg(test)]
mod status_tests {
    use super::*;

    /// The status files are written at once, then once a minute.
    #[test]
    fn the_status_files_are_written_at_once_and_then_once_a_minute() {
        let mut timer = Every::secs_first_now(STATUS_WRITE_INTERVAL_SECS);
        let t0 = tokio::time::Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        assert!(timer.fire_at(at(0)));
        assert!(!timer.fire_at(at(30)));
        assert!(timer.fire_at(at(61)));
        assert!(!timer.fire_at(at(100)));
        assert!(timer.fire_at(at(122)));
    }

    #[test]
    fn a_plain_timer_still_waits_a_full_period_before_its_first_fire() {
        let t0 = tokio::time::Instant::now();
        let mut timer = Every::secs_from(LOCK_TOUCH_INTERVAL_SECS, t0);
        assert!(!timer.fire_at(t0 + Duration::from_secs(10)));
        assert!(timer.fire_at(t0 + Duration::from_secs(LOCK_TOUCH_INTERVAL_SECS)));
    }

    /// Nothing waiting means an hour's sleep, since setting a reminder wakes the daemon; a due one
    /// that is still active is retried in 30 s and not in a tight loop; a later one is waited for.
    #[test]
    fn the_reminders_task_wakes_when_the_next_reminder_is_due() {
        let wait = |next, looked_at| reminder_wait(next, looked_at, 1000);
        assert_eq!(wait(None, 990), Duration::from_secs(3600));
        assert_eq!(wait(Some(900), 990), Duration::from_secs(30));
        assert_eq!(wait(Some(1000), 1000), Duration::from_secs(30));
        assert_eq!(wait(Some(1090), 990), Duration::from_secs(90));
        assert_eq!(wait(Some(1_000_000), 990), Duration::from_secs(3600));
    }

    /// A phone that slept past a reminder's time finds it due and not yet tried: it rings on that
    /// wake, not after the retry wait.
    #[test]
    fn a_reminder_that_came_due_while_the_phone_slept_rings_at_once() {
        assert_eq!(reminder_wait(Some(900), 600, 1000), Duration::ZERO);
        assert_eq!(reminder_wait(Some(900), 0, 1000), Duration::ZERO);
    }

    /// A phone with no computer paired skips the host tasks; a paired one, and every other
    /// edition, does not.
    #[test]
    fn host_tasks_are_the_ones_that_need_a_computer() {
        for name in MOBILE_NEEDS_HOST_DAEMON_TASKS {
            assert!(
                default_tasks().iter().any(|t| t.name == *name),
                "{name} is not a scheduled task"
            );
        }
        assert!(!MOBILE_NEEDS_HOST_DAEMON_TASKS.contains(&"reminders"));
    }

    /// The status table quotes each task's last error, cut to 60 characters. Errors here carry
    /// em dashes, and a byte cut inside one used to panic the status writer.
    #[test]
    fn a_last_error_with_a_multibyte_character_at_the_cut_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut task = DaemonTask::new("t", Duration::from_secs(60), Duration::from_secs(5));
        // 59 ASCII bytes, then a 3-byte em dash that straddles byte 60.
        task.last_error = Some(format!("{} — and more after the cut", "e".repeat(58)));
        assert!(!task.last_error.as_deref().unwrap().is_char_boundary(60));

        write_daemon_status(dir.path(), &[task], "now");

        let md = std::fs::read_to_string(hq_daemon::run_files::status_page(dir.path())).unwrap();
        let row = md.lines().find(|l| l.starts_with("| `t`")).unwrap();
        assert!(row.contains(&format!("{} —", "e".repeat(58))), "{row}");
        assert!(!row.contains("and more"), "{row}");
    }
}

#[cfg(test)]
mod metrics_tests {
    use super::*;

    #[test]
    fn the_watcher_report_travels_through_the_metrics_file_to_doctor() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("_data")).unwrap();
        let stats = hq_daemon::vault_watch::PipelineStats::default();
        stats
            .events_in
            .store(11, std::sync::atomic::Ordering::Relaxed);

        write_daemon_metrics(dir.path(), &[], "2026-10-15T00:00:00Z", Some(&stats), None);

        let report = hq_daemon::vault_watch::status::read(dir.path()).unwrap();
        assert_eq!(report.events_queued, 11);
        assert_eq!(
            report.state,
            hq_daemon::vault_watch::WatchState::NotWatching
        );
    }

    #[test]
    fn the_embedding_worker_report_travels_the_same_way() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("_data")).unwrap();
        let stats = hq_daemon::embedding_worker::EmbedStats::default();
        stats
            .embedded
            .store(42, std::sync::atomic::Ordering::Relaxed);

        write_daemon_metrics(dir.path(), &[], "2026-10-15T00:00:00Z", None, Some(&stats));

        let report = hq_daemon::embedding_worker::read(dir.path()).unwrap();
        assert_eq!(report.embedded, 42);
        assert_eq!(hq_daemon::vault_watch::status::read(dir.path()), None);
    }

    /// An idle daemon writes the two status files once, not once a minute. The test deletes each
    /// file after the first write: a second write would bring it back.
    #[test]
    fn unchanged_status_is_not_written_again_and_a_change_is() {
        let dir = tempfile::tempdir().unwrap();
        let page = hq_daemon::run_files::status_page(dir.path());
        let metrics = hq_daemon::run_files::metrics(dir.path());
        let stats = hq_daemon::vault_watch::PipelineStats::default();
        let mut task = DaemonTask::new("t", Duration::from_secs(60), Duration::from_secs(5));
        let mut files = StatusFiles::default();

        files.write(dir.path(), &[], "start", Some(&stats), None);
        assert!(page.exists() && metrics.exists());
        std::fs::remove_file(&page).unwrap();
        std::fs::remove_file(&metrics).unwrap();

        // A minute later: the report's own `updated_at` has moved, the state has not.
        files.write(dir.path(), &[], "start", Some(&stats), None);
        assert!(
            !page.exists() && !metrics.exists(),
            "nothing changed, nothing written"
        );

        task.run_count = 1;
        files.write(dir.path(), &[task], "start", Some(&stats), None);
        assert!(
            page.exists() && metrics.exists(),
            "a task ran, so both are written"
        );
        let text = std::fs::read_to_string(&page).unwrap();
        assert!(
            !text.contains("last_tick") && !text.contains("Last tick"),
            "{text}"
        );
    }

    #[test]
    fn a_daemon_without_a_watcher_writes_metrics_with_no_report() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("_system")).unwrap();
        write_daemon_metrics(dir.path(), &[], "2026-10-15T00:00:00Z", None, None);

        assert!(hq_daemon::run_files::metrics(dir.path()).exists());
        assert_eq!(hq_daemon::vault_watch::status::read(dir.path()), None);
    }
}
