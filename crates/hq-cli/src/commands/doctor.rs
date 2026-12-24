use anyhow::Result;
use hq_core::config::HqConfig;

/// Diagnose common issues — comprehensive health check.
pub async fn run(config: &HqConfig) -> Result<()> {
    // Doctor is health plus extra sections; the summary counts failures from all of them.
    let mut issues = super::health::check(config).await;
    issues += report_backend(config).await;
    issues += report_install();
    issues += report_skill_issues(config);
    report_backup(config);
    issues += report_bash_sandbox(config);
    report_agent_sandbox(config);
    report_machine_profile(config);
    super::storage_doctor::doctor(config);
    report_search_index(config);
    super::vault_health::doctor(config);
    report_agent_hosts(config);
    issues += report_chat_relays(config);
    super::quota::doctor(config).await;
    report_web_search(config).await;
    report_import_tools();
    report_code_signature();
    report_state_rules();
    report_acp_agents(config);
    report_spend_ledger(config);
    super::health::print_summary(issues, config, "hq doctor");
    Ok(())
}

/// `hq doctor --egress`: every outbound destination this config can reach. Under `profile:
/// lite` it fails (non-zero exit) when any of them is not allowed.
pub fn run_egress(config: &HqConfig) -> Result<()> {
    run_egress_with(config, &hq_core::config::process_env)
}

fn run_egress_with(config: &HqConfig, env: hq_core::config::EnvLookup<'_>) -> Result<()> {
    use hq_core::config::{egress_report, lite_violations};
    let report = egress_report(config, env);
    let lite = config.profile.is_lite();
    println!("Outbound destinations (profile: {})", config.profile.name());
    if report.is_empty() {
        println!("  none: nothing configured sends data to another service");
    }
    let refused: Vec<String> = lite_violations(config, env)
        .into_iter()
        .map(|v| v.id)
        .collect();
    for e in &report {
        let verdict = if !lite {
            ""
        } else if e.lite_ok {
            "  [allowed in lite]"
        } else if refused.contains(&e.id) {
            "  [REFUSED in lite]"
        } else {
            "  [allowed by lite.allow_egress]"
        };
        println!("  {}  ({}){verdict}", e.label, e.id);
        println!("      hosts:   {}", e.hosts.join(", "));
        println!("      carries: {}", e.carries);
        if let Some(why) = e.refusal.filter(|_| refused.contains(&e.id)) {
            println!("      note:    {why}");
        }
    }
    println!(
        "\nNot listed: web search and fetch, image generation, email and the coding-agent host \
         have no tools in the lite profile; the full profile reaches them when asked."
    );
    hq_core::config::enforce_lite(config, env)
}

/// Whether the spend ledger can be trusted: priced models and attributed calls.
fn report_spend_ledger(config: &HqConfig) {
    use hq_db::usage_ledger::{GroupBy, grouped_usage, sum_rows, unpriced_models};
    const WINDOW_DAYS: i64 = 7;
    const UNATTRIBUTED_WARN_PCT: f64 = 5.0;
    println!("\nSpend ledger (last {WINDOW_DAYS} days)");
    let Ok(db) = hq_db::Database::open(&config.db_path()) else {
        println!("  --  no database yet");
        return;
    };
    let since = chrono::Utc::now().timestamp() - WINDOW_DAYS * 86_400;
    let Ok(origins) = db.with_conn(|c| grouped_usage(c, since, GroupBy::Origin)) else {
        println!("  warn  the ledger could not be read");
        return;
    };
    let total = sum_rows(&origins);
    if total.calls == 0 {
        println!("  --  no calls recorded");
        return;
    }
    let unknown = origins
        .iter()
        .find(|r| r.key == "unknown")
        .map_or(0, |r| r.calls);
    let unknown_pct = unknown as f64 / total.calls as f64 * 100.0;
    if unknown_pct > UNATTRIBUTED_WARN_PCT {
        println!(
            "  warn  {unknown} of {} calls have no origin, so spend cannot be attributed",
            total.calls
        );
    } else {
        println!("  ok  {} calls, {unknown} without an origin", total.calls);
    }
    let unpriced = db
        .with_conn(|c| unpriced_models(c, since))
        .unwrap_or_default();
    if unpriced.is_empty() {
        println!("  ok  every model that ran has a known price");
    }
    for (model, calls) in unpriced {
        println!(
            "  warn  {model} ran {calls} times with no known price, so its cost is not counted"
        );
    }
}

/// What this machine can do when importing files (`hq vault import`, `convert_to_markdown`):
/// OCR for scans and photos, tables in PDFs, and old Office files. The built-in readers need
/// none of it; each missing tool narrows only the files that need it, and the inventory marks
/// those files `blocked`.
fn report_import_tools() {
    println!("\nImporting files as notes");
    let caps = hq_convert::ingest::capabilities();
    for Line(label, text) in
        import_tool_lines(&caps, on_path("pdftoppm"), cfg!(target_os = "macos"))
    {
        println!("  {label}  {text}");
    }
}

fn import_tool_lines(
    caps: &hq_convert::ingest::Capabilities,
    pdftoppm: bool,
    macos: bool,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let install = |apt: &str, brew: &str| {
        if macos {
            format!("Install with `brew install {brew}`.")
        } else {
            format!("Install with `apt install {apt}`.")
        }
    };
    lines.push(match (caps.ocr, pdftoppm) {
        (true, true) => Line("ok", "OCR for scans and photos".into()),
        (true, false) => Line(
            "warn",
            format!(
                "OCR works for pictures, but scanned PDFs need pdftoppm. {}",
                install("poppler-utils", "poppler")
            ),
        ),
        (false, _) => Line(
            "warn",
            format!(
                "no OCR, so scans and photos cannot be imported (they show as blocked, and a PDF with no text layer fails). {}",
                install("tesseract-ocr poppler-utils", "tesseract poppler")
            ),
        ),
    });
    lines.push(if caps.pdf_tables {
        Line("ok", "tables in PDFs are rebuilt from the page layout (pdftotext)".into())
    } else {
        Line(
            "--",
            format!(
                "pdftotext not found: PDFs still import, but their tables come out as loose text. {}",
                install("poppler-utils", "poppler")
            ),
        )
    });
    lines.push(if caps.legacy_office {
        Line("ok", "old .doc, .ppt and .xls files open through LibreOffice".into())
    } else {
        Line(
            "--",
            format!(
                "LibreOffice not found: old .doc and .ppt files show as blocked, and an old .xls imports without its number formats. {}",
                install(
                    "--no-install-recommends libreoffice-writer libreoffice-impress libreoffice-calc",
                    "--cask libreoffice"
                )
            ),
        )
    });
    lines
}

/// macOS ties folder-access approvals to the code signature, so an ad-hoc `hq` asks again
/// after every update. Shown only where the host is set up.
#[cfg(unix)]
fn report_code_signature() {
    let Some((healthy, text)) = super::host_install::signature_report() else {
        return;
    };
    println!("\nCode signature (macOS folder access)");
    println!("  {}  {text}", if healthy { "ok" } else { "warn" });
}

/// There is no coding-agent host, and so no host install module, off Unix.
#[cfg(not(unix))]
fn report_code_signature() {}

/// The owner's agent state rule files, read the way `hq host serve` reads them, so
/// one that does not parse is found before a session sits unseen at a dialog.
#[cfg(unix)]
fn report_state_rules() {
    let dir = hq_core::config::detect_overrides_dir();
    let report = hq_host::Detector::builtin().load_overrides(&dir);
    println!("\nAgent state rules");
    for Line(label, text) in state_rule_lines(&dir, &report) {
        println!("  {label}  {text}");
    }
}

#[cfg(not(unix))]
fn report_state_rules() {}

#[cfg(unix)]
fn state_rule_lines(dir: &std::path::Path, report: &hq_host::OverrideReport) -> Vec<Line> {
    let mut lines = Vec::new();
    if report.loaded.is_empty() && report.problems.is_empty() {
        lines.push(Line(
            "ok",
            format!(
                "built-in rules only (files in {} add or replace them)",
                dir.display()
            ),
        ));
    } else if !report.loaded.is_empty() {
        lines.push(Line(
            "ok",
            format!(
                "built-in rules, replaced or added from {}: {}",
                dir.display(),
                report.loaded.join(", ")
            ),
        ));
    }
    for problem in &report.problems {
        lines.push(Line(
            "warn",
            format!("skipped (the host ignores it): {problem}"),
        ));
    }
    lines
}

/// How long an ACP agent gets to answer `initialize` before doctor calls it stuck.
#[cfg(unix)]
const ACP_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// How long it gets to end when doctor is done with it, before its whole group is killed.
#[cfg(unix)]
const ACP_PROBE_STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(1);

/// What `initialize` told doctor about an ACP agent, or why it could not.
#[cfg(unix)]
fn probe_acp(command: &[String], env: &[(String, String)]) -> Result<hq_acp::Capabilities, String> {
    let (program, args) = command.split_first().ok_or("no command")?;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args).envs(env.iter().cloned());
    let mut conn = hq_acp::Connection::spawn(cmd).map_err(|e| format!("could not start: {e}"))?;
    let caps = conn
        .initialize("hq-doctor", ACP_PROBE_TIMEOUT)
        .map_err(|e| e.to_string());
    conn.stop_group(ACP_PROBE_STOP_GRACE);
    caps
}

#[cfg(unix)]
fn acp_agent_line(name: &str, result: &Result<hq_acp::Capabilities, String>) -> Line {
    match result {
        Ok(c) => {
            let yes_no = |b: bool| if b { "yes" } else { "no" };
            Line(
                "ok",
                format!(
                    "{name}: {} {} (resume {}, HTTP MCP {})",
                    c.agent_name,
                    c.agent_version,
                    yes_no(c.resume || c.load_session),
                    yes_no(c.mcp_http)
                ),
            )
        }
        Err(why) => Line("warn", format!("{name}: {why}")),
    }
}

/// The ACP profiles in the config, asked to `initialize` and nothing more: no session is opened and
/// no model is called, so it costs nothing. Silent when no profile uses ACP.
#[cfg(unix)]
fn report_acp_agents(config: &HqConfig) {
    let mut lines = Vec::new();
    for (name, profile) in &config.agent_host.harness_profiles {
        if profile.transport.as_deref() != Some("acp") {
            continue;
        }
        let result = hq_tools::harness_session::resolve_in(&config.agent_host, name)
            .and_then(|h| h.acp_command())
            .map_err(|e| e.to_string())
            .and_then(|command| {
                let env: Vec<_> = profile
                    .env
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                probe_acp(&command, &env)
            });
        lines.push(acp_agent_line(name, &result));
    }
    if lines.is_empty() {
        return;
    }
    println!("\nACP agents (initialize only, no session is opened)");
    for Line(label, text) in lines {
        println!("  {label}  {text}");
    }
}

#[cfg(not(unix))]
fn report_acp_agents(_config: &HqConfig) {}

fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(tool).is_file()))
}

/// The machine profile only sees configured and reachable; this sends one
/// real query per configured backend (one request of Brave's quota).
async fn report_web_search(config: &HqConfig) {
    println!("\nWeb search (one test query per configured backend)");
    let statuses = hq_tools_web::web::probe_search_backends(
        config.searxng_url.as_deref(),
        config.brave_api_key.as_deref(),
        config.web_search_native,
    )
    .await;
    for status in &statuses {
        let label = match (status.configured, status.answered) {
            (false, _) => "--",
            (true, Some(true)) => "ok",
            // Web search is optional, so an unreachable backend is a warning.
            (true, _) => "warn",
        };
        println!("  {label}  {}", status.detail);
    }
    if !statuses.iter().any(|s| s.answered == Some(true)) {
        println!(
            "  warn  no backend answered, so web_search will fail. Check the network, set \
             `web_search_native: true`, point `searxng_url` at a SearxNG instance, or set \
             `brave_api_key` (or HQ_BRAVE_API_KEY)."
        );
    }
}

/// Whether there is a recent backup. A gap is a warning, not a failure: the machine works, but
/// losing it would lose the vault with nothing to restore from.
fn report_backup(config: &HqConfig) {
    println!("\nBackup");
    for line in backup_lines(&hq_backup::health::assess(
        config.backup.enabled,
        config.backup.dir.as_deref(),
        std::time::SystemTime::now(),
    )) {
        println!("{line}");
    }
}

fn backup_lines(health: &hq_backup::health::Health) -> Vec<String> {
    use hq_backup::health::Health;
    match (health.problem(), health) {
        (Some(problem), _) => vec![format!("  warn  {problem}")],
        (None, Health::Fresh { age }) => {
            let hours = age.as_secs() / 3600;
            vec![format!("  ok  newest backup is {hours} h old")]
        }
        (None, _) => Vec::new(),
    }
}

/// Whether model-written shell commands are isolated, refused or running bare.
fn report_agent_sandbox(config: &HqConfig) {
    let sb = &config.agent_host.sandbox;
    println!("\nCoding-agent sandbox");
    use hq_core::config::SandboxProfile;
    let profile = match sb.profile {
        SandboxProfile::Open => {
            "open: agents read and write your files, but not HQ's own keys or other accounts' logins"
        }
        SandboxProfile::Strict => {
            "strict: agents reach their project and the allowed network addresses only"
        }
    };
    println!("  --  default profile is {profile}");
    if sb.strict_paths.is_empty() {
        println!("  --  no strict_paths: every folder runs under the default profile");
        return;
    }
    println!(
        "  ok  strict (egress allowlist, no credentials) under: {}",
        sb.strict_paths.join(", ")
    );
    let mut allowed = vec!["api.anthropic.com".to_string()];
    allowed.extend(config.agent_host.agent_mcp_url.clone());
    allowed.extend(sb.allow_domains.clone());
    println!("  --  network allowlist in force: {}", allowed.join(", "));
}

fn report_bash_sandbox(config: &HqConfig) -> usize {
    use hq_agent::bash_sandbox::{BashSettings, SandboxStatus, host_sandbox_status};

    let settings = BashSettings::from_config(&config.governance.bash, Vec::new());
    let status = host_sandbox_status(&settings);
    let (label, text) = status.describe();
    println!("\nBash sandbox");
    println!("  {label}  {text}");
    usize::from(status == SandboxStatus::Refusing)
}

/// Surface skills that can never fire. Non-fatal — `hq skills validate` is the
/// command that exits non-zero.
fn report_skill_issues(config: &HqConfig) -> usize {
    use hq_tools::skill_model::validate::Severity;

    let skills_dir = hq_core::skills_dir(&config.vault_path);
    let issues = super::skills::all_skill_issues(config, &skills_dir);
    let errors = issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .count();

    println!("\nSkills");
    if issues.is_empty() {
        println!(
            "  ok  {} skills, no issues",
            hq_tools::skill_model::parse::list_skills(&skills_dir).len()
        );
        return 0;
    }
    for issue in issues.iter().take(10) {
        let label = match issue.severity {
            Severity::Error => "FAIL",
            Severity::Warning => "warn",
        };
        println!("  {label}  {}: {}", issue.skill, issue.message);
    }
    if errors > 0 {
        println!("  run `hq skills validate` for the full report");
    }
    errors
}

/// A missing or stale machine profile means every agent prompt is guessing
/// about what is installed.
fn report_machine_profile(config: &HqConfig) {
    let path = config.vault_path.join("_system/MACHINE.md");
    println!("\nMachine profile");
    match std::fs::metadata(&path).and_then(|m| m.modified()) {
        Ok(modified) => {
            let age = modified.elapsed().unwrap_or_default();
            let mins = age.as_secs() / 60;
            if age > std::time::Duration::from_secs(6 * 3600) {
                println!(
                    "  warn  {} is {mins} minutes old — is the daemon running?",
                    path.display()
                );
            } else {
                println!("  ok  refreshed {mins} minutes ago");
            }
        }
        Err(_) => println!(
            "  warn  no _system/MACHINE.md — agents cannot tell which CLIs are installed. \
             Start the daemon, or it is written within 30s of `hq start`."
        ),
    }
}

/// Hosts with sessions that are not answering right now, and whether this machine stays awake
/// for its own agents. Silent when there is nothing to say and keep-awake is at its default.
fn report_agent_hosts(config: &HqConfig) {
    let outages = hq_db::Database::open_existing(&config.db_path())
        .ok()
        .and_then(|db| hq_db::host_outages::list(&db).ok())
        .unwrap_or_default();
    let lines = agent_host_lines(
        &outages,
        config.agent_host.keep_awake,
        chrono::Utc::now().timestamp(),
    );
    if lines.is_empty() {
        return;
    }
    println!("\nAgent hosts");
    for Line(label, text) in lines {
        println!("  {label}  {text}");
    }
}

fn agent_host_lines(
    outages: &[hq_db::host_outages::Outage],
    keep_awake: hq_core::config::KeepAwake,
    now: i64,
) -> Vec<Line> {
    use hq_core::config::KeepAwake;
    let mut lines: Vec<Line> = outages
        .iter()
        .map(|o| {
            Line(
                "warn",
                format!(
                    "{} has not answered for {} minutes ({})",
                    o.host,
                    o.minutes(now),
                    o.detail
                ),
            )
        })
        .collect();
    match keep_awake {
        KeepAwake::WhileSessions => lines.push(Line(
            "ok",
            "this machine's host keeps it awake while agents run (agent_host.keep_awake)".into(),
        )),
        KeepAwake::Off if !outages.is_empty() => lines.push(Line(
            "--",
            "a host that sleeps stops its agents: set agent_host.keep_awake: while_sessions in \
             that machine's config"
                .into(),
        )),
        KeepAwake::Off => {}
    }
    lines
}

/// The chat relays HQ is set to run, and whether each is answering. A relay that died leaves a
/// status file that says "connected"; the heartbeat in it is what shows the relay is really there.
/// Returns how many are not.
fn report_chat_relays(config: &HqConfig) -> usize {
    use hq_relay::relay_health::{assess, read_relay_status};
    let now = chrono::Utc::now().timestamp();
    let configured = [
        (
            "Telegram",
            "telegram",
            config.relay.telegram_enabled && config.relay.telegram_token.is_some(),
        ),
        (
            "Discord",
            "discord",
            config.relay.discord_enabled && config.relay.discord_token.is_some(),
        ),
    ];
    let mut lines = Vec::new();
    for (name, platform, on) in configured {
        if on {
            let status = read_relay_status(&config.vault_path, platform);
            lines.push(relay_line(name, &assess(status.as_ref(), now)));
        }
    }
    if lines.is_empty() {
        return 0;
    }
    println!("\nChat relays");
    let mut problems = 0;
    for Line(label, text) in lines {
        if label != "ok" {
            problems += 1;
        }
        println!("  {label}  {text}");
    }
    problems
}

fn relay_line(name: &str, health: &hq_relay::relay_health::Health) -> Line {
    use hq_relay::relay_health::Health;
    let age = |secs: i64| match secs {
        0..=89 => format!("{secs}s ago"),
        90..=5399 => format!("{} min ago", secs / 60),
        _ => format!("{} h ago", secs / 3600),
    };
    match health {
        Health::NeverStarted => Line(
            "warn",
            format!("{name} is on in the config but has never reported in: HQ is not running it"),
        ),
        Health::Up { seen_secs_ago } => Line(
            "ok",
            format!("{name} connected, last confirmed {}", age(*seen_secs_ago)),
        ),
        Health::Silent { seen_secs_ago } => Line(
            "warn",
            format!(
                "{name} last confirmed {} and has said nothing since: the relay is probably not \
                 running, and messages to the bot go unanswered",
                age(*seen_secs_ago)
            ),
        ),
        Health::Down(reason) => Line("warn", format!("{name} is down: {reason}")),
    }
}

/// The daemon refreshes its report every tick, a few seconds apart; this much silence means it is
/// not running.
const WATCH_REPORT_MAX_AGE_SECS: i64 = 120;

/// The watcher that keeps search current, and how current each index actually is.
fn report_search_index(config: &HqConfig) {
    use hq_daemon::vault_watch::status;

    let report = status::read(&config.vault_path);
    let worker = hq_daemon::embedding_worker::read(&config.vault_path);
    let freshness = hq_db::Database::open_existing(&config.db_path())
        .ok()
        .and_then(|db| db.with_conn(hq_db::search::index_freshness).ok());
    println!("\nSearch index");
    let lines = search_index_lines(
        config.vault_watch.enabled,
        report.as_ref(),
        freshness.as_ref(),
        chrono::Utc::now(),
    );
    for Line(label, text) in lines {
        println!("  {label}  {text}");
    }
    // Lite, and a mobile instance with its data saver on and remote embeddings, run no worker, so there is
    // nothing to report and "no report yet" would never clear.
    if config.embeds_notes() {
        for Line(label, text) in embedding_worker_lines(worker.as_ref(), chrono::Utc::now()) {
            println!("  {label}  {text}");
        }
    }
}

/// What the background embedder is doing. It holds off for longer after each provider failure,
/// which is worth saying: until it recovers, semantic search falls behind keyword search.
fn embedding_worker_lines(
    worker: Option<&hq_daemon::embedding_worker::EmbeddingWorkerStatus>,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<Line> {
    let Some(worker) = worker else {
        return vec![Line(
            "--",
            "no embedding report yet; the daemon writes one after its first embedding pass".into(),
        )];
    };
    let last_pass = worker
        .last_pass_at
        .as_deref()
        .and_then(parse_time)
        .map_or("not yet".to_string(), |t| ago(t, now));
    let mut lines = vec![Line(
        "--",
        format!(
            "embedding worker: {} embedded since the daemon started, last pass {last_pass}",
            worker.embedded
        ),
    )];
    if worker.backoff_secs > 0 {
        lines.push(Line(
            "warn",
            format!(
                "embedding is holding off for {} s after a provider failure: {}",
                worker.backoff_secs,
                worker.last_error.as_deref().unwrap_or("no reason recorded")
            ),
        ));
    }
    if worker.unreadable > 0 {
        lines.push(Line(
            "--",
            format!(
                "{} note(s) could not be read for embedding",
                worker.unreadable
            ),
        ));
    }
    if !worker.unreadable_paths.is_empty() {
        lines.push(Line(
            "--",
            format!("skipping now: {}", worker.unreadable_paths.join(", ")),
        ));
    }
    lines
}

fn ago(since: chrono::DateTime<chrono::Utc>, now: chrono::DateTime<chrono::Utc>) -> String {
    let secs = (now - since).num_seconds().max(0);
    match secs {
        0..=89 => format!("{secs}s ago"),
        90..=5399 => format!("{} min ago", secs / 60),
        _ => format!("{} h ago", secs / 3600),
    }
}

fn parse_time(text: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|t| t.with_timezone(&chrono::Utc))
}

fn search_index_lines(
    watcher_enabled: bool,
    report: Option<&hq_daemon::vault_watch::VaultWatchStatus>,
    freshness: Option<&hq_db::search::IndexFreshness>,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<Line> {
    let mut lines = Vec::new();
    match (watcher_enabled, report) {
        (false, _) => lines.push(Line(
            "--",
            "watcher off (vault_watch.enabled is false); search refreshes on the scheduled scan, \
             every 30 minutes"
                .into(),
        )),
        (true, None) => lines.push(Line(
            "warn",
            "no watcher report yet. The daemon writes it within seconds of `hq start`; if it is \
             running, check its log"
                .into(),
        )),
        (true, Some(report)) => lines.extend(watcher_lines(report, now)),
    }
    if let Some(freshness) = freshness {
        lines.extend(freshness_lines(freshness, now));
    }
    lines
}

fn watcher_lines(
    report: &hq_daemon::vault_watch::VaultWatchStatus,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<Line> {
    use hq_daemon::vault_watch::WatchState;

    let mut lines = Vec::new();
    let reported = parse_time(&report.updated_at);
    if let Some(reported) = reported
        && (now - reported).num_seconds() > WATCH_REPORT_MAX_AGE_SECS
    {
        lines.push(Line(
            "warn",
            format!(
                "the watcher report is {}; is the daemon running?",
                ago(reported, now).replace(" ago", " old")
            ),
        ));
    }

    let roots = report.roots.join(", ");
    let last_event = report
        .last_notification_at
        .as_deref()
        .and_then(parse_time)
        .map_or("none yet".to_string(), |t| ago(t, now));
    lines.push(match report.state {
        WatchState::Watching => Line(
            "ok",
            format!(
                "watching {roots} with file events; {} waiting; last event {last_event}",
                report.queue_depth
            ),
        ),
        WatchState::Polling => Line(
            "ok",
            format!(
                "polling {roots} for changes (file events are not available here); {} waiting",
                report.queue_depth
            ),
        ),
        WatchState::CatchingUp => Line(
            "warn",
            "watcher started but its first scan has not finished; search may be behind until it has"
                .into(),
        ),
        WatchState::NotWatching => Line(
            "warn",
            format!(
                "not watching: {}. The scheduled scan keeps search current, every 30 minutes",
                report.detail.as_deref().unwrap_or("no reason recorded")
            ),
        ),
    });

    if let Some(finished) = report.last_scan_finished_at.as_deref().and_then(parse_time) {
        lines.push(Line(
            "--",
            format!(
                "last full scan finished {} ({} since the daemon started)",
                ago(finished, now),
                report.full_scans
            ),
        ));
    }
    let lost = report.queue_overflows + report.watcher_overflows + report.dropped_events;
    if lost > 0 {
        lines.push(Line(
            "--",
            format!(
                "events were lost {} time(s) and recovered with a full scan",
                report.queue_overflows
                    + report.watcher_overflows
                    + u64::from(report.dropped_events > 0)
            ),
        ));
    }
    if report.abandoned > 0 {
        lines.push(Line(
            "warn",
            format!(
                "{} update(s) failed after retries; the scheduled scan will pick them up",
                report.abandoned
            ),
        ));
    }
    if report.files_failed > 0 {
        lines.push(Line(
            "warn",
            format!(
                "{} note(s) could not be read and were left as the index had them",
                report.files_failed
            ),
        ));
    }
    lines
}

fn freshness_lines(
    f: &hq_db::search::IndexFreshness,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let synced = f
        .last_synced_at
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map_or(String::new(), |t| {
            format!("; last note indexed {}", ago(t, now))
        });
    lines.push(Line(
        "ok",
        format!("{} notes in the keyword index{synced}", f.keyword_indexed),
    ));
    if f.awaiting_embedding == 0 {
        lines.push(Line(
            "ok",
            format!("all {} notes have an embedding", f.embedded),
        ));
    } else {
        lines.push(Line(
            "warn",
            format!(
                "{} of {} notes await an embedding ({} embedded). Embedding runs apart from \
                 search, so keyword results are current while semantic results lag",
                f.awaiting_embedding, f.keyword_indexed, f.embedded
            ),
        ));
    }
    if f.stale_embeddings > 0 {
        lines.push(Line(
            "--",
            format!(
                "{} embedding(s) were made from an older version of their note and are queued to be redone",
                f.stale_embeddings
            ),
        ));
    }
    if f.orphan_embeddings > 0 {
        lines.push(Line(
            "warn",
            format!(
                "{} embedding(s) belong to notes that are gone; the next scan removes them",
                f.orphan_embeddings
            ),
        ));
    }
    lines
}

const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// One line of the backend section: a label (`ok`, `warn`, `FAIL`, `--`) and text.
#[derive(Debug, PartialEq)]
struct Line(&'static str, String);

/// Where config and vault resolve to, and whether any LLM backend is configured.
/// Pure over its inputs so tests need no filesystem or environment.
fn describe_backend(
    config: &HqConfig,
    config_path: &std::path::Path,
    config_exists: bool,
    vault_exists: bool,
) -> Vec<Line> {
    let config_line = if config_exists {
        Line(
            "ok",
            format!("config loaded from {}", config_path.display()),
        )
    } else {
        Line(
            "warn",
            format!(
                "{} does not exist, running on defaults",
                config_path.display()
            ),
        )
    };
    let vault_line = if vault_exists {
        Line("ok", format!("vault {}", config.vault_path.display()))
    } else {
        Line(
            "FAIL",
            format!("vault {} does not exist", config.vault_path.display()),
        )
    };
    let legacy = config.has_llm_key();
    let llm_line = if config.backends.is_configured() {
        Line(
            "ok",
            format!(
                "backend chain: {}",
                config.backends.chain_order().join(" -> ")
            ),
        )
    } else if legacy {
        Line(
            "ok",
            "LLM provider configured via legacy api keys / providers".to_string(),
        )
    } else if config.local_only {
        Line(
            "warn",
            "no cloud backend configured (local_only: Ollama only)".to_string(),
        )
    } else {
        Line(
            "FAIL",
            "no LLM backend configured: set `backends:` or an API key in the config".to_string(),
        )
    };
    vec![config_line, vault_line, llm_line]
}

/// Bytes read from the top of an `hq` on PATH, enough for a `#!` line.
const SHEBANG_BYTES: usize = 64;

/// Every `hq` on `path` in lookup order, without repeats.
fn hq_on_path(path: &std::ffi::OsStr) -> Vec<std::path::PathBuf> {
    let mut seen = Vec::new();
    for dir in std::env::split_paths(path) {
        let candidate = dir.join("hq");
        if candidate.is_file() && !seen.contains(&candidate) {
            seen.push(candidate);
        }
    }
    seen
}

/// Lines about the `hq` binaries on PATH: an old Bun-era script fails with "env: bun", and an hq
/// earlier on PATH than this one is the one a shell runs. `head` reads a file's first bytes.
fn install_lines(
    found: &[std::path::PathBuf],
    this: &std::path::Path,
    head: impl Fn(&std::path::Path) -> Vec<u8>,
) -> Vec<Line> {
    let resolved = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let same = |p: &std::path::Path| resolved(p) == resolved(this);
    let mut lines = Vec::new();
    if let Some(first) = found.first().filter(|f| !same(f)) {
        lines.push(Line(
            "warn",
            format!(
                "{} comes first on PATH, so `hq` there runs that binary, not this one ({})",
                first.display(),
                this.display()
            ),
        ));
    }
    for path in found.iter().filter(|p| !same(p)) {
        let top = head(path);
        if top.starts_with(b"#!") && String::from_utf8_lossy(&top).contains("bun") {
            lines.push(Line(
                "FAIL",
                format!(
                    "{} is the old Bun-based hq; remove it (`rm {}`)",
                    path.display(),
                    path.display()
                ),
            ));
        }
    }
    lines
}

fn report_install() -> usize {
    let Some(path) = std::env::var_os("PATH") else {
        return 0;
    };
    let Ok(this) = std::env::current_exe() else {
        return 0;
    };
    let head = |p: &std::path::Path| {
        use std::io::Read;
        let mut buf = vec![0; SHEBANG_BYTES];
        let n = std::fs::File::open(p)
            .and_then(|mut f| f.read(&mut buf))
            .unwrap_or(0);
        buf.truncate(n);
        buf
    };
    let lines = install_lines(&hq_on_path(&path), &this, head);
    if lines.is_empty() {
        return 0;
    }
    println!("\nInstall");
    let fails = lines.iter().filter(|l| l.0 == "FAIL").count();
    for Line(label, text) in lines {
        println!("  {label}  {text}");
    }
    fails
}

type Dial = std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<()>> + Send>>;

/// What the probe dials for `entry`, as shown, and the dial.
fn probe_dial(entry: &hq_core::config::BackendEntry) -> Option<(String, Dial)> {
    #[cfg(unix)]
    if let Some(path) = entry.unix_socket.clone() {
        let shown = format!("unix:{}", path.display());
        let dial = async move { tokio::net::UnixStream::connect(path).await.map(drop) };
        return Some((shown, Box::pin(dial)));
    }
    let target = probe_target(&entry.resolved_endpoint()?)?;
    let addr = target.clone();
    let dial = async move { tokio::net::TcpStream::connect(addr).await.map(drop) };
    Some((target, Box::pin(dial)))
}

/// The `host:port` a plain TCP probe should dial for an endpoint URL.
fn probe_target(endpoint: &str) -> Option<String> {
    let url = reqwest::Url::parse(endpoint).ok()?;
    let port = url.port_or_known_default()?;
    Some(format!("{}:{port}", url.host_str()?))
}

fn uses_copilot(config: &HqConfig) -> bool {
    use hq_core::config::BackendKind;
    config.backends.backends.iter().any(|b| {
        b.enabled
            && matches!(
                b.kind,
                BackendKind::GithubCopilotApi | BackendKind::GithubCopilotCli
            )
    })
}

/// Names the Copilot credential source without ever printing a token.
async fn copilot_credential_line(copilot_in_use: bool) -> Line {
    if let Some(var) = hq_llm::copilot::env_token_source() {
        return Line("ok", format!("Copilot credential: env var {var}"));
    }
    match hq_llm::CopilotProvider::resolve_raw_token().await {
        Ok(_) => Line("ok", "Copilot credential: `gh auth token`".to_string()),
        Err(_) if copilot_in_use => Line(
            "FAIL",
            "Copilot backend configured but no credential: set COPILOT_GITHUB_TOKEN, \
             GH_TOKEN or GITHUB_TOKEN, or run `gh auth login`"
                .to_string(),
        ),
        Err(_) => Line(
            "--",
            "Copilot credential: none (no Copilot backend configured)".to_string(),
        ),
    }
}

/// Dial the primary backend's endpoint, or its unix socket when it has one (no credentials sent).
async fn probe_primary(config: &HqConfig) -> Option<Line> {
    let entry = config.backends.backend(&config.backends.primary)?;
    let (target, dial) = probe_dial(entry)?;
    let name = &entry.name;
    Some(match tokio::time::timeout(PROBE_TIMEOUT, dial).await {
        Ok(Ok(_)) => Line(
            "ok",
            format!("primary backend `{name}` reachable at {target}"),
        ),
        Ok(Err(e)) => Line(
            "FAIL",
            format!("primary backend `{name}` unreachable at {target}: {e}"),
        ),
        Err(_) => Line(
            "FAIL",
            format!("primary backend `{name}` timed out at {target}"),
        ),
    })
}

/// A default model nobody chose whose provider has no key, with the model `hq env` would move it to.
fn keyless_default_line(config: &HqConfig) -> Option<Line> {
    let keyed = super::env::keyed_providers(config, &[]);
    let mut moved = config.clone();
    let target = hq_core::setup_provider::follow_keys(&mut moved, keyed)?;
    Some(Line(
        "warn",
        format!(
            "default model `{}` belongs to a provider with no key; set `default_model: {target}` \
             (what `hq env set` picks for the key you have) or add that provider's key",
            config.default_model
        ),
    ))
}

async fn report_backend(config: &HqConfig) -> usize {
    println!("\nBackend");
    let config_path = HqConfig::config_read_path();
    let mut lines = describe_backend(
        config,
        &config_path,
        config_path.exists(),
        config.vault_path.exists(),
    );
    let has_backend = config.backends.is_configured() || config.has_llm_key() || config.local_only;
    lines.push(copilot_credential_line(uses_copilot(config)).await);
    lines.extend(probe_primary(config).await);
    if has_backend {
        let result = super::model_probe::probe_default_model(config).await;
        let (label, text) = super::model_probe::describe(&config.default_model, &result);
        lines.push(Line(label, text));
        lines.extend(keyless_default_line(config));
    }
    let fails = lines.iter().filter(|l| l.0 == "FAIL").count();
    for Line(label, text) in lines {
        println!("  {label}  {text}");
    }
    fails
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn labels(lines: &[Line]) -> Vec<&'static str> {
        lines.iter().map(|l| l.0).collect()
    }

    #[cfg(unix)]
    const FAKE_ACP: &str = r#"read -r line; printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"mcpCapabilities":{"http":true}},"agentInfo":{"name":"fake","version":"9"}}}\n'; sleep 30"#;

    #[cfg(unix)]
    #[test]
    fn an_acp_agent_that_answers_initialize_is_reported_with_what_it_can_do() {
        let command = vec!["sh".to_string(), "-c".to_string(), FAKE_ACP.to_string()];
        let probed = probe_acp(&command, &[]);
        let Line(label, text) = acp_agent_line("fake-acp", &probed);
        assert_eq!(label, "ok");
        assert_eq!(text, "fake-acp: fake 9 (resume yes, HTTP MCP yes)");
    }

    #[cfg(unix)]
    #[test]
    fn an_acp_agent_that_cannot_start_or_stays_silent_is_a_warning() {
        let missing = probe_acp(&["/nonexistent/acp-agent".to_string()], &[]);
        let Line(label, text) = acp_agent_line("gone", &missing);
        assert_eq!(label, "warn");
        assert!(text.starts_with("gone: could not start"), "{text}");
        let exits = probe_acp(
            &["sh".to_string(), "-c".to_string(), "exit 2".to_string()],
            &[],
        );
        assert!(exits.is_err());
    }

    #[test]
    fn a_relay_is_ok_only_when_it_is_really_there() {
        use hq_relay::relay_health::Health;
        let line = |h| relay_line("Telegram", &h);
        assert_eq!(line(Health::Up { seen_secs_ago: 30 }).0, "ok");
        for bad in [
            Health::NeverStarted,
            Health::Silent {
                seen_secs_ago: 7_200,
            },
            Health::Down("Telegram rejected the bot token".into()),
        ] {
            assert_eq!(line(bad).0, "warn");
        }
        let silent = line(Health::Silent {
            seen_secs_ago: 7_200,
        });
        assert!(silent.1.contains("2 h ago"));
        assert!(
            line(Health::Down("token rejected".into()))
                .1
                .contains("token rejected")
        );
    }

    #[test]
    fn a_silent_host_is_named_and_keep_awake_suggested() {
        use hq_core::config::KeepAwake;
        let outage = hq_db::host_outages::Outage {
            host: "laptop".into(),
            since: 1_000,
            detail: "connect timed out".into(),
            alert_item_id: None,
        };
        assert!(agent_host_lines(&[], KeepAwake::Off, 2_000).is_empty());
        let lines = agent_host_lines(std::slice::from_ref(&outage), KeepAwake::Off, 1_600);
        assert_eq!(labels(&lines), ["warn", "--"]);
        assert!(lines[0].1.contains("laptop") && lines[0].1.contains("10 minutes"));
        assert!(lines[1].1.contains("keep_awake"));
        let lines = agent_host_lines(&[], KeepAwake::WhileSessions, 2_000);
        assert_eq!(labels(&lines), ["ok"]);
    }

    #[cfg(unix)]
    #[test]
    fn state_rule_overrides_are_named_and_a_broken_file_warns() {
        let dir = Path::new("/home/user/.hq/detect");
        let none = hq_host::OverrideReport::default();
        let lines = state_rule_lines(dir, &none);
        assert_eq!(labels(&lines), vec!["ok"]);
        assert!(lines[0].1.contains("built-in rules only"));

        let mixed = hq_host::OverrideReport {
            loaded: vec!["copilot".into()],
            problems: vec!["/home/user/.hq/detect/x.toml: expected a value".into()],
        };
        let lines = state_rule_lines(dir, &mixed);
        assert_eq!(labels(&lines), vec!["ok", "warn"]);
        assert!(lines[0].1.contains("copilot"));
        assert!(lines[1].1.contains("x.toml"));
    }

    #[test]
    fn a_missing_or_old_backup_is_a_warning_and_a_fresh_one_is_ok() {
        use hq_backup::health::Health;
        use std::time::Duration;
        let none = backup_lines(&Health::NotSetUp);
        assert_eq!(none.len(), 1);
        assert!(
            none[0].starts_with("  warn  No backup is set up"),
            "{none:?}"
        );
        let stale = backup_lines(&Health::Stale {
            age: Duration::from_secs(5 * 86400),
            failed: false,
        });
        assert_eq!(stale, ["  warn  The last backup was 5 days ago."]);
        let fresh = backup_lines(&Health::Fresh {
            age: Duration::from_secs(3 * 3600),
        });
        assert_eq!(fresh, ["  ok  newest backup is 3 h old"]);
    }

    #[test]
    fn an_old_bun_hq_fails_and_one_earlier_on_path_warns() {
        let this = Path::new("/new/hq");
        let found = [
            std::path::PathBuf::from("/old/hq"),
            std::path::PathBuf::from("/new/hq"),
        ];
        let bun = |p: &Path| {
            if p == Path::new("/old/hq") {
                b"#!/usr/bin/env bun\n".to_vec()
            } else {
                Vec::new()
            }
        };
        assert_eq!(labels(&install_lines(&found, this, bun)), ["warn", "FAIL"]);
        assert!(install_lines(&found[1..], this, bun).is_empty());
    }

    #[test]
    fn no_backend_is_a_failure_and_missing_config_a_warning() {
        let config = HqConfig::default();
        let lines = describe_backend(&config, Path::new("/nope/config.yaml"), false, true);
        assert_eq!(labels(&lines), ["warn", "ok", "FAIL"]);
    }

    #[test]
    fn legacy_api_key_counts_as_configured_and_is_never_printed() {
        let config = HqConfig {
            openrouter_api_key: Some("sk-test".into()),
            ..HqConfig::default()
        };
        let lines = describe_backend(&config, Path::new("/c.yaml"), true, false);
        assert_eq!(labels(&lines), ["ok", "FAIL", "ok"]);
        assert!(lines.iter().all(|l| !l.1.contains("sk-test")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_probe_dials_a_backends_unix_socket_when_it_has_one() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("llm.sock");
        let entry = hq_core::config::BackendEntry {
            name: "laptop".into(),
            kind: hq_core::config::BackendKind::OpenaiCompatible,
            endpoint: Some("http://localhost/v1".into()),
            credential_env: None,
            model: None,
            effort: None,
            wire: Default::default(),
            enabled: true,
            unix_socket: Some(socket.clone()),
            prompted_tools: false,
        };
        let (shown, dial) = probe_dial(&entry).unwrap();
        assert_eq!(shown, format!("unix:{}", socket.display()));
        assert!(dial.await.is_err(), "nothing listens yet");
        let _listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let (_, dial) = probe_dial(&entry).unwrap();
        assert!(dial.await.is_ok());
    }

    #[test]
    fn probe_target_uses_known_default_ports() {
        assert_eq!(
            probe_target("https://api.githubcopilot.com").as_deref(),
            Some("api.githubcopilot.com:443")
        );
        assert_eq!(
            probe_target("http://localhost:11434/v1").as_deref(),
            Some("localhost:11434")
        );
        assert_eq!(probe_target("not a url"), None);
    }
    #[test]
    fn egress_report_fails_only_for_a_lite_config_with_something_refused() {
        let none = |_: &str| None;
        let mut cfg = HqConfig {
            openrouter_api_key: Some("k".into()),
            ..HqConfig::default()
        };
        assert!(
            run_egress_with(&cfg, &none).is_ok(),
            "the full profile only reports"
        );

        cfg.profile = hq_core::config::Profile::Lite;
        assert!(
            run_egress_with(&cfg, &none).is_err(),
            "lite refuses a configured OpenRouter key"
        );

        cfg.lite.allow_egress = vec!["openrouter".into()];
        assert!(
            run_egress_with(&cfg, &none).is_ok(),
            "listing the item allows it"
        );

        // The environment counts too: a key exported in the shell is refused.
        let env = |n: &str| (n == "ANTHROPIC_API_KEY").then(|| "k".to_string());
        assert!(run_egress_with(&cfg, &env).is_err());
    }

    mod search_index {
        use super::*;
        use chrono::{Duration, TimeZone, Utc};
        use hq_daemon::vault_watch::{PipelineStats, VaultWatchStatus, WatchState};
        use hq_db::search::IndexFreshness;

        fn now() -> chrono::DateTime<Utc> {
            Utc.with_ymd_and_hms(2026, 10, 15, 12, 0, 0).unwrap()
        }

        fn report(state: WatchState) -> VaultWatchStatus {
            let mut r = PipelineStats::default().snapshot();
            r.state = state;
            r.updated_at = now().to_rfc3339();
            r
        }

        fn texts(lines: &[Line]) -> String {
            lines
                .iter()
                .map(|l| format!("{} {}", l.0, l.1))
                .collect::<Vec<_>>()
                .join("\n")
        }

        #[test]
        fn a_watcher_that_is_switched_off_says_so_and_names_the_fallback() {
            let lines = search_index_lines(false, None, None, now());
            assert_eq!(labels(&lines), vec!["--"]);
            assert!(texts(&lines).contains("30 minutes"));
        }

        #[test]
        fn no_report_yet_is_a_warning_not_silence() {
            let lines = search_index_lines(true, None, None, now());
            assert_eq!(labels(&lines), vec!["warn"]);
        }

        #[test]
        fn a_running_watcher_shows_its_roots_queue_and_last_event() {
            let mut r = report(WatchState::Watching);
            r.queue_depth = 3;
            r.last_notification_at = Some((now() - Duration::seconds(42)).to_rfc3339());
            let lines = search_index_lines(true, Some(&r), None, now());
            let text = texts(&lines);
            assert_eq!(labels(&lines)[0], "ok");
            assert!(text.contains("Notebooks"), "{text}");
            assert!(text.contains("3 waiting"), "{text}");
            assert!(text.contains("42s ago"), "{text}");
        }

        #[test]
        fn a_watcher_that_is_down_is_degraded_with_its_reason() {
            let mut r = report(WatchState::NotWatching);
            r.detail = Some("Notebooks does not exist yet".into());
            let text = texts(&search_index_lines(true, Some(&r), None, now()));
            assert!(
                text.starts_with("warn not watching: Notebooks does not exist yet"),
                "{text}"
            );
            assert!(text.contains("scheduled scan"), "{text}");
        }

        #[test]
        fn search_is_not_called_current_before_the_first_scan_finishes() {
            let lines =
                search_index_lines(true, Some(&report(WatchState::CatchingUp)), None, now());
            assert_eq!(labels(&lines), vec!["warn"]);
            assert!(texts(&lines).contains("first scan has not finished"));
        }

        #[test]
        fn a_polling_watcher_is_ok_but_says_events_are_unavailable() {
            let text = texts(&search_index_lines(
                true,
                Some(&report(WatchState::Polling)),
                None,
                now(),
            ));
            assert!(text.starts_with("ok polling"), "{text}");
            assert!(text.contains("not available"), "{text}");
        }

        #[test]
        fn a_report_the_daemon_stopped_updating_is_called_stale() {
            let mut r = report(WatchState::Watching);
            r.updated_at = (now() - Duration::minutes(10)).to_rfc3339();
            let lines = search_index_lines(true, Some(&r), None, now());
            assert_eq!(labels(&lines)[0], "warn");
            assert!(texts(&lines).contains("10 min old"), "{}", texts(&lines));
        }

        #[test]
        fn lost_events_and_failed_updates_are_surfaced() {
            let mut r = report(WatchState::Watching);
            r.watcher_overflows = 2;
            r.dropped_events = 9;
            r.abandoned = 1;
            r.files_failed = 4;
            r.full_scans = 3;
            r.last_scan_finished_at = Some((now() - Duration::minutes(5)).to_rfc3339());
            let text = texts(&search_index_lines(true, Some(&r), None, now()));
            assert!(text.contains("events were lost 3 time(s)"), "{text}");
            assert!(text.contains("warn 1 update(s) failed"), "{text}");
            assert!(text.contains("warn 4 note(s) could not be read"), "{text}");
            assert!(
                text.contains("last full scan finished 5 min ago (3 since"),
                "{text}"
            );
        }

        #[test]
        fn the_embedding_worker_reports_its_back_off_and_its_reason() {
            use hq_daemon::embedding_worker::EmbedStats;

            assert_eq!(labels(&embedding_worker_lines(None, now())), vec!["--"]);

            let stats = EmbedStats::default();
            stats
                .embedded
                .store(12, std::sync::atomic::Ordering::Relaxed);
            let healthy = embedding_worker_lines(Some(&stats.snapshot()), now());
            assert_eq!(labels(&healthy), vec!["--"]);
            assert!(texts(&healthy).contains("12 embedded since the daemon started"));

            stats
                .backoff_secs
                .store(120, std::sync::atomic::Ordering::Relaxed);
            *stats.last_error.lock().unwrap() = Some("rate limited".into());
            let backing_off = embedding_worker_lines(Some(&stats.snapshot()), now());
            assert_eq!(labels(&backing_off), vec!["--", "warn"]);
            assert!(texts(&backing_off).contains("holding off for 120 s"));
            assert!(texts(&backing_off).contains("rate limited"));
        }

        #[test]
        fn notes_the_embedder_is_skipping_are_named() {
            use hq_daemon::embedding_worker::EmbedStats;

            let stats = EmbedStats::default();
            stats
                .unreadable
                .store(2, std::sync::atomic::Ordering::Relaxed);
            *stats.unreadable_paths.lock().unwrap() = vec![
                "Notebooks/a-broken.md".to_string(),
                "skills/old/SKILL.md".to_string(),
            ];

            let text = texts(&embedding_worker_lines(Some(&stats.snapshot()), now()));

            assert!(text.contains("2 note(s) could not be read for embedding"));
            assert!(
                text.contains("skipping now: Notebooks/a-broken.md, skills/old/SKILL.md"),
                "{text}"
            );
        }

        #[test]
        fn edited_notes_awaiting_a_new_embedding_are_mentioned() {
            let f = IndexFreshness {
                keyword_indexed: 10,
                embedded: 10,
                stale_embeddings: 4,
                ..IndexFreshness::default()
            };
            let text = texts(&search_index_lines(false, None, Some(&f), now()));
            assert!(
                text.contains("4 embedding(s) were made from an older version"),
                "{text}"
            );
        }

        #[test]
        fn keyword_and_embedding_freshness_are_reported_separately() {
            let current = IndexFreshness {
                keyword_indexed: 120,
                embedded: 120,
                ..IndexFreshness::default()
            };
            assert_eq!(
                labels(&search_index_lines(false, None, Some(&current), now())),
                vec!["--", "ok", "ok"]
            );

            let lagging = IndexFreshness {
                keyword_indexed: 120,
                embedded: 100,
                awaiting_embedding: 20,
                orphan_embeddings: 3,
                stale_embeddings: 0,
                last_synced_at: Some((now() - Duration::minutes(2)).timestamp()),
            };
            let lines = search_index_lines(false, None, Some(&lagging), now());
            let text = texts(&lines);
            assert!(
                text.contains("ok 120 notes in the keyword index; last note indexed 2 min ago"),
                "{text}"
            );
            assert!(
                text.contains("warn 20 of 120 notes await an embedding (100 embedded)"),
                "{text}"
            );
            assert!(
                text.contains("warn 3 embedding(s) belong to notes that are gone"),
                "{text}"
            );
        }
    }
}

#[cfg(test)]
mod import_tool_tests {
    use super::*;
    use hq_convert::ingest::Capabilities;

    fn caps(ocr: bool, pdf_tables: bool, legacy_office: bool) -> Capabilities {
        Capabilities {
            ocr,
            pdf_tables,
            legacy_office,
        }
    }

    #[test]
    fn a_machine_with_everything_says_so_in_three_lines() {
        let lines = import_tool_lines(&caps(true, true, true), true, false);
        assert_eq!(
            lines.iter().map(|l| l.0).collect::<Vec<_>>(),
            ["ok", "ok", "ok"]
        );
    }

    #[test]
    fn a_bare_server_is_told_what_each_tool_buys_and_how_to_get_it() {
        let lines = import_tool_lines(&caps(false, false, false), false, false);
        assert_eq!(
            lines.iter().map(|l| l.0).collect::<Vec<_>>(),
            ["warn", "--", "--"]
        );
        assert!(
            lines[0]
                .1
                .contains("apt install tesseract-ocr poppler-utils"),
            "{}",
            lines[0].1
        );
        assert!(lines[0].1.contains("blocked"), "{}", lines[0].1);
        assert!(
            lines[1].1.contains("loose text") && lines[1].1.contains("apt install poppler-utils")
        );
        assert!(lines[2].1.contains("libreoffice-writer") && lines[2].1.contains(".xls"));
    }

    #[test]
    fn ocr_without_pdftoppm_works_for_pictures_only() {
        let lines = import_tool_lines(&caps(true, true, true), false, false);
        assert_eq!(lines[0].0, "warn");
        assert!(
            lines[0].1.contains("scanned PDFs need pdftoppm"),
            "{}",
            lines[0].1
        );
    }

    #[test]
    fn macos_is_pointed_at_brew() {
        let lines = import_tool_lines(&caps(false, false, false), false, true);
        assert!(
            lines[0].1.contains("brew install tesseract poppler"),
            "{}",
            lines[0].1
        );
        assert!(
            lines[2].1.contains("brew install --cask libreoffice"),
            "{}",
            lines[2].1
        );
        assert!(lines.iter().all(|l| !l.1.contains("apt ")));
    }
}
